//! Board repository (`boards` table).

use inkroom_core::{
    base64url,
    board::{BoardVisibility, Role, normalize_board_title},
    ids::{BoardId, UserId, WorkspaceId},
    plans::{PlanTier, effective_plan},
    workspace::WorkspaceRole,
};
use sqlx::{PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::error::StoreError;

const MAX_LIST_LIMIT: i64 = 100;
const MAX_CURSOR_BYTES: usize = 128;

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

/// Authorized board context returned by [`BoardRepo::find_authorized_context`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizedBoardContext {
    /// Board metadata.
    pub board: Board,
    /// Caller's role on the board.
    pub role: Role,
    /// Effective plan resolved from workspace (if any) or board owner.
    pub effective_plan: PlanTier,
}

/// Board list scope filter for `GET /api/v1/boards`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BoardScope {
    /// Boards owned by the caller.
    Owned,
    /// Boards shared with the caller (member role is not owner).
    Shared,
    /// All active boards where the caller is a member.
    #[default]
    All,
}

impl BoardScope {
    /// Canonical lowercase query representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Owned => "owned",
            Self::Shared => "shared",
            Self::All => "all",
        }
    }
}

/// Decoded keyset cursor for [`BoardRepo::list_for_user_paginated`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoardCursor {
    /// Last seen `updated_at`.
    pub updated_at: OffsetDateTime,
    /// Last seen `boards.id`.
    pub id: BoardId,
}

impl BoardCursor {
    /// Encode cursor as an opaque URL-safe string.
    pub fn encode(self) -> String {
        let raw = format!("{}:{}", self.updated_at.unix_timestamp_nanos(), self.id);
        base64url::encode(raw.as_bytes())
    }

    /// Decode and validate an opaque cursor string.
    pub fn decode(raw: &str) -> Result<Self, StoreError> {
        if raw.is_empty() || raw.len() > MAX_CURSOR_BYTES {
            return Err(StoreError::InvalidInput {
                field: "cursor",
                reason: "invalid pagination cursor".to_owned(),
            });
        }
        let bytes = base64url::decode(raw).map_err(|_| StoreError::InvalidInput {
            field: "cursor",
            reason: "invalid pagination cursor".to_owned(),
        })?;
        let text = std::str::from_utf8(&bytes).map_err(|_| StoreError::InvalidInput {
            field: "cursor",
            reason: "invalid pagination cursor".to_owned(),
        })?;
        let Some((nanos_str, uuid_str)) = text.split_once(':') else {
            return Err(StoreError::InvalidInput {
                field: "cursor",
                reason: "invalid pagination cursor".to_owned(),
            });
        };
        let nanos: i128 = nanos_str.parse().map_err(|_| StoreError::InvalidInput {
            field: "cursor",
            reason: "invalid pagination cursor".to_owned(),
        })?;
        let updated_at = OffsetDateTime::from_unix_timestamp_nanos(nanos).map_err(|_| {
            StoreError::InvalidInput {
                field: "cursor",
                reason: "invalid pagination cursor".to_owned(),
            }
        })?;
        let id: BoardId = uuid_str.parse().map_err(|_| StoreError::InvalidInput {
            field: "cursor",
            reason: "invalid pagination cursor".to_owned(),
        })?;
        Ok(Self { updated_at, id })
    }
}

/// Cursor-paginated slice of boards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardPage {
    /// Boards in this page.
    pub items: Vec<BoardWithRole>,
    /// Opaque cursor to request the next page, if more items remain.
    pub next_cursor: Option<String>,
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

struct RawAuthorizedBoardRow {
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
    board_role: Option<String>,
    workspace_role: Option<String>,
    owner_plan: String,
    workspace_plan: Option<String>,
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

impl TryFrom<RawAuthorizedBoardRow> for AuthorizedBoardContext {
    type Error = StoreError;

