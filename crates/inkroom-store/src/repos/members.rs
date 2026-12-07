//! Board membership repository (`board_members` table).

use inkroom_core::{
    board::{CollaboratorRole, Role},
    ids::{BoardId, UserId},
    plans::PlanLimits,
};
use sqlx::{PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::error::StoreError;

/// Outcome of [`MemberRepo::remove_checked`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveMemberOutcome {
    /// Non-owner member was removed.
    Removed,
    /// User was not a member of the board (or board/user missing).
    NotFound,
    /// Target user is the board owner and cannot be removed or self-leave.
    CannotRemoveOwner,
}

/// Raw board membership record (`board_members`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardMember {
    /// Board ID.
    pub board_id: BoardId,
    /// Member user ID.
    pub user_id: UserId,
    /// Assigned role on the board.
    pub role: Role,
    /// Inviter user ID if added via invite/share link.
    pub invited_by: Option<UserId>,
    /// Membership creation timestamp (UTC).
    pub created_at: OffsetDateTime,
}

/// Member record joined with public user profile fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardMemberProfile {
    /// Member user ID.
    pub user_id: UserId,
    /// Member display name.
    pub display_name: String,
    /// Optional member avatar URL.
    pub avatar_url: Option<String>,
    /// Assigned role on the board.
    pub role: Role,
    /// Membership creation timestamp (UTC).
    pub created_at: OffsetDateTime,
}

struct RawBoardMemberRow {
    board_id: Uuid,
    user_id: Uuid,
    role: String,
    invited_by: Option<Uuid>,
    created_at: OffsetDateTime,
}

struct RawBoardMemberProfileRow {
    user_id: Uuid,
    display_name: String,
    avatar_url: Option<String>,
    role: String,
    created_at: OffsetDateTime,
}

impl TryFrom<RawBoardMemberRow> for BoardMember {
    type Error = StoreError;

    fn try_from(row: RawBoardMemberRow) -> Result<Self, Self::Error> {
        Ok(Self {
            board_id: BoardId::from_uuid(row.board_id),
            user_id: UserId::from_uuid(row.user_id),
            role: row.role.parse()?,
            invited_by: row.invited_by.map(UserId::from_uuid),
            created_at: row.created_at,
        })
    }
}

impl TryFrom<RawBoardMemberProfileRow> for BoardMemberProfile {
    type Error = StoreError;

    fn try_from(row: RawBoardMemberProfileRow) -> Result<Self, Self::Error> {
        Ok(Self {
            user_id: UserId::from_uuid(row.user_id),
            display_name: row.display_name,
            avatar_url: row.avatar_url,
            role: row.role.parse()?,
            created_at: row.created_at,
        })
    }
}

/// Explicit queries for the `board_members` table.
pub struct MemberRepo;

