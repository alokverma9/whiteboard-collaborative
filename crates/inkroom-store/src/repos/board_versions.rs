//! Board version history repository (`board_versions`).

use inkroom_core::{
    board::VersionKind,
    ids::{BoardId, UserId, VersionId},
};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::error::StoreError;

/// Persisted version checkpoint metadata (`board_versions`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardVersion {
    /// Version identifier (`UUIDv7`).
    pub id: VersionId,
    /// Owning board ID.
    pub board_id: BoardId,
    /// Checkpoint kind (`auto`, `manual`, `pre_restore`).
    pub kind: VersionKind,
    /// Optional human-readable version name (present for `manual`, null otherwise).
    pub label: Option<String>,
    /// Object-store key for the V2 snapshot blob.
    pub blob_key: String,
    /// Size of the stored V2 blob in bytes.
    pub size_bytes: i64,
    /// Number of objects in the checkpoint.
    pub object_count: i32,
    /// User who created the version (`None` for automatic checkpoints).
    pub created_by: Option<UserId>,
    /// UTC creation timestamp.
    pub created_at: OffsetDateTime,
}

/// Input parameters for inserting a new [`BoardVersion`] row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateBoardVersion {
    /// Pre-generated version ID (matches the object-store key).
    pub id: VersionId,
    /// Owning board ID.
    pub board_id: BoardId,
    /// Checkpoint kind.
    pub kind: VersionKind,
    /// Optional normalized label.
    pub label: Option<String>,
    /// Object-store key where the V2 blob was stored.
    pub blob_key: String,
    /// Stored blob size in bytes.
    pub size_bytes: i64,
    /// Object count at checkpoint time.
    pub object_count: i32,
    /// Creating user, if user-initiated.
    pub created_by: Option<UserId>,
}

struct BoardVersionRow {
    id: Uuid,
    board_id: Uuid,
    kind: String,
    label: Option<String>,
    blob_key: String,
    size_bytes: i64,
    object_count: i32,
    created_by: Option<Uuid>,
    created_at: OffsetDateTime,
}

impl TryFrom<BoardVersionRow> for BoardVersion {
    type Error = StoreError;

    fn try_from(row: BoardVersionRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: VersionId::from_uuid(row.id),
            board_id: BoardId::from_uuid(row.board_id),
            kind: row.kind.parse()?,
            label: row.label,
            blob_key: row.blob_key,
            size_bytes: row.size_bytes,
            object_count: row.object_count,
            created_by: row.created_by.map(UserId::from_uuid),
            created_at: row.created_at,
        })
    }
}

/// Explicit queries for `board_versions`.
pub struct BoardVersionRepo;

impl BoardVersionRepo {
    /// Insert a new version checkpoint metadata row.
    pub async fn insert(
        pool: &PgPool,
        input: &CreateBoardVersion,
    ) -> Result<BoardVersion, StoreError> {
        let clamped_objects = input.object_count.max(0);
        let clamped_bytes = input.size_bytes.max(0);
        let row = sqlx::query_as!(
            BoardVersionRow,
            r#"
            INSERT INTO board_versions (
                id, board_id, kind, label, blob_key, size_bytes, object_count, created_by
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
            RETURNING id, board_id, kind, label, blob_key, size_bytes, object_count, created_by, created_at
            "#,
            input.id.as_uuid(),
            input.board_id.as_uuid(),
            input.kind.as_str(),
            input.label.as_deref(),
            input.blob_key,
            clamped_bytes,
            clamped_objects,
            input.created_by.map(UserId::as_uuid),
        )
        .fetch_one(pool)
        .await?;

        BoardVersion::try_from(row)
    }

    /// List versions for `board_id`, newest first, bounded by `limit`.
    pub async fn list_by_board(
        pool: &PgPool,
        board_id: BoardId,
        limit: i64,
    ) -> Result<Vec<BoardVersion>, StoreError> {
        let clamped_limit = limit.clamp(1, 200);
        let rows = sqlx::query_as!(
            BoardVersionRow,
            r#"
            SELECT id, board_id, kind, label, blob_key, size_bytes, object_count, created_by, created_at
            FROM board_versions
            WHERE board_id = $1
            ORDER BY created_at DESC, id DESC
            LIMIT $2
            "#,
            board_id.as_uuid(),
            clamped_limit,
        )
        .fetch_all(pool)
        .await?;

        rows.into_iter().map(BoardVersion::try_from).collect()
    }

    /// Fetch a single version scoped to `board_id`.
    pub async fn find_by_id(
        pool: &PgPool,
        board_id: BoardId,
        version_id: VersionId,
    ) -> Result<Option<BoardVersion>, StoreError> {
        let row = sqlx::query_as!(
            BoardVersionRow,
            r#"
            SELECT id, board_id, kind, label, blob_key, size_bytes, object_count, created_by, created_at
            FROM board_versions
            WHERE board_id = $1 AND id = $2
            "#,
            board_id.as_uuid(),
            version_id.as_uuid(),
        )
        .fetch_optional(pool)
        .await?;

        row.map(BoardVersion::try_from).transpose()
    }

    /// List expired versions older than `cutoff` for plans with fixed retention (`team` / non-enterprise).
    pub async fn list_expired(
        pool: &PgPool,
        cutoff: OffsetDateTime,
        limit: i64,
    ) -> Result<Vec<BoardVersion>, StoreError> {
        let clamped_limit = limit.clamp(1, 500);
        let rows = sqlx::query_as!(
            BoardVersionRow,
            r#"
            SELECT bv.id, bv.board_id, bv.kind, bv.label, bv.blob_key, bv.size_bytes, bv.object_count, bv.created_by, bv.created_at
            FROM board_versions bv
            INNER JOIN boards b ON b.id = bv.board_id
            INNER JOIN users u ON u.id = b.owner_id
            WHERE bv.created_at < $1
              AND u.plan <> 'enterprise'
            ORDER BY bv.created_at ASC
            LIMIT $2
            "#,
            cutoff,
            clamped_limit,
        )
        .fetch_all(pool)
        .await?;

        rows.into_iter().map(BoardVersion::try_from).collect()
    }

    /// Delete version metadata rows by ID, returning the number of deleted rows.
    pub async fn delete_by_ids(pool: &PgPool, ids: &[VersionId]) -> Result<u64, StoreError> {
        if ids.is_empty() {
            return Ok(0);
        }
        let raw_ids: Vec<Uuid> = ids.iter().map(|id| id.as_uuid()).collect();
        let result = sqlx::query!(
            r#"
            DELETE FROM board_versions
            WHERE id = ANY($1)
            "#,
            &raw_ids,
        )
        .execute(pool)
        .await?;

        Ok(result.rows_affected())
    }
}