    fn try_from(row: RawAuthorizedBoardRow) -> Result<Self, Self::Error> {
        let board_role: Option<Role> = row.board_role.as_deref().map(str::parse).transpose()?;
        let ws_role: Option<Role> = row
            .workspace_role
            .as_deref()
            .map(str::parse::<WorkspaceRole>)
            .transpose()?
            .map(WorkspaceRole::inherited_board_role);
        let role = match (board_role, ws_role) {
            (Some(b), Some(w)) => b.max(w),
            (Some(b), None) => b,
            (None, Some(w)) => w,
            (None, None) => return Err(StoreError::NotFound),
        };
        let owner_plan = row.owner_plan.parse()?;
        let workspace_plan = row.workspace_plan.as_deref().map(str::parse).transpose()?;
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
        Ok(Self {
            board,
            role,
            effective_plan: effective_plan(owner_plan, workspace_plan),
        })
    }
}

/// Explicit queries for the `boards` table.
pub struct BoardRepo;

impl BoardRepo {
    /// Create a new board with a `UUIDv7` ID and atomically insert its owner into `board_members`.
    pub async fn create(pool: &PgPool, input: CreateBoard) -> Result<Board, StoreError> {
        let normalized_title = normalize_board_title(&input.title)?;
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
            normalized_title,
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

    /// Atomically enforce the owner's board-count plan limit and create a new board.
    pub async fn create_enforcing_limit(
        pool: &PgPool,
        input: CreateBoard,
    ) -> Result<Board, StoreError> {
        let normalized_title = normalize_board_title(&input.title)?;
        let board_id = BoardId::new_v7();
        let workspace_uuid = input.workspace_id.map(WorkspaceId::as_uuid);

        let mut tx = pool.begin().await?;

        let owner_plan_str = sqlx::query_scalar!(
            r#"
            SELECT plan
            FROM users
            WHERE id = $1 AND deleted_at IS NULL
            FOR UPDATE
            "#,
            input.owner_id.as_uuid(),
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(StoreError::NotFound)?;

        let owner_plan: PlanTier = owner_plan_str.parse()?;

        let (workspace_plan, owned_count) = if let Some(ws_id) = workspace_uuid {
            let ws_plan_str = sqlx::query_scalar!(
                r#"
                SELECT w.plan
                FROM workspaces w
                INNER JOIN workspace_members wm ON wm.workspace_id = w.id
                WHERE w.id = $1 AND wm.user_id = $2
                FOR UPDATE
                "#,
                ws_id,
                input.owner_id.as_uuid(),
            )
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(StoreError::NotFound)?;

            let ws_plan: PlanTier = ws_plan_str.parse()?;
            let ws_count = sqlx::query_scalar!(
                r#"
                SELECT COUNT(*) AS "count!"
                FROM boards
                WHERE workspace_id = $1 AND deleted_at IS NULL
                "#,
                ws_id,
            )
            .fetch_one(&mut *tx)
            .await?;
            (Some(ws_plan), ws_count)
        } else {
            let personal_count = sqlx::query_scalar!(
                r#"
                SELECT COUNT(*) AS "count!"
                FROM boards
                WHERE owner_id = $1 AND workspace_id IS NULL AND deleted_at IS NULL
                "#,
                input.owner_id.as_uuid(),
            )
            .fetch_one(&mut *tx)
            .await?;
            (None, personal_count)
        };

        let limits = effective_plan(owner_plan, workspace_plan).limits();

        if !limits.allows_board_creation(owned_count.cast_unsigned()) {
            return Err(StoreError::PlanLimitReached);
        }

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
            normalized_title,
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

    /// Fetch an active board, caller role, and effective plan for server-side `authorize()`.
    pub async fn find_authorized_context<'e, E>(
        executor: E,
        board_id: BoardId,
        user_id: UserId,
    ) -> Result<Option<AuthorizedBoardContext>, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let row = sqlx::query_as!(
            RawAuthorizedBoardRow,
            r#"
            SELECT
                b.id, b.owner_id, b.workspace_id, b.title, b.visibility,
                b.snapshot_key, b.snapshot_update_id, b.object_count, b.size_bytes,
                b.schema_version, b.created_at, b.updated_at, b.last_active_at, b.deleted_at,
                m.role AS "board_role?",
                wm.role AS "workspace_role?",
                owner.plan AS owner_plan,
                w.plan AS "workspace_plan?"
            FROM boards b
            INNER JOIN users owner ON owner.id = b.owner_id
            LEFT JOIN workspaces w ON w.id = b.workspace_id
            LEFT JOIN board_members m ON m.board_id = b.id AND m.user_id = $2
            LEFT JOIN workspace_members wm ON wm.workspace_id = b.workspace_id AND wm.user_id = $2
            WHERE b.id = $1
              AND (m.user_id IS NOT NULL OR wm.user_id IS NOT NULL)
              AND b.deleted_at IS NULL
              AND owner.deleted_at IS NULL
            "#,
            board_id.as_uuid(),
            user_id.as_uuid(),
        )
        .fetch_optional(executor)
        .await?;

        row.map(AuthorizedBoardContext::try_from).transpose()
    }

    /// Returns `true` if `board` exceeds `effective_plan`'s `max_boards` cap (making it read-only
    /// after a plan downgrade without deleting any data).
    pub async fn is_board_over_plan_limit<'e, E>(
        executor: E,
        board: &Board,
        effective_plan: PlanTier,
    ) -> Result<bool, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let Some(max_boards) = effective_plan.limits().max_boards else {
            return Ok(false);
        };

