//! User repository (`users` table).

use inkroom_core::{
    ids::{BoardId, UserId},
    plans::PlanTier,
};
use sqlx::{PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::error::StoreError;

/// Domain user record mapped from `users`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    /// Internal `UUIDv7` primary key.
    pub id: UserId,
    /// Clerk `sub` identifier.
    pub clerk_user_id: String,
    /// User display name (never email).
    pub display_name: String,
    /// Optional avatar image URL.
    pub avatar_url: Option<String>,
    /// Effective account plan tier.
    pub plan: PlanTier,
    /// Row creation timestamp (UTC).
    pub created_at: OffsetDateTime,
    /// Last profile/plan update timestamp (UTC).
    pub updated_at: OffsetDateTime,
    /// Soft-deletion timestamp when account deletion is requested.
    pub deleted_at: Option<OffsetDateTime>,
}

/// Input parameters for upserting a user from a verified Clerk JWT.
#[derive(Debug, Clone, Copy)]
pub struct UpsertUser<'a> {
    /// Clerk `sub` claim.
    pub clerk_user_id: &'a str,
    /// Display name from session claim (falls back to `"Anonymous"` if blank).
    pub display_name: &'a str,
    /// Optional avatar URL from session claim.
    pub avatar_url: Option<&'a str>,
}

struct RawUserRow {
    id: Uuid,
    clerk_user_id: String,
    display_name: String,
    avatar_url: Option<String>,
    plan: String,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
    deleted_at: Option<OffsetDateTime>,
}

impl TryFrom<RawUserRow> for User {
    type Error = StoreError;

    fn try_from(row: RawUserRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: UserId::from_uuid(row.id),
            clerk_user_id: row.clerk_user_id,
            display_name: row.display_name,
            avatar_url: row.avatar_url,
            plan: row.plan.parse()?,
            created_at: row.created_at,
            updated_at: row.updated_at,
            deleted_at: row.deleted_at,
        })
    }
}

/// Explicit queries for the `users` table.
pub struct UserRepo;

