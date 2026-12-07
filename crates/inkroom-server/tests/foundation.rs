//! Integration tests for Phase 01 server foundation (`P01-07`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{
    collections::HashMap,
    io,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use axum::{
    Router,
    body::Body,
    http::{Method, Request, StatusCode, header},
    routing::{get, post},
};
use http_body_util::BodyExt;
use inkroom_server::{
    config::Config,
    http::{build_router, build_router_with_extra},
    server::serve_routers_with_listeners,
    telemetry::{init_prometheus, metrics_router, redact_uri, sensitive_header_list},
};
use metrics_exporter_prometheus::PrometheusHandle;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Notify,
};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;
use tower_http::{
    request_id::{RequestId, SetRequestIdLayer},
    sensitive_headers::SetSensitiveRequestHeadersLayer,
    trace::TraceLayer,
};
use tracing_subscriber::fmt::MakeWriter;

fn test_config() -> Config {
    let env = HashMap::from([
        (
            "DATABASE_URL",
            "postgres://inkroom:supersecretpassword@127.0.0.1:5432/inkroom",
        ),
        ("HTTP_BIND", "127.0.0.1:0"),
        ("METRICS_BIND", "127.0.0.1:0"),
        ("ALLOWED_ORIGINS", "http://localhost:5173"),
        ("REQUEST_TIMEOUT_SECS", "2"),
        ("MAX_BODY_BYTES", "1024"),
        ("SHUTDOWN_TIMEOUT_SECS", "5"),
    ]);
    Config::from_env_with(|k| env.get(k).map(|v| (*v).to_owned())).unwrap()
}

fn assert_security_headers(headers: &http::HeaderMap) {
    let csp = headers
        .get(header::CONTENT_SECURITY_POLICY)
        .expect("CSP header missing")
        .to_str()
        .unwrap();
    assert!(csp.contains("default-src 'none'"));
    assert!(csp.contains("frame-ancestors 'none'"));

    assert_eq!(
        headers
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .expect("X-Content-Type-Options missing"),
        "nosniff"
    );
    assert_eq!(
        headers
            .get(header::REFERRER_POLICY)
            .expect("Referrer-Policy missing"),
        "no-referrer"
    );
    assert!(headers.contains_key(header::STRICT_TRANSPORT_SECURITY));
    assert!(headers.contains_key("permissions-policy"));
    assert_eq!(
        headers
            .get("cross-origin-opener-policy")
            .expect("COOP missing"),
        "same-origin"
    );
    assert_eq!(
        headers
            .get(header::X_FRAME_OPTIONS)
            .expect("X-Frame-Options missing"),
        "DENY"
    );
}

