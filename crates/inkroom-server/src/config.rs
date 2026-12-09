//! Typed environment configuration for `inkroom-server`.
//!
//! All configuration is loaded from environment variables (S-01), secrets are
//! wrapped in [`secrecy::SecretString`], and invalid or missing settings fail
//! fast with clear diagnostic messages.

use std::net::SocketAddr;
use std::time::Duration;

use http::HeaderValue;
use inkroom_store::PoolConfig;
use secrecy::SecretString;
use thiserror::Error;

const MIN_SECRET_LEN: usize = 16;
const DEFAULT_HTTP_BIND: &str = "127.0.0.1:8080";
const DEFAULT_METRICS_BIND: &str = "127.0.0.1:9090";
const DEFAULT_ALLOWED_ORIGINS: &str = "http://localhost:5173";
const DEFAULT_BLOB_STORE_URL: &str = "file://./.data/blobs";
const DEFAULT_REQUEST_TIMEOUT_SECS: u64 = 15;
const DEFAULT_HEADER_READ_TIMEOUT_SECS: u64 = 10;
const DEFAULT_SHUTDOWN_TIMEOUT_SECS: u64 = 15;
const DEFAULT_MAX_BODY_BYTES: usize = 64 * 1024;
const DEFAULT_ROOM_IDLE_SECS: u64 = 300;
const DEFAULT_WS_MAX_MESSAGE_BYTES: usize = 1024 * 1024;
const DEFAULT_MAX_CONNECTIONS_PER_ROOM: usize = 50;
const DEFAULT_MAX_CONNECTIONS_PER_IP: usize = 20;

/// Log output format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogFormat {
    /// Structured JSON logs (default for production).
    #[default]
    Json,
    /// Human-readable pretty logs for local development.
    Pretty,
}

/// Errors returned while loading or validating [`Config`].
#[derive(Debug, Error)]
pub enum ConfigError {
    /// A required environment variable was missing or blank.
    #[error("missing required environment variable {0}")]
    Missing(&'static str),

    /// An environment variable failed validation.
    #[error("invalid value for {name}: {reason}")]
    Invalid {
        /// Environment variable name.
        name: &'static str,
        /// Safe validation reason (never includes secret values).
        reason: String,
    },
}

/// Runtime server configuration loaded exclusively from environment variables.
#[derive(Debug, Clone)]
pub struct Config {
    /// PostgreSQL connection string (redacted in logs/Debug).
    pub database_url: SecretString,
    /// Socket address for the public HTTP/WebSocket server.
    pub http_bind: SocketAddr,
    /// Socket address for the internal Prometheus metrics server.
    pub metrics_bind: SocketAddr,
    /// Explicit CORS and WebSocket `Origin` allowlist (never `*`).
    pub allowed_origins: Vec<HeaderValue>,
    /// Log formatting mode (`json` or `pretty`).
    pub log_format: LogFormat,
    /// Per-request HTTP timeout.
    pub request_timeout: Duration,
    /// HTTP/1 header read timeout for slow-loris protection.
    pub header_read_timeout: Duration,
    /// Graceful shutdown drain timeout.
    pub shutdown_timeout: Duration,
    /// Maximum JSON request body size in bytes.
    pub max_body_bytes: usize,
    /// Clerk JWT issuer URL (validated if configured; enforced at auth setup).
    pub clerk_issuer: Option<String>,
    /// Clerk JWKS URL (validated if configured; enforced at auth setup).
    pub clerk_jwks_url: Option<String>,
    /// Clerk `azp` allowlist.
    pub clerk_authorized_parties: Vec<String>,
    /// Optional Clerk webhook signing secret (`whsec_...`, redacted in logs/Debug).
    pub clerk_webhook_secret: Option<SecretString>,
    /// Object storage URL (`file://...` or `s3://...`).
    pub blob_store_url: String,
    /// Optional S3/R2 endpoint URL.
    pub s3_endpoint: Option<String>,
    /// Optional S3/R2 access key ID.
    pub s3_access_key_id: Option<String>,
    /// Optional S3/R2 secret access key (redacted in logs/Debug).
    pub s3_secret_access_key: Option<SecretString>,
    /// S3/R2 region name.
    pub s3_region: String,
    /// Optional Stripe secret key (redacted in logs/Debug).
    pub stripe_secret_key: Option<SecretString>,
    /// Optional Stripe webhook signing secret (redacted in logs/Debug).
    pub stripe_webhook_secret: Option<SecretString>,
    /// Optional Stripe Pro price ID.
    pub stripe_price_pro: Option<String>,
    /// Optional Stripe Team price ID.
    pub stripe_price_team: Option<String>,
    /// Idle room eviction timeout in seconds.
    pub room_idle_secs: u64,
    /// Maximum incoming WebSocket frame payload in bytes.
    pub ws_max_message_bytes: usize,
    /// Maximum concurrent WebSocket connections per room.
    pub max_connections_per_room: usize,
    /// Maximum concurrent WebSocket connections per client IP.
    pub max_connections_per_ip: usize,
    /// `PostgreSQL` connection pool configuration.
    pub db_pool: PoolConfig,
}

impl Config {
    /// Load and validate configuration from process environment variables.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_env_with(|key| std::env::var(key).ok())
    }