impl MemberRepo {
    /// Insert or update a board member's role.
    ///
    /// Attempting to assign [`Role::Owner`] when the board already has a different owner
    /// fails with a unique violation (`idx_board_members_one_owner`).
    pub async fn upsert<'e, E>(
        executor: E,
        board_id: BoardId,
        user_id: UserId,
        role: Role,
        invited_by: Option<UserId>,
    ) -> Result<BoardMember, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let invited_by_uuid = invited_by.map(UserId::as_uuid);
        let row = sqlx::query_as!(
            RawBoardMemberRow,
            r#"
            INSERT INTO board_members (board_id, user_id, role, invited_by)
            VALUES ($1, $2, $3, $4)
            ON CONFLICT (board_id, user_id) DO UPDATE
            SET role = EXCLUDED.role,
                invited_by = COALESCE(EXCLUDED.invited_by, board_members.invited_by)
            RETURNING board_id, user_id, role, invited_by, created_at
            "#,
            board_id.as_uuid(),
            user_id.as_uuid(),
            role.as_str(),
            invited_by_uuid,
        )
        .fetch_one(executor)
        .await?;

        row.try_into()
    }

    /// Look up a user's role on an active (non-deleted) board.
    pub async fn find_role<'e, E>(
        executor: E,
        board_id: BoardId,
        user_id: UserId,
    ) -> Result<Option<Role>, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let role_str = sqlx::query_scalar!(
            r#"
            SELECT m.role
            FROM board_members m
            INNER JOIN boards b ON b.id = m.board_id
            WHERE m.board_id = $1 AND m.user_id = $2 AND b.deleted_at IS NULL
            "#,
            board_id.as_uuid(),
            user_id.as_uuid(),
        )
        .fetch_optional(executor)
        .await?;

        role_str
            .map(|s| s.parse().map_err(StoreError::from))
            .transpose()
    }

    /// List all active-user members for a board.
    pub async fn list_for_board<'e, E>(
        executor: E,
        board_id: BoardId,
    ) -> Result<Vec<BoardMemberProfile>, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let rows = sqlx::query_as!(
            RawBoardMemberProfileRow,
            r#"
            SELECT m.user_id, u.display_name, u.avatar_url, m.role, m.created_at
            FROM board_members m
            INNER JOIN users u ON u.id = m.user_id
            WHERE m.board_id = $1 AND u.deleted_at IS NULL
            ORDER BY m.created_at ASC, m.user_id ASC
            "#,
            board_id.as_uuid(),
        )
        .fetch_all(executor)
        .await?;

        rows.into_iter().map(BoardMemberProfile::try_from).collect()
    }

    /// Remove a non-owner member from a board, returning `true` if a row was deleted.
    pub async fn remove<'e, E>(
        executor: E,
        board_id: BoardId,
        user_id: UserId,
    ) -> Result<bool, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let res = sqlx::query!(
            r#"
            DELETE FROM board_members
            WHERE board_id = $1 AND user_id = $2 AND role <> 'owner'
            "#,
            board_id.as_uuid(),
            user_id.as_uuid(),
        )
        .execute(executor)
        .await?;

        Ok(res.rows_affected() > 0)
    }

    /// Atomically add or update a non-owner collaborator while enforcing `limits.max_collaborators_per_board`.
    ///
    /// Updating an existing collaborator's role does not consume an additional seat.
    pub async fn upsert_within_limit(
        pool: &PgPool,
        board_id: BoardId,
        user_id: UserId,
        role: CollaboratorRole,
        invited_by: Option<UserId>,
        limits: &PlanLimits,
    ) -> Result<BoardMember, StoreError> {
        let mut tx = pool.begin().await?;

        let board_exists = sqlx::query_scalar!(
            r#"
            SELECT id
            FROM boards
            WHERE id = $1 AND deleted_at IS NULL
            FOR UPDATE
            "#,
            board_id.as_uuid(),
        )
        .fetch_optional(&mut *tx)
        .await?
        .is_some();
        if !board_exists {
            return Err(StoreError::NotFound);
        }

        let target_active = sqlx::query_scalar!(
            r#"
            SELECT id
            FROM users
            WHERE id = $1 AND deleted_at IS NULL
            "#,
            user_id.as_uuid(),
        )
        .fetch_optional(&mut *tx)
        .await?
        .is_some();
        if !target_active {
            return Err(StoreError::NotFound);
        }

        let existing_role = sqlx::query_scalar!(
            r#"
            SELECT role
            FROM board_members
            WHERE board_id = $1 AND user_id = $2
            "#,
            board_id.as_uuid(),
            user_id.as_uuid(),
        )
        .fetch_optional(&mut *tx)
        .await?;

        if let Some(role_str) = existing_role {
            let current: Role = role_str.parse()?;
            if matches!(current, Role::Owner) {
                return Err(StoreError::Conflict("cannot change the board owner's role"));
            }
        } else {
            let member_count = sqlx::query_scalar!(
                r#"
                SELECT COUNT(*) AS "count!"
                FROM board_members m
                INNER JOIN users u ON u.id = m.user_id
                WHERE m.board_id = $1 AND u.deleted_at IS NULL
                "#,
                board_id.as_uuid(),
            )
            .fetch_one(&mut *tx)
            .await?;

            if !limits.allows_collaborator(member_count.cast_unsigned()) {
                return Err(StoreError::PlanLimitReached);
            }
        }

        let invited_by_uuid = invited_by.map(UserId::as_uuid);
        let row = sqlx::query_as!(
            RawBoardMemberRow,
            r#"
            INSERT INTO board_members (board_id, user_id, role, invited_by)
            VALUES ($1, $2, $3, $4)
            ON CONFLICT (board_id, user_id) DO UPDATE
            SET role = EXCLUDED.role,
                invited_by = COALESCE(EXCLUDED.invited_by, board_members.invited_by)
            RETURNING board_id, user_id, role, invited_by, created_at
            "#,
            board_id.as_uuid(),
            user_id.as_uuid(),
            role.as_str(),
            invited_by_uuid,
        )
        .fetch_one(&mut *tx)
        .await?;

        tx.commit().await?;
        row.try_into()
    }

    /// Look up `user_id` on `board_id` and remove them if they are a non-owner member.
    pub async fn remove_checked(
        pool: &PgPool,
        board_id: BoardId,
        user_id: UserId,
    ) -> Result<RemoveMemberOutcome, StoreError> {
        let mut tx = pool.begin().await?;

        let existing_role = sqlx::query_scalar!(
            r#"
            SELECT m.role
            FROM board_members m
            INNER JOIN users u ON u.id = m.user_id
            WHERE m.board_id = $1 AND m.user_id = $2 AND u.deleted_at IS NULL
            FOR UPDATE OF m
            "#,
            board_id.as_uuid(),
            user_id.as_uuid(),
        )
        .fetch_optional(&mut *tx)
        .await?;

        let Some(role_str) = existing_role else {
            return Ok(RemoveMemberOutcome::NotFound);
        };

        let role: Role = role_str.parse()?;
        if matches!(role, Role::Owner) {
            return Ok(RemoveMemberOutcome::CannotRemoveOwner);
        }

        sqlx::query!(
            r#"
            DELETE FROM board_members
            WHERE board_id = $1 AND user_id = $2 AND role <> 'owner'
            "#,
            board_id.as_uuid(),
            user_id.as_uuid(),
        )
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(RemoveMemberOutcome::Removed)
    }
}