async fn json_body(res: axum::response::Response) -> serde_json::Value {
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn healthz_readyz_and_plans_endpoints_work_with_security_headers() {
    let cfg = test_config();
    let app = build_router(&cfg);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_security_headers(res.headers());
    assert!(res.headers().contains_key("x-request-id"));
    assert_eq!(json_body(res).await["status"], "ok");

    let ready = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/readyz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    // `test_config()` points at invalid DB credentials, so `/readyz` must report 503 busy.
    assert_eq!(ready.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_security_headers(ready.headers());
    assert!(ready.headers().contains_key("x-request-id"));
    let ready_body = json_body(ready).await;
    assert_eq!(ready_body["code"], "busy");
    assert_eq!(ready_body["status"], 503);

    let plans = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/plans")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(plans.status(), StatusCode::OK);
    assert_security_headers(plans.headers());
    let body = json_body(plans).await;
    let list = body["plans"].as_array().unwrap();
    assert_eq!(list.len(), 4);
    assert_eq!(list[0]["tier"], "free");
    assert_eq!(list[0]["maxBoards"], 3);
    assert_eq!(list[1]["tier"], "pro");
    assert_eq!(list[2]["tier"], "team");
    assert_eq!(list[3]["tier"], "enterprise");
}

fn test_metrics_handle() -> PrometheusHandle {
    static HANDLE: OnceLock<PrometheusHandle> = OnceLock::new();
    HANDLE
        .get_or_init(|| init_prometheus().expect("prometheus recorder installs once"))
        .clone()
}

#[tokio::test]
async fn metrics_not_exposed_on_http_port_and_includes_rss_on_metrics_port() {
    let cfg = test_config();
    let app = build_router(&cfg);

    let on_main = app
        .oneshot(
            Request::builder()
                .uri("/metrics")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(on_main.status(), StatusCode::NOT_FOUND);

    let metrics_app = metrics_router(test_metrics_handle());

    let res = metrics_app
        .oneshot(
            Request::builder()
                .uri("/metrics")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body =
        String::from_utf8(res.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    // On Linux, `process_resident_bytes` is populated directly from `/proc/self/status`.
    if cfg!(target_os = "linux") {
        assert!(
            body.contains("process_resident_bytes"),
            "expected process_resident_bytes in metrics output: {body}"
        );
    }
}

#[tokio::test]
async fn error_shape_for_404_and_405_are_rfc9457_problem_json() {
    let cfg = test_config();
    let app = build_router(&cfg);

    // 404 Not Found
    let res_404 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/does-not-exist")
                .header("x-request-id", "trace-404")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_404.status(), StatusCode::NOT_FOUND);
    assert_security_headers(res_404.headers());
    assert_eq!(
        res_404.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/problem+json"
    );
    let b404 = json_body(res_404).await;
    assert_eq!(b404["type"], "https://inkroom.dev/errors/not_found");
    assert_eq!(b404["code"], "not_found");
    assert_eq!(b404["status"], 404);
    assert_eq!(b404["requestId"], "trace-404");

    // 405 Method Not Allowed
    let res_405 = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/healthz")
                .header("x-request-id", "trace-405")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_405.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(
        res_405.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/problem+json"
    );
    let b405 = json_body(res_405).await;
    assert_eq!(b405["code"], "method_not_allowed");
    assert_eq!(b405["status"], 405);
    assert_eq!(b405["requestId"], "trace-405");
}

#[tokio::test]
async fn panic_and_timeout_are_mapped_to_rfc9457_problem_json() {
    let mut cfg = test_config();
    cfg.request_timeout = Duration::from_millis(50);

    let extra = Router::new()
        .route(
            "/test/panic",
            get(|| async {
                #[allow(unreachable_code)]
                {
                    panic!("super_secret_panic_details");
                    "unreachable"
                }
            }),
        )
        .route(
            "/test/slow",
            get(|| async {
                tokio::time::sleep(Duration::from_millis(250)).await;
                "too late"
            }),
        );
    let app = build_router_with_extra(&cfg, Some(extra), None);

    // 500 Panic caught without leaking payload
    let res_500 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/test/panic")
                .header("x-request-id", "trace-500")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_500.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_security_headers(res_500.headers());
    assert_eq!(
        res_500.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/problem+json"
    );
    let b500 = json_body(res_500).await;
    assert_eq!(b500["code"], "internal");
    assert_eq!(b500["requestId"], "trace-500");
    assert!(!b500.to_string().contains("super_secret_panic_details"));

    // 408 Timeout
    let res_408 = app
        .oneshot(
            Request::builder()
                .uri("/test/slow")
                .header("x-request-id", "trace-408")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_408.status(), StatusCode::REQUEST_TIMEOUT);
    assert_security_headers(res_408.headers());
    assert_eq!(
        res_408.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/problem+json"
    );
    let b408 = json_body(res_408).await;
    assert_eq!(b408["code"], "request_timeout");
    assert_eq!(b408["requestId"], "trace-408");
}

#[tokio::test]
async fn cors_allows_configured_origin_and_denies_unknown_origin() {
    let cfg = test_config();
    let app = build_router(&cfg);

    // Allowed preflight
    let allowed_preflight = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/api/v1/plans")
                .header(header::ORIGIN, "http://localhost:5173")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        allowed_preflight
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .unwrap(),
        "http://localhost:5173"
    );
    assert_eq!(
        allowed_preflight
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
            .unwrap(),
        "true"
    );

    // Unknown origin preflight
    let denied_preflight = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/api/v1/plans")
                .header(header::ORIGIN, "https://evil.example")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(
        !denied_preflight
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
    );

    // Unknown origin normal GET
    let denied_get = app
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .header(header::ORIGIN, "https://evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(
        !denied_get
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
    );
}

#[tokio::test]
async fn body_limit_returns_413_problem_json() {
    let mut cfg = test_config();
    cfg.max_body_bytes = 1024;

    let extra = Router::new().route(
        "/test/echo",
        post(|body: axum::body::Bytes| async move { format!("len={}", body.len()) }),
    );
    let app = build_router_with_extra(&cfg, Some(extra), None);

    let ok_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/test/echo")
                .body(Body::from(vec![b'a'; 512]))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ok_res.status(), StatusCode::OK);

    let too_large = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/test/echo")
                .header("x-request-id", "trace-413")
                .body(Body::from(vec![b'a'; 2048]))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(too_large.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_security_headers(too_large.headers());
    assert_eq!(
        too_large.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/problem+json"
    );
    let body = json_body(too_large).await;
    assert_eq!(body["code"], "payload_too_large");
    assert_eq!(body["status"], 413);
    assert_eq!(body["requestId"], "trace-413");
}

#[tokio::test]
async fn compression_enabled_for_http_and_disabled_for_ws_routes() {
    let cfg = test_config();
    let ws_extra = Router::new().route("/ws/test", get(|| async { "x".repeat(2048) }));
    let app = build_router_with_extra(&cfg, None, Some(ws_extra));

    let http_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/plans")
                .header(header::ACCEPT_ENCODING, "gzip")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(http_res.status(), StatusCode::OK);
    assert_eq!(
        http_res.headers().get(header::CONTENT_ENCODING).unwrap(),
        "gzip"
    );

    let ws_res = app
        .oneshot(
            Request::builder()
                .uri("/ws/test")
                .header(header::ACCEPT_ENCODING, "gzip")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ws_res.status(), StatusCode::OK);
    assert!(!ws_res.headers().contains_key(header::CONTENT_ENCODING));
}

#[derive(Clone, Default)]
struct LogBuffer(Arc<Mutex<Vec<u8>>>);

struct LogWriter(Arc<Mutex<Vec<u8>>>);

impl io::Write for LogWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for LogBuffer {
    type Writer = LogWriter;

    fn make_writer(&'a self) -> Self::Writer {
        LogWriter(Arc::clone(&self.0))
    }
}

#[tokio::test]
async fn tracing_logs_redact_authorization_cookie_ticket_and_token() {
    let buffer = LogBuffer::default();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_writer(buffer.clone())
        .with_max_level(tracing::Level::DEBUG)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let sensitive = sensitive_header_list();
    let app = Router::new()
        .route("/ws/boards/1", get(|| async { "ok" }))
        .layer(
            tower::ServiceBuilder::new()
                .layer(SetSensitiveRequestHeadersLayer::new(sensitive))
                .layer(SetRequestIdLayer::new(
                    inkroom_server::telemetry::X_REQUEST_ID.clone(),
                    inkroom_server::telemetry::SafeMakeRequestId,
                ))
                .layer(
                    TraceLayer::new_for_http().make_span_with(|req: &Request<Body>| {
                        let request_id = req
                            .extensions()
                            .get::<RequestId>()
                            .and_then(|id| id.header_value().to_str().ok())
                            .unwrap_or("unknown");
                        tracing::info_span!(
                            "http_request",
                            uri = %redact_uri(req.uri()),
                            request_id = %request_id,
                            headers = ?req.headers(),
                        )
                    }),
                ),
        );

    let res = app
        .oneshot(
            Request::builder()
                .uri("/ws/boards/1?ticket=secret_ticket_val&token=secret_token_val")
                .header(header::AUTHORIZATION, "Bearer secret_jwt_val")
                .header(header::COOKIE, "session=secret_cookie_val")
                .header("x-request-id", "log-check-1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let logs = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("log-check-1"));
    assert!(!logs.contains("secret_ticket_val"), "ticket leaked: {logs}");
    assert!(!logs.contains("secret_token_val"), "token leaked: {logs}");
    assert!(!logs.contains("secret_jwt_val"), "jwt leaked: {logs}");
    assert!(!logs.contains("secret_cookie_val"), "cookie leaked: {logs}");
}

#[tokio::test]
async fn graceful_shutdown_drains_inflight_request_and_runs_hook() {
    let cfg = test_config();
    let http_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http_addr = http_listener.local_addr().unwrap();
    let metrics_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();

    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let started_handler = Arc::clone(&started);
    let release_handler = Arc::clone(&release);

    let extra = Router::new().route(
        "/test/drain",
        get(move || {
            let started = Arc::clone(&started_handler);
            let release = Arc::clone(&release_handler);
            async move {
                started.notify_one();
                release.notified().await;
                "drained-ok"
            }
        }),
    );

    let app = build_router_with_extra(&cfg, Some(extra), None);
    let metrics_app = metrics_router(test_metrics_handle());

    let shutdown_token = CancellationToken::new();
    let hook_called = Arc::new(AtomicBool::new(false));
    let hook_flag = Arc::clone(&hook_called);
    let hook = Arc::new(move || {
        let flag = Arc::clone(&hook_flag);
        Box::pin(async move {
            flag.store(true, Ordering::SeqCst);
        }) as std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>
    });

    let server_cfg = cfg.clone();
    let server_token = shutdown_token.clone();
    let server_task = tokio::spawn(async move {
        serve_routers_with_listeners(
            &server_cfg,
            http_listener,
            app,
            metrics_listener,
            metrics_app,
            server_token,
            Some(hook),
        )
        .await
    });

    // Open a raw HTTP/1.1 connection and send an in-flight request.
    let mut stream = TcpStream::connect(http_addr).await.unwrap();
    stream
        .write_all(b"GET /test/drain HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();

    // Wait until the handler has entered execution, then trigger shutdown.
    started.notified().await;
    shutdown_token.cancel();

    // Allow the handler to finish while the server is draining.
    release.notify_one();

    let mut response_buf = Vec::new();
    stream.read_to_end(&mut response_buf).await.unwrap();
    let response_text = String::from_utf8_lossy(&response_buf);
    assert!(
        response_text.starts_with("HTTP/1.1 200 OK"),
        "expected drained 200 response, got: {response_text}"
    );
    assert!(
        response_text.contains("drained-ok"),
        "expected body 'drained-ok', got: {response_text}"
    );

    // Server task should exit cleanly and run the shutdown hook.
    server_task.await.unwrap().unwrap();
    assert!(hook_called.load(Ordering::SeqCst));

    // New connections must now be refused since the listener is closed.
    assert!(TcpStream::connect(http_addr).await.is_err());
}

#[tokio::test]
async fn header_read_timeout_closes_incomplete_http_headers() {
    let mut cfg = test_config();
    cfg.header_read_timeout = Duration::from_millis(80);
    cfg.shutdown_timeout = Duration::from_millis(500);

    let http_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http_addr = http_listener.local_addr().unwrap();
    let metrics_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();

    let app = build_router(&cfg);
    let metrics_app = metrics_router(test_metrics_handle());
    let shutdown_token = CancellationToken::new();

    let server_cfg = cfg.clone();
    let server_token = shutdown_token.clone();
    let server_task = tokio::spawn(async move {
        serve_routers_with_listeners(
            &server_cfg,
            http_listener,
            app,
            metrics_listener,
            metrics_app,
            server_token,
            None,
        )
        .await
    });

    // Send an incomplete HTTP request without terminating headers (`\r\n\r\n`).
    let mut stream = TcpStream::connect(http_addr).await.unwrap();
    stream
        .write_all(b"GET /healthz HTTP/1.1\r\n")
        .await
        .unwrap();

    let mut buf = Vec::new();
    let read_res = tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut buf))
        .await
        .expect("server must close slow-loris header connection before 2s");
    assert!(read_res.is_ok());

    shutdown_token.cancel();
    server_task.await.unwrap().unwrap();
}