    /// Load and validate configuration using a custom environment lookup function.
    ///
    /// Useful for deterministic unit tests without mutating process-global state.
    pub fn from_env_with<F>(mut get_env: F) -> Result<Self, ConfigError>
    where
        F: FnMut(&str) -> Option<String>,
    {
        let database_url = parse_required_secret("DATABASE_URL", &mut get_env, |raw| {
            if !raw.starts_with("postgres://") && !raw.starts_with("postgresql://") {
                return Err("must start with postgres:// or postgresql://".to_owned());
            }
            if raw.len() < 20 {
                return Err("connection string is too short".to_owned());
            }
            Ok(())
        })?;

        let (http_bind, metrics_bind) = parse_binds(&mut get_env)?;
        let allowed_origins = parse_allowed_origins(&mut get_env)?;
        let log_format = parse_log_format(&mut get_env)?;
        let timeouts = parse_timeouts(&mut get_env)?;
        let max_body_bytes = parse_usize_range(
            "MAX_BODY_BYTES",
            DEFAULT_MAX_BODY_BYTES,
            1024,
            10 * 1024 * 1024,
            &mut get_env,
        )?;

        let clerk_issuer = parse_optional_url("CLERK_ISSUER", &mut get_env)?;
        let clerk_jwks_url = parse_optional_url("CLERK_JWKS_URL", &mut get_env)?;
        let clerk_authorized_parties = parse_csv_opt("CLERK_AUTHORIZED_PARTIES", &mut get_env);
        let clerk_webhook_secret = parse_optional_secret("CLERK_WEBHOOK_SECRET", &mut get_env)?;
        let blob = parse_blob_config(&mut get_env)?;
        let stripe = parse_stripe_config(&mut get_env)?;
        let realtime = parse_realtime_config(&mut get_env)?;
        let db_pool = parse_db_pool_config(&mut get_env)?;

        Ok(Self {
            database_url,
            http_bind,
            metrics_bind,
            allowed_origins,
            log_format,
            request_timeout: timeouts.request,
            header_read_timeout: timeouts.header_read,
            shutdown_timeout: timeouts.shutdown,
            max_body_bytes,
            clerk_issuer,
            clerk_jwks_url,
            clerk_authorized_parties,
            clerk_webhook_secret,
            blob_store_url: blob.store_url,
            s3_endpoint: blob.endpoint,
            s3_access_key_id: blob.access_key_id,
            s3_secret_access_key: blob.secret_access_key,
            s3_region: blob.region,
            stripe_secret_key: stripe.secret_key,
            stripe_webhook_secret: stripe.webhook_secret,
            stripe_price_pro: stripe.price_pro,
            stripe_price_team: stripe.price_team,
            room_idle_secs: realtime.room_idle_secs,
            ws_max_message_bytes: realtime.ws_max_message_bytes,
            max_connections_per_room: realtime.max_connections_per_room,
            max_connections_per_ip: realtime.max_connections_per_ip,
            db_pool,
        })
    }
}

