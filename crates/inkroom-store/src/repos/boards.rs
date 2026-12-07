//! Board repository (`boards` table).

use inkroom_core::{
    board::{BoardVisibility, Role},
    ids::{BoardId, UserId, WorkspaceId},
};
use sqlx::{PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::error::StoreError;

const MAX_TITLE_CHARS: usize = 120;
const MAX_LIST_LIMIT: i64 = 100;

/// Domain board record mapped from `boards`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    /// Internal `UUIDv7` primary key.
    pub id: BoardId,
    /// Board owner (`users.id`).
    pub owner_id: UserId,
    /// Optional team workspace (`workspaces.id`).
    pub workspace_id: Option<WorkspaceId>,
    /// Board title (1–120 characters).
    pub title: String,
    /// Sharing visibility setting.
    pub visibility: BoardVisibility,
    /// Object-store key of the latest compacted snapshot (`V2`).
    pub snapshot_key: Option<String>,
    /// Highest `board_updates.id` folded into `snapshot_key`.
    pub snapshot_update_id: i64,
    /// Current object count in the CRDT document.
    pub object_count: i32,
    /// Encoded CRDT snapshot size in bytes.
    pub size_bytes: i64,
    /// CRDT document schema version.
    pub schema_version: i16,
    /// Creation timestamp (UTC).
    pub created_at: OffsetDateTime,
    /// Last metadata/content update timestamp (UTC).
    pub updated_at: OffsetDateTime,
    /// Last collaborative activity timestamp (UTC).
    pub last_active_at: OffsetDateTime,
    /// Soft-deletion timestamp.
    pub deleted_at: Option<OffsetDateTime>,
}

/// Board coupled with a specific member's [`Role`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardWithRole {
    /// Board metadata.
    pub board: Board,
    /// Caller's role on the board.
    pub role: Role,
}

/// Input parameters for creating a new board.
#[derive(Debug, Clone)]
pub struct CreateBoard {
    /// Owner user ID.
    pub owner_id: UserId,
    /// Optional workspace ID.
    pub workspace_id: Option<WorkspaceId>,
    /// Board title (1–120 characters).
    pub title: String,
    /// Initial board visibility.
    pub visibility: BoardVisibility,
}

struct RawBoardRow {
    id: Uuid,
    owner_id: Uuid,
    workspace_id: Option<Uuid>,
    title: String,
    visibility: String,
    snapshot_key: Option<String>,
    snapshot_update_id: i64,
    object_count: i32,
    size_bytes: i64,
    schema_version: i16,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
    last_active_at: OffsetDateTime,
    deleted_at: Option<OffsetDateTime>,
}

struct RawBoardWithRoleRow {
    id: Uuid,
    owner_id: Uuid,
    workspace_id: Option<Uuid>,
    title: String,
    visibility: String,
    snapshot_key: Option<String>,
    snapshot_update_id: i64,
    object_count: i32,
    size_bytes: i64,
    schema_version: i16,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
    last_active_at: OffsetDateTime,
    deleted_at: Option<OffsetDateTime>,
    role: String,
}

impl TryFrom<RawBoardRow> for Board {
    type Error = StoreError;

    fn try_from(row: RawBoardRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: BoardId::from_uuid(row.id),
            owner_id: UserId::from_uuid(row.owner_id),
            workspace_id: row.workspace_id.map(WorkspaceId::from_uuid),
            title: row.title,
            visibility: row.visibility.parse()?,
            snapshot_key: row.snapshot_key,
            snapshot_update_id: row.snapshot_update_id,
            object_count: row.object_count,
            size_bytes: row.size_bytes,
            schema_version: row.schema_version,
            created_at: row.created_at,
            updated_at: row.updated_at,
            last_active_at: row.last_active_at,
            deleted_at: row.deleted_at,
        })
    }
}

impl TryFrom<RawBoardWithRoleRow> for BoardWithRole {
    type Error = StoreError;

    fn try_from(row: RawBoardWithRoleRow) -> Result<Self, Self::Error> {
        let role = row.role.parse()?;
        let board = Board::try_from(RawBoardRow {
            id: row.id,
            owner_id: row.owner_id,
            workspace_id: row.workspace_id,
            title: row.title,
            visibility: row.visibility,
            snapshot_key: row.snapshot_key,
            snapshot_update_id: row.snapshot_update_id,
            object_count: row.object_count,
            size_bytes: row.size_bytes,
            schema_version: row.schema_version,
            created_at: row.created_at,
            updated_at: row.updated_at,
            last_active_at: row.last_active_at,
            deleted_at: row.deleted_at,
        })?;
        Ok(Self { board, role })
    }
}

fn validate_title(title: &str) -> Result<(), StoreError> {
    let char_len = title.chars().count();
    if char_len == 0 || char_len > MAX_TITLE_CHARS {
        return Err(StoreError::InvalidInput {
            field: "title",
            reason: format!("must be between 1 and {MAX_TITLE_CHARS} characters"),
        });
    }
    Ok(())
}

/// Explicit queries for the `boards` table.
pub struct BoardRepo;

