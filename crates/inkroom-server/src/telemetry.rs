//! Structured logging, request ID generation/propagation, log redaction, and Prometheus metrics.

use std::iter::once;

use axum::{Router, extract::State, http::HeaderName, response::IntoResponse, routing::get};
use http::{HeaderValue, Request, Uri, header};
use metrics_exporter_prometheus::{Matcher, PrometheusBuilder, PrometheusHandle};
use tower_http::request_id::{MakeRequestId, RequestId};
use tracing_subscriber::{EnvFilter, fmt, layer::SubscriberExt, util::SubscriberInitExt};
use uuid::Uuid;

use crate::config::LogFormat;

const MAX_REQUEST_ID_LEN: usize = 64;

/// Query-string parameter names whose values must be redacted from logs (S-30).
const REDACTED_QUERY_KEYS: &[&str] = &[
    "ticket",
    "token",
    "authorization",
    "cookie",
    "access_token",
    "secret",
];

/// Header name for request correlation IDs.
pub static X_REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");

/// Headers whose values must never be logged in plain text (S-30).
pub fn sensitive_headers() -> impl Iterator<Item = HeaderName> {
    [
        header::AUTHORIZATION,
        header::COOKIE,
        header::SET_COOKIE,
        header::PROXY_AUTHORIZATION,
        HeaderName::from_static("x-api-key"),
    ]
    .into_iter()
}

/// Initialize the global `tracing` subscriber (`json` or `pretty`).
pub fn init_tracing(log_format: LogFormat) -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,inkroom_server=debug,tower_http=info"));

    let registry = tracing_subscriber::registry().with(filter);
    match log_format {
        LogFormat::Json => {
            registry
                .with(
                    fmt::layer()
                        .json()
                        .with_current_span(true)
                        .with_span_list(false),
                )
                .try_init()?;
        }
        LogFormat::Pretty => {
            registry.with(fmt::layer().pretty()).try_init()?;
        }
    }
    Ok(())
}

/// Request ID generator that preserves a safe client `X-Request-Id` or mints a `UUIDv7`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SafeMakeRequestId;

impl MakeRequestId for SafeMakeRequestId {
    fn make_request_id<B>(&mut self, request: &Request<B>) -> Option<RequestId> {
        if let Some(existing) = request.headers().get(&X_REQUEST_ID)
            && let Ok(raw) = existing.to_str()
            && is_safe_request_id(raw)
        {
            return Some(RequestId::new(existing.clone()));
        }

        let id = Uuid::now_v7().to_string();
        let value = HeaderValue::from_str(&id).ok()?;
        Some(RequestId::new(value))
    }
}

fn is_safe_request_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= MAX_REQUEST_ID_LEN
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Format a request URI for structured logs with sensitive query parameters redacted.
pub fn redact_uri(uri: &Uri) -> String {
    let path = uri.path();
    let Some(query) = uri.query() else {
        return path.to_owned();
    };

    let mut out = String::with_capacity(path.len() + 1 + query.len());
    out.push_str(path);
    out.push('?');

    for (idx, pair) in query.split('&').enumerate() {
        if idx > 0 {
            out.push('&');
        }
        if let Some((key, _value)) = pair.split_once('=') {
            out.push_str(key);
            out.push('=');
            if is_sensitive_key(key) {
                out.push_str("[REDACTED]");
            } else if let Some((_, value)) = pair.split_once('=') {
                out.push_str(value);
            }
        } else {
            out.push_str(pair);
        }
    }
    out
}

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    REDACTED_QUERY_KEYS
        .iter()
        .any(|sensitive| lower == *sensitive)
}