struct TimeoutConfig {
    request: Duration,
    header_read: Duration,
    shutdown: Duration,
}

struct BlobConfig {
    store_url: String,
    endpoint: Option<String>,
    access_key_id: Option<String>,
    secret_access_key: Option<SecretString>,
    region: String,
}

struct StripeConfig {
    secret_key: Option<SecretString>,
    webhook_secret: Option<SecretString>,
    price_pro: Option<String>,
    price_team: Option<String>,
}

struct RealtimeConfig {
    room_idle_secs: u64,
    ws_max_message_bytes: usize,
    max_connections_per_room: usize,
    max_connections_per_ip: usize,
}

fn parse_binds<F>(get_env: &mut F) -> Result<(SocketAddr, SocketAddr), ConfigError>
where
    F: FnMut(&str) -> Option<String>,
{
    let http_bind = parse_socket_addr("HTTP_BIND", DEFAULT_HTTP_BIND, get_env)?;
    let metrics_bind = parse_socket_addr("METRICS_BIND", DEFAULT_METRICS_BIND, get_env)?;
    if http_bind == metrics_bind && http_bind.port() != 0 {
        return Err(ConfigError::Invalid {
            name: "METRICS_BIND",
            reason: "must differ from HTTP_BIND so metrics stay on an internal port".to_owned(),
        });
    }
    Ok((http_bind, metrics_bind))
}

fn parse_timeouts<F>(get_env: &mut F) -> Result<TimeoutConfig, ConfigError>
where
    F: FnMut(&str) -> Option<String>,
{
    let request = parse_u64_range(
        "REQUEST_TIMEOUT_SECS",
        DEFAULT_REQUEST_TIMEOUT_SECS,
        1,
        300,
        get_env,
    )?;
    let header_read = parse_u64_range(
        "HEADER_READ_TIMEOUT_SECS",
        DEFAULT_HEADER_READ_TIMEOUT_SECS,
        1,
        120,
        get_env,
    )?;
    let shutdown = parse_u64_range(
        "SHUTDOWN_TIMEOUT_SECS",
        DEFAULT_SHUTDOWN_TIMEOUT_SECS,
        1,
        120,
        get_env,
    )?;
    Ok(TimeoutConfig {
        request: Duration::from_secs(request),
        header_read: Duration::from_secs(header_read),
        shutdown: Duration::from_secs(shutdown),
    })
}

fn parse_blob_config<F>(get_env: &mut F) -> Result<BlobConfig, ConfigError>
where
    F: FnMut(&str) -> Option<String>,
{
    let store_url = get_non_empty("BLOB_STORE_URL", get_env)
        .unwrap_or_else(|| DEFAULT_BLOB_STORE_URL.to_owned());
    if !store_url.starts_with("file://") && !store_url.starts_with("s3://") {
        return Err(ConfigError::Invalid {
            name: "BLOB_STORE_URL",
            reason: "must start with file:// or s3://".to_owned(),
        });
    }
    Ok(BlobConfig {
        store_url,
        endpoint: parse_optional_url("S3_ENDPOINT", get_env)?,
        access_key_id: get_non_empty("S3_ACCESS_KEY_ID", get_env),
        secret_access_key: parse_optional_secret("S3_SECRET_ACCESS_KEY", get_env)?,
        region: get_non_empty("S3_REGION", get_env).unwrap_or_else(|| "auto".to_owned()),
    })
}

