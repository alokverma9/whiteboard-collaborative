//! Board CRDT update log and snapshot metadata repository (`board_updates`, `boards`).

use bytes::Bytes;
use inkroom_core::{
    ids::BoardId,
    plans::{PlanTier, effective_plan},
};
use sqlx::PgPool;

use crate::error::StoreError;

/// Persisted snapshot metadata and effective plan loaded when spawning a room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardPersistenceState {
    /// Board ID.
    pub board_id: BoardId,
    /// Object-store key of the latest compacted V2 snapshot, if any.
    pub snapshot_key: Option<String>,
    /// Highest `board_updates.id` already folded into `snapshot_key`.
    pub snapshot_update_id: i64,
    /// Cached object count stored on `boards`.
    pub object_count: i32,
    /// Cached snapshot size in bytes stored on `boards`.
    pub size_bytes: i64,
    /// Effective subscription plan resolved from board owner/workspace.
    pub effective_plan: PlanTier,
}

/// One row from the append-only `board_updates` log (V2-encoded merged updates).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardUpdateRow {
    /// Monotonic identity row ID.
    pub id: i64,
    /// V2-encoded Yjs update bytes.
    pub data: Bytes,
}

/// Explicit queries for `board_updates` and board snapshot metadata.
pub struct BoardUpdatesRepo;

impl BoardUpdatesRepo {
    /// Load board snapshot metadata, effective plan, and uncompacted `board_updates` tail.
    ///
    /// Returns `Ok(None)` if the board (or its owner) does not exist or is soft-deleted.
    pub async fn load_persistence_state(
        pool: &PgPool,
        board_id: BoardId,
    ) -> Result<Option<(BoardPersistenceState, Vec<BoardUpdateRow>)>, StoreError> {
        let board_row = sqlx::query!(
            r#"
            SELECT
                b.snapshot_key,
                b.snapshot_update_id,
                b.object_count,
                b.size_bytes,
                u.plan AS owner_plan
            FROM boards b
            INNER JOIN users u ON u.id = b.owner_id
            WHERE b.id = $1
              AND b.deleted_at IS NULL
              AND u.deleted_at IS NULL
            "#,
            board_id.as_uuid(),
        )
        .fetch_optional(pool)
        .await?;

        let Some(row) = board_row else {
            return Ok(None);
        };

        let owner_plan: PlanTier = row.owner_plan.parse()?;
        let state = BoardPersistenceState {
            board_id,
            snapshot_key: row.snapshot_key,
            snapshot_update_id: row.snapshot_update_id,
            object_count: row.object_count,
            size_bytes: row.size_bytes,
            effective_plan: effective_plan(owner_plan, None),
        };

        let tail_rows = sqlx::query!(
            r#"
            SELECT id, data
            FROM board_updates
            WHERE board_id = $1 AND id > $2
            ORDER BY id ASC
            "#,
            board_id.as_uuid(),
            state.snapshot_update_id,
        )
        .fetch_all(pool)
        .await?;

        let tail = tail_rows
            .into_iter()
            .map(|r| BoardUpdateRow {
                id: r.id,
                data: Bytes::from(r.data),
            })
            .collect();

        Ok(Some((state, tail)))
    }

    /// Append a V2-encoded update batch to `board_updates` and update board activity metadata.
    ///
    /// Returns the newly assigned `board_updates.id`.
    pub async fn append_update(
        pool: &PgPool,
        board_id: BoardId,
        data: &[u8],
        object_count: i32,
    ) -> Result<i64, StoreError> {
        let clamped_objects = object_count.max(0);
        let mut tx = pool.begin().await?;

        let updated = sqlx::query!(
            r#"
            UPDATE boards
            SET object_count = $2,
                updated_at = now(),
                last_active_at = now()
            WHERE id = $1
              AND deleted_at IS NULL
            "#,
            board_id.as_uuid(),
            clamped_objects,
        )
        .execute(&mut *tx)
        .await?;

        if updated.rows_affected() == 0 {
            return Err(StoreError::NotFound);
        }

        let inserted = sqlx::query!(
            r#"
            INSERT INTO board_updates (board_id, data)
            VALUES ($1, $2)
            RETURNING id
            "#,
            board_id.as_uuid(),
            data,
        )
        .fetch_one(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(inserted.id)
    }

    /// Record a compacted snapshot in `boards` and prune `board_updates` through `snapshot_update_id`.
    pub async fn record_compaction(
        pool: &PgPool,
        board_id: BoardId,
        snapshot_key: &str,
        snapshot_update_id: i64,
        object_count: i32,
        size_bytes: i64,
    ) -> Result<(), StoreError> {
        let clamped_objects = object_count.max(0);
        let clamped_size = size_bytes.max(0);
        let clamped_seq = snapshot_update_id.max(0);

        let mut tx = pool.begin().await?;

        let updated = sqlx::query!(
            r#"
            UPDATE boards
            SET snapshot_key = $2,
                snapshot_update_id = GREATEST(snapshot_update_id, $3),
                object_count = $4,
                size_bytes = $5,
                updated_at = now(),
                last_active_at = now()
            WHERE id = $1
              AND deleted_at IS NULL
            "#,
            board_id.as_uuid(),
            snapshot_key,
            clamped_seq,
            clamped_objects,
            clamped_size,
        )
        .execute(&mut *tx)
        .await?;

        if updated.rows_affected() == 0 {
            return Err(StoreError::NotFound);
        }

        sqlx::query!(
            r#"
            DELETE FROM board_updates
            WHERE board_id = $1
              AND id <= $2
            "#,
            board_id.as_uuid(),
            clamped_seq,
        )
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(())
    }
}
