//! HTTP/WebSocket server binary for Inkroom.

#![forbid(unsafe_code)]

use std::process::ExitCode;
use std::time::Duration;

use inkroom_server::{
    config::Config,
    server::{serve_with_pool_and_listeners, spawn_signal_handler},
    telemetry::{init_prometheus, init_tracing},
};
use inkroom_store::{PoolConfig, connect_pool, run_migrations};
use secrecy::ExposeSecret;
use tokio::net::TcpListener;

#[cfg(feature = "dhat-heap")]
#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

#[cfg(all(not(feature = "dhat-heap"), feature = "alloc-mimalloc"))]
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(all(
    not(feature = "dhat-heap"),
    not(feature = "alloc-mimalloc"),
    feature = "alloc-jemalloc"
))]
#[global_allocator]
static ALLOC: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CliCommand {
    Serve,
    Migrate,
}

#[tokio::main]
async fn main() -> ExitCode {
    #[cfg(feature = "dhat-heap")]
    let _dhat_profiler = dhat::Profiler::new_heap();

    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            // Print to stderr so early config/bind/migration failures are always visible
            // even before tracing is initialized.
            eprintln!("inkroom-server fatal error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn parse_cli_command() -> anyhow::Result<CliCommand> {
    let mut args = std::env::args().skip(1);
    let Some(first) = args.next() else {
        return Ok(CliCommand::Serve);
    };

    if let Some(extra) = args.next() {
        anyhow::bail!("unexpected extra argument '{extra}'; usage: inkroom-server [migrate]");
    }

    match first.as_str() {
        "migrate" => Ok(CliCommand::Migrate),
        _ => anyhow::bail!("unknown command '{first}'; usage: inkroom-server [migrate]"),
    }
}

async fn run() -> anyhow::Result<()> {
    let command = parse_cli_command()?;
    let config = Config::from_env()?;
    init_tracing(config.log_format)?;

    match command {
        CliCommand::Migrate => run_migrate(&config).await,
        CliCommand::Serve => run_server(&config).await,
    }
}

async fn run_migrate(config: &Config) -> anyhow::Result<()> {
    let migrate_pool_cfg = PoolConfig {
        max_connections: 2,
        min_connections: 1,
        statement_timeout: Duration::from_secs(30),
        ..config.db_pool.clone()
    };
    let pool = connect_pool(config.database_url.expose_secret(), &migrate_pool_cfg).await?;
    run_migrations(&pool).await?;
    pool.close().await;
    tracing::info!("database migrations applied");
    Ok(())
}

async fn run_server(config: &Config) -> anyhow::Result<()> {
    let db_pool = connect_pool(config.database_url.expose_secret(), &config.db_pool).await?;
    let metrics_handle = init_prometheus()?;
    let http_listener = TcpListener::bind(config.http_bind).await?;
    let metrics_listener = TcpListener::bind(config.metrics_bind).await?;
    let shutdown_token = spawn_signal_handler();

    let serve_result = serve_with_pool_and_listeners(
        config,
        db_pool.clone(),
        http_listener,
        metrics_listener,
        metrics_handle,
        shutdown_token,
        None,
    )
    .await;

    db_pool.close().await;
    serve_result
}