impl BoardRepo {
    /// Create a new board with a `UUIDv7` ID and atomically insert its owner into `board_members`.
    pub async fn create(pool: &PgPool, input: CreateBoard) -> Result<Board, StoreError> {
        validate_title(&input.title)?;
        let board_id = BoardId::new_v7();
        let workspace_uuid = input.workspace_id.map(WorkspaceId::as_uuid);

        let mut tx = pool.begin().await?;

        let raw_board = sqlx::query_as!(
            RawBoardRow,
            r#"
            INSERT INTO boards (id, owner_id, workspace_id, title, visibility)
            VALUES ($1, $2, $3, $4, $5)
            RETURNING
                id, owner_id, workspace_id, title, visibility,
                snapshot_key, snapshot_update_id, object_count, size_bytes,
                schema_version, created_at, updated_at, last_active_at, deleted_at
            "#,
            board_id.as_uuid(),
            input.owner_id.as_uuid(),
            workspace_uuid,
            input.title,
            input.visibility.as_str(),
        )
        .fetch_one(&mut *tx)
        .await?;

        sqlx::query!(
            r#"
            INSERT INTO board_members (board_id, user_id, role)
            VALUES ($1, $2, $3)
            "#,
            board_id.as_uuid(),
            input.owner_id.as_uuid(),
            Role::Owner.as_str(),
        )
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        raw_board.try_into()
    }

    /// Fetch an active (non-deleted) board by ID.
    pub async fn find_by_id<'e, E>(
        executor: E,
        board_id: BoardId,
    ) -> Result<Option<Board>, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let row = sqlx::query_as!(
            RawBoardRow,
            r#"
            SELECT
                id, owner_id, workspace_id, title, visibility,
                snapshot_key, snapshot_update_id, object_count, size_bytes,
                schema_version, created_at, updated_at, last_active_at, deleted_at
            FROM boards
            WHERE id = $1 AND deleted_at IS NULL
            "#,
            board_id.as_uuid(),
        )
        .fetch_optional(executor)
        .await?;

        row.map(Board::try_from).transpose()
    }

    /// Fetch an active board along with `user_id`'s membership role.
    pub async fn find_for_member<'e, E>(
        executor: E,
        board_id: BoardId,
        user_id: UserId,
    ) -> Result<Option<BoardWithRole>, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let row = sqlx::query_as!(
            RawBoardWithRoleRow,
            r#"
            SELECT
                b.id, b.owner_id, b.workspace_id, b.title, b.visibility,
                b.snapshot_key, b.snapshot_update_id, b.object_count, b.size_bytes,
                b.schema_version, b.created_at, b.updated_at, b.last_active_at, b.deleted_at,
                m.role
            FROM boards b
            INNER JOIN board_members m ON m.board_id = b.id
            WHERE b.id = $1 AND m.user_id = $2 AND b.deleted_at IS NULL
            "#,
            board_id.as_uuid(),
            user_id.as_uuid(),
        )
        .fetch_optional(executor)
        .await?;

        row.map(BoardWithRole::try_from).transpose()
    }

    /// List active boards where `user_id` is a member, ordered by most recently updated.
    pub async fn list_for_user<'e, E>(
        executor: E,
        user_id: UserId,
        limit: i64,
    ) -> Result<Vec<BoardWithRole>, StoreError>
    where
        E: PgExecutor<'e>,
    {
        if !(1..=MAX_LIST_LIMIT).contains(&limit) {
            return Err(StoreError::InvalidInput {
                field: "limit",
                reason: format!("must be between 1 and {MAX_LIST_LIMIT}"),
            });
        }

        let rows = sqlx::query_as!(
            RawBoardWithRoleRow,
            r#"
            SELECT
                b.id, b.owner_id, b.workspace_id, b.title, b.visibility,
                b.snapshot_key, b.snapshot_update_id, b.object_count, b.size_bytes,
                b.schema_version, b.created_at, b.updated_at, b.last_active_at, b.deleted_at,
                m.role
            FROM boards b
            INNER JOIN board_members m ON m.board_id = b.id
            WHERE m.user_id = $1 AND b.deleted_at IS NULL
            ORDER BY b.updated_at DESC, b.id DESC
            LIMIT $2
            "#,
            user_id.as_uuid(),
            limit,
        )
        .fetch_all(executor)
        .await?;

        rows.into_iter().map(BoardWithRole::try_from).collect()
    }

    /// Update board title and/or visibility for an active board.
    pub async fn update_metadata<'e, E>(
        executor: E,
        board_id: BoardId,
        title: Option<&str>,
        visibility: Option<BoardVisibility>,
    ) -> Result<Option<Board>, StoreError>
    where
        E: PgExecutor<'e>,
    {
        if let Some(new_title) = title {
            validate_title(new_title)?;
        }

        let row = sqlx::query_as!(
            RawBoardRow,
            r#"
            UPDATE boards
            SET title = COALESCE($2, title),
                visibility = COALESCE($3, visibility),
                updated_at = now()
            WHERE id = $1 AND deleted_at IS NULL
            RETURNING
                id, owner_id, workspace_id, title, visibility,
                snapshot_key, snapshot_update_id, object_count, size_bytes,
                schema_version, created_at, updated_at, last_active_at, deleted_at
            "#,
            board_id.as_uuid(),
            title,
            visibility.map(BoardVisibility::as_str),
        )
        .fetch_optional(executor)
        .await?;

        row.map(Board::try_from).transpose()
    }

    /// Soft-delete an active board, returning `true` if a row was marked deleted.
    pub async fn soft_delete<'e, E>(executor: E, board_id: BoardId) -> Result<bool, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let res = sqlx::query!(
            r#"
            UPDATE boards
            SET deleted_at = now(),
                updated_at = now()
            WHERE id = $1 AND deleted_at IS NULL
            "#,
            board_id.as_uuid(),
        )
        .execute(executor)
        .await?;

        Ok(res.rows_affected() > 0)
    }
}
