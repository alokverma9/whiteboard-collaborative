//! HTTP and metrics server listeners with header-read timeouts and graceful shutdown.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use axum::{Router, extract::ConnectInfo};
use hyper_util::{
    rt::{TokioExecutor, TokioIo, TokioTimer},
    server::{conn::auto::Builder as ServerBuilder, graceful::GracefulShutdown},
    service::TowerToHyperService,
};
use inkroom_store::PgPool;
use metrics_exporter_prometheus::PrometheusHandle;
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

use crate::{
    config::Config,
    http::{AppState, build_router, build_router_with_state},
    telemetry::metrics_router,
    versions::{DEFAULT_RETENTION_DAYS, sweep_expired_versions},
};

/// Async shutdown hook invoked before exiting (used in P09 to flush active rooms).
pub type ShutdownHook = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// Serve both the main HTTP router and the internal Prometheus metrics router until
/// `shutdown_token` is cancelled, then drain in-flight requests up to `config.shutdown_timeout`
/// and invoke the optional `on_shutdown` hook.
pub async fn serve_with_listeners(
    config: &Config,
    http_listener: TcpListener,
    metrics_listener: TcpListener,
    metrics_handle: PrometheusHandle,
    shutdown_token: CancellationToken,
    on_shutdown: Option<ShutdownHook>,
) -> anyhow::Result<()> {
    let app = build_router(config);
    let metrics_app = metrics_router(metrics_handle);
    serve_routers_with_listeners(
        config,
        http_listener,
        app,
        metrics_listener,
        metrics_app,
        shutdown_token,
        on_shutdown,
    )
    .await
}

/// Serve both routers using an already-connected `PostgreSQL` pool.
pub async fn serve_with_pool_and_listeners(
    config: &Config,
    db_pool: PgPool,
    http_listener: TcpListener,
    metrics_listener: TcpListener,
    metrics_handle: PrometheusHandle,
    shutdown_token: CancellationToken,
    on_shutdown: Option<ShutdownHook>,
) -> anyhow::Result<()> {
    let state = AppState::with_pool_and_config(db_pool, config);
    let rooms = Arc::clone(state.rooms());
    let ws_shutdown_token = shutdown_token.clone();
    let ws_shutdown_task = tokio::spawn(async move {
        ws_shutdown_token.cancelled().await;
        rooms.shutdown_all().await;
    });

    if let (Some(pool), Some(blob_store)) = (state.db_pool().cloned(), state.blob_store().cloned())
    {
        let sweeper_shutdown = shutdown_token.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(3600));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    biased;
                    () = sweeper_shutdown.cancelled() => break,
                    _ = interval.tick() => {
                        match sweep_expired_versions(&pool, &blob_store, DEFAULT_RETENTION_DAYS).await {
                            Ok(0) => {}
                            Ok(deleted) => tracing::info!(deleted, "swept expired board versions"),
                            Err(err) => tracing::warn!(error = %err, "version retention sweep failed"),
                        }
                    }
                }
            }
        });
    }

    let app = build_router_with_state(config, state);
    let metrics_app = metrics_router(metrics_handle);
    let result = serve_routers_with_listeners(
        config,
        http_listener,
        app,
        metrics_listener,
        metrics_app,
        shutdown_token,
        on_shutdown,
    )
    .await;

    let _ = tokio::time::timeout(config.shutdown_timeout, ws_shutdown_task).await;
    result
}

/// Serve caller-provided HTTP and metrics routers until `shutdown_token` is cancelled,
/// draining in-flight requests up to `config.shutdown_timeout` and running `on_shutdown`.
pub async fn serve_routers_with_listeners(
    config: &Config,
    http_listener: TcpListener,
    app: Router,
    metrics_listener: TcpListener,
    metrics_app: Router,
    shutdown_token: CancellationToken,
    on_shutdown: Option<ShutdownHook>,
) -> anyhow::Result<()> {
    let http_task = tokio::spawn(serve_listener(
        http_listener,
        app,
        config.header_read_timeout,
        config.shutdown_timeout,
        shutdown_token.clone(),
        "http",
    ));
    let metrics_task = tokio::spawn(serve_listener(
        metrics_listener,
        metrics_app,
        config.header_read_timeout,
        config.shutdown_timeout,
        shutdown_token.clone(),
        "metrics",
    ));

    let (http_res, metrics_res) = tokio::join!(http_task, metrics_task);
    http_res??;
    metrics_res??;

    if let Some(hook) = on_shutdown {
        let _ = tokio::time::timeout(config.shutdown_timeout, hook()).await;
    }

    Ok(())
}

async fn serve_listener(
    listener: TcpListener,
    router: Router,
    header_read_timeout: std::time::Duration,
    shutdown_timeout: std::time::Duration,
    shutdown_token: CancellationToken,
    name: &'static str,
) -> anyhow::Result<()> {
    let mut builder = ServerBuilder::new(TokioExecutor::new());
    builder
        .http1()
        .timer(TokioTimer::new())
        .header_read_timeout(header_read_timeout);

    let graceful = GracefulShutdown::new();
    let local_addr = listener.local_addr()?;
    tracing::info!(server = name, addr = %local_addr, "listening");

    loop {
        tokio::select! {
            biased;
            () = shutdown_token.cancelled() => {
                tracing::info!(server = name, "shutdown signal received; stopping accept loop");
                break;
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, remote_addr)) => {
                        let io = TokioIo::new(stream);
                        let svc = TowerToHyperService::new(router.clone().map_request(
                            move |mut req: http::Request<hyper::body::Incoming>| {
                                req.extensions_mut().insert(ConnectInfo(remote_addr));
                                req
                            },
                        ));
                        let conn = builder.serve_connection_with_upgrades(io, svc);
                        let fut = graceful.watch(conn.into_owned());
                        tokio::spawn(async move {
                            if let Err(err) = fut.await {
                                tracing::debug!(server = name, error = %err, "connection closed with error");
                            }
                        });
                    }
                    Err(err) => {
                        tracing::warn!(server = name, error = %err, "accept error");
                    }
                }
            }
        }
    }

    if tokio::time::timeout(shutdown_timeout, graceful.shutdown())
        .await
        .is_err()
    {
        tracing::warn!(
            server = name,
            timeout_secs = shutdown_timeout.as_secs(),
            "graceful shutdown drain timed out"
        );
    } else {
        tracing::info!(server = name, "graceful drain complete");
    }

    Ok(())
}

/// Listen for `SIGINT` (Ctrl-C) or `SIGTERM` and trigger the returned [`CancellationToken`].
pub fn spawn_signal_handler() -> CancellationToken {
    let token = CancellationToken::new();
    let task_token = token.clone();
    tokio::spawn(async move {
        wait_for_os_signal().await;
        task_token.cancel();
    });
    token
}

async fn wait_for_os_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            tracing::error!(error = %err, "failed to install Ctrl-C handler");
            Notify::new().notified().await;
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sigterm) => {
                sigterm.recv().await;
            }
            Err(err) => {
                tracing::error!(error = %err, "failed to install SIGTERM handler");
                Notify::new().notified().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => tracing::info!("received SIGINT"),
        () = terminate => tracing::info!("received SIGTERM"),
    }
}