fn parse_stripe_config<F>(get_env: &mut F) -> Result<StripeConfig, ConfigError>
where
    F: FnMut(&str) -> Option<String>,
{
    Ok(StripeConfig {
        secret_key: parse_optional_secret("STRIPE_SECRET_KEY", get_env)?,
        webhook_secret: parse_optional_secret("STRIPE_WEBHOOK_SECRET", get_env)?,
        price_pro: get_non_empty("STRIPE_PRICE_PRO", get_env),
        price_team: get_non_empty("STRIPE_PRICE_TEAM", get_env),
    })
}

fn parse_realtime_config<F>(get_env: &mut F) -> Result<RealtimeConfig, ConfigError>
where
    F: FnMut(&str) -> Option<String>,
{
    Ok(RealtimeConfig {
        room_idle_secs: parse_u64_range(
            "ROOM_IDLE_SECS",
            DEFAULT_ROOM_IDLE_SECS,
            10,
            86_400,
            get_env,
        )?,
        ws_max_message_bytes: parse_usize_range(
            "WS_MAX_MESSAGE_BYTES",
            DEFAULT_WS_MAX_MESSAGE_BYTES,
            1024,
            16 * 1024 * 1024,
            get_env,
        )?,
        max_connections_per_room: parse_usize_range(
            "MAX_CONNECTIONS_PER_ROOM",
            DEFAULT_MAX_CONNECTIONS_PER_ROOM,
            1,
            10_000,
            get_env,
        )?,
        max_connections_per_ip: parse_usize_range(
            "MAX_CONNECTIONS_PER_IP",
            DEFAULT_MAX_CONNECTIONS_PER_IP,
            1,
            10_000,
            get_env,
        )?,
    })
}

fn parse_db_pool_config<F>(get_env: &mut F) -> Result<PoolConfig, ConfigError>
where
    F: FnMut(&str) -> Option<String>,
{
    let defaults = PoolConfig::default();
    let max_connections = u32::try_from(parse_u64_range(
        "DB_MAX_CONNECTIONS",
        u64::from(defaults.max_connections),
        1,
        200,
        get_env,
    )?)
    .map_err(|_| ConfigError::Invalid {
        name: "DB_MAX_CONNECTIONS",
        reason: "value out of u32 range".to_owned(),
    })?;
    let min_connections = u32::try_from(parse_u64_range(
        "DB_MIN_CONNECTIONS",
        u64::from(defaults.min_connections),
        0,
        200,
        get_env,
    )?)
    .map_err(|_| ConfigError::Invalid {
        name: "DB_MIN_CONNECTIONS",
        reason: "value out of u32 range".to_owned(),
    })?;
    let acquire_timeout = Duration::from_secs(parse_u64_range(
        "DB_ACQUIRE_TIMEOUT_SECS",
        defaults.acquire_timeout.as_secs(),
        1,
        60,
        get_env,
    )?);
    let idle_timeout = Duration::from_secs(parse_u64_range(
        "DB_IDLE_TIMEOUT_SECS",
        defaults.idle_timeout.as_secs(),
        10,
        3600,
        get_env,
    )?);
    let max_lifetime = Duration::from_secs(parse_u64_range(
        "DB_MAX_LIFETIME_SECS",
        defaults.max_lifetime.as_secs(),
        30,
        86_400,
        get_env,
    )?);
    let statement_timeout = Duration::from_secs(parse_u64_range(
        "DB_STATEMENT_TIMEOUT_SECS",
        defaults.statement_timeout.as_secs(),
        1,
        120,
        get_env,
    )?);
    let health_check_timeout = Duration::from_secs(parse_u64_range(
        "DB_HEALTH_CHECK_TIMEOUT_SECS",
        defaults.health_check_timeout.as_secs(),
        1,
        30,
        get_env,
    )?);

    let pool_cfg = PoolConfig {
        max_connections,
        min_connections,
        acquire_timeout,
        idle_timeout,
        max_lifetime,
        statement_timeout,
        health_check_timeout,
    };
    pool_cfg.validate().map_err(|err| ConfigError::Invalid {
        name: "DB_MIN_CONNECTIONS",
        reason: err.to_string(),
    })?;
    Ok(pool_cfg)
}

