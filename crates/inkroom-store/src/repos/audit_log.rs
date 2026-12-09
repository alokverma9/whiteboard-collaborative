//! Append-only workspace audit log repository (`audit_log` table).

use inkroom_core::ids::{BoardId, UserId, WorkspaceId};
use serde_json::Value;
use sqlx::PgExecutor;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::error::StoreError;

const MAX_AUDIT_LIMIT: i64 = 100;

/// Domain audit log entry mapped from `audit_log`.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditLogEntry {
    /// Monotonic audit log ID.
    pub id: i64,
    /// Acting user ID (if available).
    pub actor_id: Option<UserId>,
    /// Acting user's display name (joined from `users`).
    pub actor_display_name: Option<String>,
    /// Workspace scope ID.
    pub workspace_id: Option<WorkspaceId>,
    /// Optional board scope ID.
    pub board_id: Option<BoardId>,
    /// Canonical action name (e.g. `member.added`, `board.deleted`).
    pub action: String,
    /// Structured non-PII metadata.
    pub metadata: Value,
    /// Creation timestamp (UTC).
    pub created_at: OffsetDateTime,
}

/// Cursor-paginated audit log page.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditLogPage {
    /// Audit entries ordered newest-first.
    pub items: Vec<AuditLogEntry>,
    /// Next pagination cursor (`id` of last item), if more entries exist.
    pub next_cursor: Option<i64>,
}

struct RawAuditLogRow {
    id: i64,
    actor_id: Option<Uuid>,
    actor_display_name: Option<String>,
    workspace_id: Option<Uuid>,
    board_id: Option<Uuid>,
    action: String,
    metadata: Value,
    created_at: OffsetDateTime,
}

impl From<RawAuditLogRow> for AuditLogEntry {
    fn from(row: RawAuditLogRow) -> Self {
        Self {
            id: row.id,
            actor_id: row.actor_id.map(UserId::from_uuid),
            actor_display_name: row.actor_display_name,
            workspace_id: row.workspace_id.map(WorkspaceId::from_uuid),
            board_id: row.board_id.map(BoardId::from_uuid),
            action: row.action,
            metadata: row.metadata,
            created_at: row.created_at,
        }
    }
}

/// Explicit queries for the `audit_log` table.
pub struct AuditLogRepo;

impl AuditLogRepo {
    /// Append an audit log event (`S-23`: never store tokens, doc contents, or IP addresses).
    pub async fn record<'e, E>(
        executor: E,
        actor_id: Option<UserId>,
        workspace_id: Option<WorkspaceId>,
        board_id: Option<BoardId>,
        action: &str,
        metadata: Value,
    ) -> Result<i64, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let id = sqlx::query_scalar!(
            r#"
            INSERT INTO audit_log (actor_id, workspace_id, board_id, action, metadata)
            VALUES ($1, $2, $3, $4, $5)
            RETURNING id
            "#,
            actor_id.map(UserId::as_uuid),
            workspace_id.map(WorkspaceId::as_uuid),
            board_id.map(BoardId::as_uuid),
            action,
            metadata,
        )
        .fetch_one(executor)
        .await?;

        Ok(id)
    }

    /// List audit log entries for `workspace_id`, newest first, using keyset pagination on `id`.
    pub async fn list_for_workspace<'e, E>(
        executor: E,
        workspace_id: WorkspaceId,
        limit: i64,
        cursor: Option<i64>,
    ) -> Result<AuditLogPage, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let clamped_limit = limit.clamp(1, MAX_AUDIT_LIMIT);
        let fetch_limit = clamped_limit + 1;

        let mut rows = sqlx::query_as!(
            RawAuditLogRow,
            r#"
            SELECT
                a.id,
                a.actor_id,
                u.display_name AS actor_display_name,
                a.workspace_id,
                a.board_id,
                a.action,
                a.metadata,
                a.created_at
            FROM audit_log a
            LEFT JOIN users u ON u.id = a.actor_id
            WHERE a.workspace_id = $1
              AND ($2::bigint IS NULL OR a.id < $2)
            ORDER BY a.id DESC
            LIMIT $3
            "#,
            workspace_id.as_uuid(),
            cursor,
            fetch_limit,
        )
        .fetch_all(executor)
        .await?;

        let limit_usize = usize::try_from(clamped_limit).unwrap_or(0);
        let has_more = rows.len() > limit_usize;
        if has_more {
            rows.truncate(limit_usize);
        }

        let items: Vec<AuditLogEntry> = rows.into_iter().map(AuditLogEntry::from).collect();
        let next_cursor = if has_more {
            items.last().map(|item| item.id)
        } else {
            None
        };

        Ok(AuditLogPage { items, next_cursor })
    }
}