        let earlier_count = if let Some(ws_id) = board.workspace_id {
            sqlx::query_scalar!(
                r#"
                SELECT COUNT(*) AS "count!"
                FROM boards
                WHERE workspace_id = $1
                  AND deleted_at IS NULL
                  AND (created_at < $2 OR (created_at = $2 AND id < $3))
                "#,
                ws_id.as_uuid(),
                board.created_at,
                board.id.as_uuid(),
            )
            .fetch_one(executor)
            .await?
        } else {
            sqlx::query_scalar!(
                r#"
                SELECT COUNT(*) AS "count!"
                FROM boards
                WHERE owner_id = $1
                  AND workspace_id IS NULL
                  AND deleted_at IS NULL
                  AND (created_at < $2 OR (created_at = $2 AND id < $3))
                "#,
                board.owner_id.as_uuid(),
                board.created_at,
                board.id.as_uuid(),
            )
            .fetch_one(executor)
            .await?
        };

        Ok(earlier_count.cast_unsigned() >= u64::from(max_boards))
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
        let page =
            Self::list_for_user_paginated(executor, user_id, BoardScope::All, limit, None).await?;
        Ok(page.items)
    }

    /// List active boards for `user_id` with scope filtering and keyset cursor pagination.
    pub async fn list_for_user_paginated<'e, E>(
        executor: E,
        user_id: UserId,
        scope: BoardScope,
        limit: i64,
        cursor: Option<BoardCursor>,
    ) -> Result<BoardPage, StoreError>
    where
        E: PgExecutor<'e>,
    {
        if !(1..=MAX_LIST_LIMIT).contains(&limit) {
            return Err(StoreError::InvalidInput {
                field: "limit",
                reason: format!("must be between 1 and {MAX_LIST_LIMIT}"),
            });
        }

        let cursor_updated_at = cursor.map(|c| c.updated_at);
        let cursor_id = cursor.map(|c| c.id.as_uuid());
        let fetch_limit = limit + 1;

        let rows = sqlx::query_as!(
            RawBoardWithRoleRow,
            r#"
            SELECT
                b.id, b.owner_id, b.workspace_id, b.title, b.visibility,
                b.snapshot_key, b.snapshot_update_id, b.object_count, b.size_bytes,
                b.schema_version, b.created_at, b.updated_at, b.last_active_at, b.deleted_at,
                CASE
                    WHEN m.role = 'owner' OR wm.role = 'admin' THEN 'owner'
                    WHEN m.role = 'editor' OR wm.role = 'member' THEN 'editor'
                    ELSE 'viewer'
                END AS "role!"
            FROM boards b
            LEFT JOIN board_members m ON m.board_id = b.id AND m.user_id = $1
            LEFT JOIN workspace_members wm ON wm.workspace_id = b.workspace_id AND wm.user_id = $1
            WHERE (m.user_id IS NOT NULL OR wm.user_id IS NOT NULL)
              AND b.deleted_at IS NULL
              AND (
                  $2 = 'all'
                  OR ($2 = 'owned' AND (m.role = 'owner' OR wm.role = 'admin'))
                  OR ($2 = 'shared' AND COALESCE(m.role, '') <> 'owner' AND COALESCE(wm.role, '') <> 'admin')
              )
              AND (
                  $3::timestamptz IS NULL
                  OR b.updated_at < $3
                  OR (b.updated_at = $3 AND b.id < $4)
              )
            ORDER BY b.updated_at DESC, b.id DESC
            LIMIT $5
            "#,
            user_id.as_uuid(),
            scope.as_str(),
            cursor_updated_at,
            cursor_id,
            fetch_limit,
        )
        .fetch_all(executor)
        .await?;

        let mut items: Vec<BoardWithRole> = rows
            .into_iter()
            .map(BoardWithRole::try_from)
            .collect::<Result<Vec<_>, _>>()?;

        let limit_usize = usize::try_from(limit).unwrap_or(0);
        let has_more = items.len() > limit_usize;
        if has_more {
            items.truncate(limit_usize);
        }

        let next_cursor = if has_more {
            items.last().map(|last| {
                BoardCursor {
                    updated_at: last.board.updated_at,
                    id: last.board.id,
                }
                .encode()
            })
        } else {
            None
        };

        Ok(BoardPage { items, next_cursor })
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
        let normalized_title = title.map(normalize_board_title).transpose()?;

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
            normalized_title.as_deref(),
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