fn get_non_empty<F>(name: &'static str, get_env: &mut F) -> Option<String>
where
    F: FnMut(&str) -> Option<String>,
{
    get_env(name).and_then(|v| {
        let trimmed = v.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        }
    })
}

fn parse_required_secret<F, V>(
    name: &'static str,
    get_env: &mut F,
    validate: V,
) -> Result<SecretString, ConfigError>
where
    F: FnMut(&str) -> Option<String>,
    V: FnOnce(&str) -> Result<(), String>,
{
    let raw = get_non_empty(name, get_env).ok_or(ConfigError::Missing(name))?;
    if raw.len() < MIN_SECRET_LEN {
        return Err(ConfigError::Invalid {
            name,
            reason: format!("secret must be at least {MIN_SECRET_LEN} characters"),
        });
    }
    validate(&raw).map_err(|reason| ConfigError::Invalid { name, reason })?;
    Ok(SecretString::from(raw))
}

fn parse_optional_secret<F>(
    name: &'static str,
    get_env: &mut F,
) -> Result<Option<SecretString>, ConfigError>
where
    F: FnMut(&str) -> Option<String>,
{
    let Some(raw) = get_non_empty(name, get_env) else {
        return Ok(None);
    };
    if raw.len() < MIN_SECRET_LEN {
        return Err(ConfigError::Invalid {
            name,
            reason: format!("secret must be at least {MIN_SECRET_LEN} characters when set"),
        });
    }
    Ok(Some(SecretString::from(raw)))
}

fn parse_socket_addr<F>(
    name: &'static str,
    default: &str,
    get_env: &mut F,
) -> Result<SocketAddr, ConfigError>
where
    F: FnMut(&str) -> Option<String>,
{
    let raw = get_non_empty(name, get_env).unwrap_or_else(|| default.to_owned());
    raw.parse::<SocketAddr>()
        .map_err(|err| ConfigError::Invalid {
            name,
            reason: format!("invalid socket address '{raw}': {err}"),
        })
}

fn parse_log_format<F>(get_env: &mut F) -> Result<LogFormat, ConfigError>
where
    F: FnMut(&str) -> Option<String>,
{
    let Some(raw) = get_non_empty("LOG_FORMAT", get_env) else {
        return Ok(LogFormat::Json);
    };
    match raw.to_ascii_lowercase().as_str() {
        "json" => Ok(LogFormat::Json),
        "pretty" => Ok(LogFormat::Pretty),
        _ => Err(ConfigError::Invalid {
            name: "LOG_FORMAT",
            reason: format!("expected 'json' or 'pretty', got '{raw}'"),
        }),
    }
}

fn parse_allowed_origins<F>(get_env: &mut F) -> Result<Vec<HeaderValue>, ConfigError>
where
    F: FnMut(&str) -> Option<String>,
{
    let raw = get_non_empty("ALLOWED_ORIGINS", get_env)
        .unwrap_or_else(|| DEFAULT_ALLOWED_ORIGINS.to_owned());
    let mut origins = Vec::new();
    for entry in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        validate_origin(entry)?;
        let header_val = HeaderValue::from_str(entry).map_err(|err| ConfigError::Invalid {
            name: "ALLOWED_ORIGINS",
            reason: format!("invalid header value '{entry}': {err}"),
        })?;
        origins.push(header_val);
    }
    if origins.is_empty() {
        return Err(ConfigError::Invalid {
            name: "ALLOWED_ORIGINS",
            reason: "at least one explicit origin is required".to_owned(),
        });
    }
    Ok(origins)
}

