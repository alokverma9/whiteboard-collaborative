//! Board membership repository (`board_members` table).

use inkroom_core::{
    board::Role,
    ids::{BoardId, UserId},
};
use sqlx::PgExecutor;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::error::StoreError;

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
}