impl UserRepo {
    /// Insert a new user (with `UUIDv7` ID) or update their profile by `clerk_user_id`.
    ///
    /// Soft-deleted users are never resurrected and return [`StoreError::NotFound`].
    pub async fn upsert_by_clerk_id<'e, E>(
        executor: E,
        input: UpsertUser<'_>,
    ) -> Result<User, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let clerk_id = input.clerk_user_id.trim();
        if clerk_id.is_empty() {
            return Err(StoreError::InvalidInput {
                field: "clerk_user_id",
                reason: "must not be empty".to_owned(),
            });
        }

        let display_name = {
            let trimmed = input.display_name.trim();
            if trimmed.is_empty() {
                "Anonymous"
            } else {
                trimmed
            }
        };

        let new_id = UserId::new_v7();
        let row = sqlx::query_as!(
            RawUserRow,
            r#"
            INSERT INTO users (id, clerk_user_id, display_name, avatar_url)
            VALUES ($1, $2, $3, $4)
            ON CONFLICT (clerk_user_id) DO UPDATE
            SET display_name = EXCLUDED.display_name,
                avatar_url = EXCLUDED.avatar_url,
                updated_at = now()
            WHERE users.deleted_at IS NULL
            RETURNING id, clerk_user_id, display_name, avatar_url, plan, created_at, updated_at, deleted_at
            "#,
            new_id.as_uuid(),
            clerk_id,
            display_name,
            input.avatar_url,
        )
        .fetch_optional(executor)
        .await?;

        let raw = row.ok_or(StoreError::NotFound)?;
        raw.try_into()
    }

    /// Fetch an active (non-deleted) user by internal [`UserId`].
    pub async fn find_by_id<'e, E>(executor: E, id: UserId) -> Result<Option<User>, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let row = sqlx::query_as!(
            RawUserRow,
            r#"
            SELECT id, clerk_user_id, display_name, avatar_url, plan, created_at, updated_at, deleted_at
            FROM users
            WHERE id = $1 AND deleted_at IS NULL
            "#,
            id.as_uuid(),
        )
        .fetch_optional(executor)
        .await?;

        row.map(User::try_from).transpose()
    }

    /// Fetch an active (non-deleted) user by Clerk `sub` ID.
    pub async fn find_by_clerk_id<'e, E>(
        executor: E,
        clerk_user_id: &str,
    ) -> Result<Option<User>, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let row = sqlx::query_as!(
            RawUserRow,
            r#"
            SELECT id, clerk_user_id, display_name, avatar_url, plan, created_at, updated_at, deleted_at
            FROM users
            WHERE clerk_user_id = $1 AND deleted_at IS NULL
            "#,
            clerk_user_id,
        )
        .fetch_optional(executor)
        .await?;

        row.map(User::try_from).transpose()
    }

    /// Update an active user's plan tier.
    pub async fn update_plan<'e, E>(
        executor: E,
        id: UserId,
        plan: PlanTier,
    ) -> Result<Option<User>, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let row = sqlx::query_as!(
            RawUserRow,
            r#"
            UPDATE users
            SET plan = $2,
                updated_at = now()
            WHERE id = $1 AND deleted_at IS NULL
            RETURNING id, clerk_user_id, display_name, avatar_url, plan, created_at, updated_at, deleted_at
            "#,
            id.as_uuid(),
            plan.as_str(),
        )
        .fetch_optional(executor)
        .await?;

        row.map(User::try_from).transpose()
    }

    /// Count active (non-deleted) boards owned by `owner_id`.
    pub async fn count_owned_active_boards<'e, E>(
        executor: E,
        owner_id: UserId,
    ) -> Result<i64, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let count = sqlx::query_scalar!(
            r#"
            SELECT COUNT(*) AS "count!"
            FROM boards
            WHERE owner_id = $1 AND deleted_at IS NULL
            "#,
            owner_id.as_uuid(),
        )
        .fetch_one(executor)
        .await?;

        Ok(count)
    }

    /// Soft-delete a user account, scrub PII (`display_name`, `avatar_url`), remove
    /// non-owner board/workspace memberships, and soft-delete all active boards owned
    /// by the user.
    ///
    /// Returns `Ok(None)` if the user does not exist or was already deleted, or
    /// `Ok(Some(deleted_board_ids))` on success.
    pub async fn soft_delete_account(
        pool: &PgPool,
        user_id: UserId,
    ) -> Result<Option<Vec<BoardId>>, StoreError> {
        let mut tx = pool.begin().await?;

        let deleted_user = sqlx::query_scalar!(
            r#"
            UPDATE users
            SET deleted_at = now(),
                display_name = 'Deleted User',
                avatar_url = NULL,
                updated_at = now()
            WHERE id = $1 AND deleted_at IS NULL
            RETURNING id
            "#,
            user_id.as_uuid(),
        )
        .fetch_optional(&mut *tx)
        .await?;

        if deleted_user.is_none() {
            tx.rollback().await?;
            return Ok(None);
        }

        let deleted_board_rows = sqlx::query_scalar!(
            r#"
            UPDATE boards
            SET deleted_at = now(),
                updated_at = now()
            WHERE owner_id = $1 AND deleted_at IS NULL
            RETURNING id
            "#,
            user_id.as_uuid(),
        )
        .fetch_all(&mut *tx)
        .await?;

        sqlx::query!(
            r#"
            DELETE FROM board_members
            WHERE user_id = $1
            "#,
            user_id.as_uuid(),
        )
        .execute(&mut *tx)
        .await?;

        sqlx::query!(
            r#"
            DELETE FROM workspace_members
            WHERE user_id = $1
            "#,
            user_id.as_uuid(),
        )
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        Ok(Some(
            deleted_board_rows
                .into_iter()
                .map(BoardId::from_uuid)
                .collect(),
        ))
    }
}