fn validate_origin(origin: &str) -> Result<(), ConfigError> {
    if origin.contains('*') {
        return Err(ConfigError::Invalid {
            name: "ALLOWED_ORIGINS",
            reason: "wildcard origins ('*') are forbidden".to_owned(),
        });
    }
    let rest = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))
        .ok_or_else(|| ConfigError::Invalid {
            name: "ALLOWED_ORIGINS",
            reason: format!("origin '{origin}' must start with http:// or https://"),
        })?;

    if rest.is_empty() || rest.contains('/') || rest.contains('?') || rest.contains('#') {
        return Err(ConfigError::Invalid {
            name: "ALLOWED_ORIGINS",
            reason: format!("origin '{origin}' must not contain path, query, or fragment"),
        });
    }
    if rest.contains('@') {
        return Err(ConfigError::Invalid {
            name: "ALLOWED_ORIGINS",
            reason: format!("origin '{origin}' must not contain userinfo"),
        });
    }
    Ok(())
}

fn parse_optional_url<F>(name: &'static str, get_env: &mut F) -> Result<Option<String>, ConfigError>
where
    F: FnMut(&str) -> Option<String>,
{
    let Some(raw) = get_non_empty(name, get_env) else {
        return Ok(None);
    };
    if !raw.starts_with("https://") && !raw.starts_with("http://") {
        return Err(ConfigError::Invalid {
            name,
            reason: "must start with http:// or https://".to_owned(),
        });
    }
    Ok(Some(raw))
}

fn parse_csv_opt<F>(name: &'static str, get_env: &mut F) -> Vec<String>
where
    F: FnMut(&str) -> Option<String>,
{
    get_non_empty(name, get_env)
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn parse_u64_range<F>(
    name: &'static str,
    default: u64,
    min: u64,
    max: u64,
    get_env: &mut F,
) -> Result<u64, ConfigError>
where
    F: FnMut(&str) -> Option<String>,
{
    let Some(raw) = get_non_empty(name, get_env) else {
        return Ok(default);
    };
    let val: u64 = raw.parse().map_err(|err| ConfigError::Invalid {
        name,
        reason: format!("expected integer, got '{raw}': {err}"),
    })?;
    if val < min || val > max {
        return Err(ConfigError::Invalid {
            name,
            reason: format!("must be between {min} and {max}, got {val}"),
        });
    }
    Ok(val)
}

fn parse_usize_range<F>(
    name: &'static str,
    default: usize,
    min: usize,
    max: usize,
    get_env: &mut F,
) -> Result<usize, ConfigError>
where
    F: FnMut(&str) -> Option<String>,
{
    let Some(raw) = get_non_empty(name, get_env) else {
        return Ok(default);
    };
    let val: usize = raw.parse().map_err(|err| ConfigError::Invalid {
        name,
        reason: format!("expected unsigned integer, got '{raw}': {err}"),
    })?;
    if val < min || val > max {
        return Err(ConfigError::Invalid {
            name,
            reason: format!("must be between {min} and {max}, got {val}"),
        });
    }
    Ok(val)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use secrecy::ExposeSecret;

    use super::*;

    fn valid_env() -> HashMap<&'static str, &'static str> {
        HashMap::from([
            (
                "DATABASE_URL",
                "postgres://inkroom:supersecretpassword@127.0.0.1:5432/inkroom",
            ),
            ("HTTP_BIND", "127.0.0.1:8080"),
            ("METRICS_BIND", "127.0.0.1:9090"),
            (
                "ALLOWED_ORIGINS",
                "http://localhost:5173,https://app.inkroom.dev",
            ),
            ("LOG_FORMAT", "pretty"),
        ])
    }

    fn load_from(map: &HashMap<&'static str, &'static str>) -> Result<Config, ConfigError> {
        Config::from_env_with(|k| map.get(k).map(|v| (*v).to_owned()))
    }

    #[test]
    fn valid_config_loads_and_redacts_secrets_in_debug() {
        let env = valid_env();
        let cfg = load_from(&env).unwrap();
        assert_eq!(cfg.http_bind.port(), 8080);
        assert_eq!(cfg.metrics_bind.port(), 9090);
        assert_eq!(cfg.allowed_origins.len(), 2);
        assert_eq!(cfg.log_format, LogFormat::Pretty);
        assert_eq!(cfg.request_timeout, Duration::from_secs(15));
        assert_eq!(cfg.max_body_bytes, 65_536);

        let debug_str = format!("{cfg:?}");
        assert!(!debug_str.contains("supersecretpassword"));
        assert!(
            cfg.database_url
                .expose_secret()
                .contains("supersecretpassword")
        );
    }

    #[test]
    fn missing_database_url_fails_fast() {
        let mut env = valid_env();
        env.remove("DATABASE_URL");
        let err = load_from(&env).unwrap_err();
        assert!(matches!(err, ConfigError::Missing("DATABASE_URL")));
    }

    #[test]
    fn short_secret_fails_fast() {
        let mut env = valid_env();
        env.insert("DATABASE_URL", "postgres://a:b@c");
        let err = load_from(&env).unwrap_err();
        assert!(matches!(
            err,
            ConfigError::Invalid {
                name: "DATABASE_URL",
                ..
            }
        ));

        let mut env2 = valid_env();
        env2.insert("STRIPE_SECRET_KEY", "sk_short");
        let err2 = load_from(&env2).unwrap_err();
        assert!(matches!(
            err2,
            ConfigError::Invalid {
                name: "STRIPE_SECRET_KEY",
                ..
            }
        ));
    }

    #[test]
    fn wildcard_cors_origin_is_rejected() {
        let mut env = valid_env();
        env.insert("ALLOWED_ORIGINS", "*");
        let err = load_from(&env).unwrap_err();
        assert!(matches!(
            err,
            ConfigError::Invalid {
                name: "ALLOWED_ORIGINS",
                ..
            }
        ));
    }

    #[test]
    fn origin_with_path_is_rejected() {
        let mut env = valid_env();
        env.insert("ALLOWED_ORIGINS", "https://app.inkroom.dev/path");
        let err = load_from(&env).unwrap_err();
        assert!(matches!(
            err,
            ConfigError::Invalid {
                name: "ALLOWED_ORIGINS",
                ..
            }
        ));
    }

    #[test]
    fn same_http_and_metrics_port_is_rejected() {
        let mut env = valid_env();
        env.insert("METRICS_BIND", "127.0.0.1:8080");
        let err = load_from(&env).unwrap_err();
        assert!(matches!(
            err,
            ConfigError::Invalid {
                name: "METRICS_BIND",
                ..
            }
        ));
    }

    #[test]
    fn db_pool_config_parses_overrides_and_rejects_min_gt_max() {
        let mut env = valid_env();
        env.insert("DB_MAX_CONNECTIONS", "32");
        env.insert("DB_MIN_CONNECTIONS", "4");
        env.insert("DB_STATEMENT_TIMEOUT_SECS", "12");
        let cfg = load_from(&env).unwrap();
        assert_eq!(cfg.db_pool.max_connections, 32);
        assert_eq!(cfg.db_pool.min_connections, 4);
        assert_eq!(cfg.db_pool.statement_timeout, Duration::from_secs(12));

        let mut bad_env = valid_env();
        bad_env.insert("DB_MAX_CONNECTIONS", "4");
        bad_env.insert("DB_MIN_CONNECTIONS", "8");
        let err = load_from(&bad_env).unwrap_err();
        assert!(matches!(
            err,
            ConfigError::Invalid {
                name: "DB_MIN_CONNECTIONS",
                ..
            }
        ));
    }
}
