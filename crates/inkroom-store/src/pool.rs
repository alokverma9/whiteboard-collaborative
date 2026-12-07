//! `PostgreSQL` connection pool, health check, and migration runner.

use std::str::FromStr;
use std::time::Duration;

use sqlx::{
    PgPool,
    migrate::Migrator,
    postgres::{PgConnectOptions, PgPoolOptions},
};

use crate::error::StoreError;

/// Embedded forward-only SQL migrations (`migrations/`).
pub static MIGRATOR: Migrator = sqlx::migrate!("../../migrations");

const DEFAULT_MAX_CONNECTIONS: u32 = 20;
const DEFAULT_MIN_CONNECTIONS: u32 = 2;
const DEFAULT_ACQUIRE_TIMEOUT_SECS: u64 = 5;
const DEFAULT_IDLE_TIMEOUT_SECS: u64 = 300;
const DEFAULT_MAX_LIFETIME_SECS: u64 = 1800;
const DEFAULT_STATEMENT_TIMEOUT_SECS: u64 = 5;
const DEFAULT_HEALTH_CHECK_TIMEOUT_SECS: u64 = 2;

/// Connection pool tuning and timeout configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolConfig {
    /// Maximum number of connections maintained by the pool.
    pub max_connections: u32,
    /// Minimum idle connections kept warm.
    pub min_connections: u32,
    /// Maximum time to wait when acquiring a connection from the pool.
    pub acquire_timeout: Duration,
    /// Maximum idle duration before an unused connection is closed.
    pub idle_timeout: Duration,
    /// Maximum total lifetime of a pooled connection.
    pub max_lifetime: Duration,
    /// Per-statement server-side `statement_timeout` applied on each connection.
    pub statement_timeout: Duration,
    /// Timeout used by [`check_health`] when probing `/readyz`.
    pub health_check_timeout: Duration,
}

impl Default for PoolConfig {
    fn default() -> Self {
        Self {
            max_connections: DEFAULT_MAX_CONNECTIONS,
            min_connections: DEFAULT_MIN_CONNECTIONS,
            acquire_timeout: Duration::from_secs(DEFAULT_ACQUIRE_TIMEOUT_SECS),
            idle_timeout: Duration::from_secs(DEFAULT_IDLE_TIMEOUT_SECS),
            max_lifetime: Duration::from_secs(DEFAULT_MAX_LIFETIME_SECS),
            statement_timeout: Duration::from_secs(DEFAULT_STATEMENT_TIMEOUT_SECS),
            health_check_timeout: Duration::from_secs(DEFAULT_HEALTH_CHECK_TIMEOUT_SECS),
        }
    }
}

impl PoolConfig {
    /// Validate pool invariants prior to opening connections.
    pub fn validate(&self) -> Result<(), StoreError> {
        if self.max_connections == 0 {
            return Err(StoreError::InvalidInput {
                field: "max_connections",
                reason: "must be at least 1".to_owned(),
            });
        }
        if self.min_connections > self.max_connections {
            return Err(StoreError::InvalidInput {
                field: "min_connections",
                reason: "cannot exceed max_connections".to_owned(),
            });
        }
        if self.acquire_timeout.is_zero() {
            return Err(StoreError::InvalidInput {
                field: "acquire_timeout",
                reason: "must be greater than zero".to_owned(),
            });
        }
        if self.statement_timeout.is_zero() {
            return Err(StoreError::InvalidInput {
                field: "statement_timeout",
                reason: "must be greater than zero".to_owned(),
            });
        }
        if self.health_check_timeout.is_zero() {
            return Err(StoreError::InvalidInput {
                field: "health_check_timeout",
                reason: "must be greater than zero".to_owned(),
            });
        }
        Ok(())
    }
}

fn build_pool_options(config: &PoolConfig) -> PgPoolOptions {
    let statement_timeout_ms = format!("{}ms", config.statement_timeout.as_millis());
    PgPoolOptions::new()
        .max_connections(config.max_connections)
        .min_connections(config.min_connections)
        .acquire_timeout(config.acquire_timeout)
        .idle_timeout(Some(config.idle_timeout))
        .max_lifetime(Some(config.max_lifetime))
        .after_connect(move |conn, _meta| {
            let timeout = statement_timeout_ms.clone();
            Box::pin(async move {
                let _ = sqlx::query_scalar!(
                    "SELECT set_config('statement_timeout', $1, false)",
                    timeout
                )
                .fetch_one(conn)
                .await?;
                Ok(())
            })
        })
}

/// Build and connect a `PostgreSQL` [`PgPool`] with bounded sizes, timeouts, and per-session `statement_timeout`.
pub async fn connect_pool(database_url: &str, config: &PoolConfig) -> Result<PgPool, StoreError> {
    config.validate()?;
    let connect_opts = PgConnectOptions::from_str(database_url)?;
    let pool = build_pool_options(config)
        .connect_with(connect_opts)
        .await?;
    Ok(pool)
}

/// Build a lazy [`PgPool`] (connects on demand) for startup or tests where the DB may warm up asynchronously.
pub fn connect_pool_lazy(database_url: &str, config: &PoolConfig) -> Result<PgPool, StoreError> {
    config.validate()?;
    let connect_opts = PgConnectOptions::from_str(database_url)?;
    Ok(build_pool_options(config).connect_lazy_with(connect_opts))
}

/// Verify database connectivity and query responsiveness within `timeout`.
pub async fn check_health(pool: &PgPool, timeout: Duration) -> Result<(), StoreError> {
    let probe = async {
        let one = sqlx::query_scalar!("SELECT 1 AS one")
            .fetch_one(pool)
            .await?;
        if one != Some(1) {
            return Err(StoreError::Database(sqlx::Error::RowNotFound));
        }
        Ok(())
    };

    tokio::time::timeout(timeout, probe)
        .await
        .map_err(|_| StoreError::Timeout)?
}

/// Run all pending forward-only migrations embedded from `migrations/`.
pub async fn run_migrations(pool: &PgPool) -> Result<(), StoreError> {
    MIGRATOR.run(pool).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_config_validation_rejects_invalid_bounds() {
        let mut cfg = PoolConfig::default();
        assert!(cfg.validate().is_ok());

        cfg.max_connections = 0;
        assert!(matches!(
            cfg.validate(),
            Err(StoreError::InvalidInput {
                field: "max_connections",
                ..
            })
        ));

        cfg = PoolConfig {
            min_connections: 10,
            max_connections: 5,
            ..PoolConfig::default()
        };
        assert!(matches!(
            cfg.validate(),
            Err(StoreError::InvalidInput {
                field: "min_connections",
                ..
            })
        ));

        cfg = PoolConfig {
            statement_timeout: Duration::ZERO,
            ..PoolConfig::default()
        };
        assert!(matches!(
            cfg.validate(),
            Err(StoreError::InvalidInput {
                field: "statement_timeout",
                ..
            })
        ));
    }
}
