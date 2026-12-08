//! Error types for the persistence layer.

use inkroom_core::board::{ParseEnumError, TitleError};
use thiserror::Error;

/// Errors returned by `inkroom-store` connection pools, migrations, and repositories.
#[derive(Debug, Error)]
pub enum StoreError {
    /// Database driver or query error from `sqlx`.
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),

    /// Database migration execution or validation error.
    #[error("migration error: {0}")]
    Migration(#[from] sqlx::migrate::MigrateError),

    /// Stored row contained an invalid domain enum string.
    #[error("domain decode error: {0}")]
    Domain(#[from] ParseEnumError),

    /// Board title validation failed.
    #[error("invalid title: {0}")]
    Title(#[from] TitleError),

    /// Invalid pool configuration or query input parameter.
    #[error("invalid store input for {field}: {reason}")]
    InvalidInput {
        /// Field or parameter name.
        field: &'static str,
        /// Safe validation reason.
        reason: String,
    },

    /// Expected entity was not found or was soft-deleted.
    #[error("record not found")]
    NotFound,

    /// Plan quota limit prevented the operation.
    #[error("plan limit reached")]
    PlanLimitReached,

    /// State conflict (for example, attempting to remove or demote a board owner).
    #[error("conflict: {0}")]
    Conflict(&'static str),

    /// Health check or database probe timed out.
    #[error("database operation timed out")]
    Timeout,

    /// Object storage backend error.
    #[error("blob store error: {0}")]
    Blob(#[from] object_store::Error),

    /// Invalid object storage path/key.
    #[error("invalid blob path: {0}")]
    BlobPath(#[from] object_store::path::Error),
}

impl StoreError {
    /// Returns `true` if the underlying `PostgreSQL` error is a unique-constraint violation (`23505`).
    pub fn is_unique_violation(&self) -> bool {
        self.has_sqlstate("23505")
    }

    /// Returns `true` if the underlying `PostgreSQL` error is a foreign-key violation (`23503`).
    pub fn is_foreign_key_violation(&self) -> bool {
        self.has_sqlstate("23503")
    }

    /// Returns `true` if the underlying `PostgreSQL` error is a check-constraint violation (`23514`).
    pub fn is_check_violation(&self) -> bool {
        self.has_sqlstate("23514")
    }

    fn has_sqlstate(&self, expected: &str) -> bool {
        matches!(
            self,
            Self::Database(sqlx::Error::Database(db_err))
                if db_err.code().as_deref() == Some(expected)
        )
    }
}