/// Install the global Prometheus metrics recorder and return its render handle.
pub fn init_prometheus() -> anyhow::Result<PrometheusHandle> {
    const LATENCY_BUCKETS: &[f64] = &[
        0.0001, 0.00025, 0.0005, 0.001, 0.0025, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0,
    ];
    let handle = PrometheusBuilder::new()
        .set_buckets_for_metric(
            Matcher::Full(inkroom_realtime::metrics::ROOM_UPDATE_APPLY_SECONDS.to_owned()),
            LATENCY_BUCKETS,
        )?
        .set_buckets_for_metric(
            Matcher::Full(inkroom_realtime::metrics::ROOM_FIRST_JOIN_SECONDS.to_owned()),
            LATENCY_BUCKETS,
        )?
        .set_buckets_for_metric(
            Matcher::Full(inkroom_realtime::metrics::PERSIST_FLUSH_SECONDS.to_owned()),
            LATENCY_BUCKETS,
        )?
        .install_recorder()?;
    inkroom_realtime::metrics::init_realtime_metrics();
    Ok(handle)
}

/// Read the current process resident set size (RSS) in bytes on Linux.
#[cfg(target_os = "linux")]
pub fn read_process_resident_bytes() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    parse_vm_rss_bytes(&status)
}

/// Fallback for non-Linux targets.
#[cfg(not(target_os = "linux"))]
pub fn read_process_resident_bytes() -> Option<u64> {
    None
}

fn parse_vm_rss_bytes(status: &str) -> Option<u64> {
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb_str = rest.split_whitespace().next()?;
            let kb: u64 = kb_str.parse().ok()?;
            return kb.checked_mul(1024);
        }
    }
    None
}

/// Build the internal Prometheus metrics router (`GET /metrics`).
pub fn metrics_router(handle: PrometheusHandle) -> Router {
    Router::new()
        .route("/metrics", get(metrics_handler))
        .with_state(handle)
}

async fn metrics_handler(State(handle): State<PrometheusHandle>) -> impl IntoResponse {
    if let Some(rss) = read_process_resident_bytes() {
        #[expect(clippy::cast_precision_loss)]
        let rss_f64 = rss as f64;
        metrics::gauge!("process_resident_bytes").set(rss_f64);
    }
    let body = handle.render();
    (
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
        )],
        body,
    )
}

/// Helper iterator for sensitive headers as owned list.
pub fn sensitive_header_list() -> Vec<HeaderName> {
    sensitive_headers()
        .chain(once(HeaderName::from_static("x-ws-ticket")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_uri_masks_ticket_token_auth_and_cookie_query_params() {
        let uri: Uri = "/ws/boards/123?ticket=secret_tkt&token=tok123&authorization=Bearer+abc&cookie=sid%3D1&cursor=abc"
            .parse()
            .unwrap();
        let redacted = redact_uri(&uri);
        assert!(!redacted.contains("secret_tkt"));
        assert!(!redacted.contains("tok123"));
        assert!(!redacted.contains("Bearer"));
        assert!(!redacted.contains("sid%3D1"));
        assert!(redacted.contains("ticket=[REDACTED]"));
        assert!(redacted.contains("token=[REDACTED]"));
        assert!(redacted.contains("authorization=[REDACTED]"));
        assert!(redacted.contains("cookie=[REDACTED]"));
        assert!(redacted.contains("cursor=abc"));
    }

    #[test]
    fn make_request_id_rejects_unsafe_header_and_preserves_safe_header() {
        let mut maker = SafeMakeRequestId;

        let safe_req = Request::builder()
            .header("x-request-id", "req-abc_123.45")
            .body(())
            .unwrap();
        let kept = maker.make_request_id(&safe_req).unwrap();
        assert_eq!(kept.header_value(), "req-abc_123.45");

        let unsafe_req = Request::builder()
            .header("x-request-id", "bad value with spaces")
            .body(())
            .unwrap();
        let minted = maker.make_request_id(&unsafe_req).unwrap();
        assert_ne!(minted.header_value(), "bad value with spaces");
        assert!(Uuid::parse_str(minted.header_value().to_str().unwrap()).is_ok());
    }

    #[test]
    fn parse_vm_rss_bytes_extracts_kib_and_converts_to_bytes() {
        let sample = "Name:\tinkroom-server\nVmRSS:\t   12345 kB\nThreads:\t4\n";
        assert_eq!(parse_vm_rss_bytes(sample), Some(12_345 * 1024));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn read_process_resident_bytes_returns_nonzero_on_linux() {
        let bytes = read_process_resident_bytes().unwrap();
        assert!(bytes > 0);
    }
}
