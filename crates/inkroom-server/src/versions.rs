//! Version history REST API handlers and 30-day retention sweeper (`P14-02`, `P14-04`).

use axum::{
    Json,
    body::Bytes,
    extract::{Path, State},
    http::{StatusCode, header},
    response::IntoResponse,
};
use inkroom_core::{
    board::{Action, VersionKind, normalize_version_label},
    ids::{BoardId, UserId, VersionId},
};
use inkroom_realtime::persistence::{
    LoadedRoomState, PersistedUpdate, apply_restore_forward_edit, build_doc_from_loaded,
    count_doc_objects, encode_doc_v2, merge_v1_updates_to_v2, v2_snapshot_to_v1,
};
use inkroom_store::{
    AuditLogRepo, BlobStore, BoardUpdatesRepo, BoardVersion, BoardVersionRepo, CreateBoardVersion,
    PgPool, StoreError,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use time::{Duration as TimeDuration, OffsetDateTime};

use crate::{
    auth::AuthUser,
    authz::authorize,
    error::{AppError, ErrorCode},
    http::AppState,
    validation::{ValidatedJson, map_store_error, parse_id},
};

const DEFAULT_VERSIONS_LIMIT: i64 = 100;
/// Default retention window for Team plan version history (`docs/PRD.md`, `P14-02`).
pub const DEFAULT_RETENTION_DAYS: i64 = 30;
const RETENTION_BATCH_SIZE: i64 = 200;

/// Canonical `Version` JSON response (`docs/API_SPEC.md`).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionResponse {
    /// Version `UUIDv7` identifier.
    pub id: VersionId,
    /// Checkpoint kind (`auto`, `manual`, `pre_restore`).
    pub kind: VersionKind,
    /// Optional human-readable label.
    pub label: Option<String>,
    /// Creation timestamp (RFC 3339 UTC).
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// User who created this version, or `null` for automatic checkpoints.
    pub created_by: Option<UserId>,
    /// Number of objects in the checkpoint.
    pub object_count: i32,
}

impl From<BoardVersion> for VersionResponse {
    fn from(v: BoardVersion) -> Self {
        Self {
            id: v.id,
            kind: v.kind,
            label: v.label,
            created_at: v.created_at,
            created_by: v.created_by,
            object_count: v.object_count,
        }
    }
}

/// Request payload for `POST /api/v1/boards/{id}/versions`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateVersionRequest {
    /// Desired version label (Unicode NFC normalized, 1–120 chars).
    pub label: String,
}

/// Response payload for `POST /api/v1/boards/{id}/versions/{versionId}/restore`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreVersionResponse {
    /// ID of the version that was restored.
    pub restored_version_id: VersionId,
    /// ID of the automatic `pre_restore` checkpoint created before applying the restore.
    pub pre_restore_version_id: VersionId,
}

fn require_version_history_plan(limits: &inkroom_core::plans::PlanLimits) -> Result<(), AppError> {
    if !limits.has_version_history() {
        return Err(AppError::new(
            ErrorCode::PlanLimitReached,
            "Version history requires a Team or Enterprise plan.",
        ));
    }
    Ok(())
}

pub(crate) fn require_blob_store(state: &AppState) -> Result<&BlobStore, AppError> {
    state
        .blob_store()
        .ok_or_else(|| AppError::new(ErrorCode::Busy, "Blob store is not initialized."))
}

/// `GET /api/v1/boards/{id}/versions` — list version checkpoints newest first.
pub async fn list_versions(
    State(state): State<AppState>,
    user: AuthUser,
    Path(raw_board_id): Path<String>,
) -> Result<Json<Vec<VersionResponse>>, AppError> {
    let pool = state.require_pool()?;
    let board_id: BoardId = parse_id(&raw_board_id, "boardId")?;
    let auth = authorize(pool, user.user.id, board_id, Action::View).await?;
    require_version_history_plan(&auth.effective_plan.limits())?;

    let versions = BoardVersionRepo::list_by_board(pool, board_id, DEFAULT_VERSIONS_LIMIT)
        .await
        .map_err(map_store_error)?;

    Ok(Json(
        versions.into_iter().map(VersionResponse::from).collect(),
    ))
}

/// `POST /api/v1/boards/{id}/versions` — create a manual named version checkpoint (editor+).
pub async fn create_version(
    State(state): State<AppState>,
    user: AuthUser,
    Path(raw_board_id): Path<String>,
    ValidatedJson(body): ValidatedJson<CreateVersionRequest>,
) -> Result<(StatusCode, Json<VersionResponse>), AppError> {
    let pool = state.require_pool()?;
    let blob_store = require_blob_store(&state)?;
    let board_id: BoardId = parse_id(&raw_board_id, "boardId")?;
    let auth = authorize(pool, user.user.id, board_id, Action::CreateVersion).await?;
    require_version_history_plan(&auth.effective_plan.limits())?;

    let label = normalize_version_label(&body.label)
        .map_err(|err| AppError::new(ErrorCode::ValidationFailed, err.to_string()))?;

    let (snapshot_v2, object_count) = match state.rooms().capture_snapshot(board_id).await {
        Some(live) => live,
        None => load_and_encode_persisted_doc(pool, blob_store, board_id).await?,
    };

    let version = persist_version_blob_and_row(
        pool,
        blob_store,
        board_id,
        VersionKind::Manual,
        Some(label),
        Some(user.user.id),
        snapshot_v2,
        object_count,
    )
    .await?;

    if let Some(ws_id) = auth.board.workspace_id
        && let Err(err) = AuditLogRepo::record(
            pool,
            Some(user.user.id),
            Some(ws_id),
            Some(board_id),
            "version.created",
            json!({ "versionId": version.id }),
        )
        .await
    {
        tracing::warn!(error = %err, "failed to write version.created audit log");
    }

    Ok((StatusCode::CREATED, Json(VersionResponse::from(version))))
}

/// `GET /api/v1/boards/{id}/versions/{versionId}/snapshot` — download Yjs V1 update for preview.
pub async fn get_version_snapshot(
    State(state): State<AppState>,
    user: AuthUser,
    Path((raw_board_id, raw_version_id)): Path<(String, String)>,
) -> Result<impl IntoResponse, AppError> {
    let pool = state.require_pool()?;
    let blob_store = require_blob_store(&state)?;
    let board_id: BoardId = parse_id(&raw_board_id, "boardId")?;
    let version_id: VersionId = parse_id(&raw_version_id, "versionId")?;
    let auth = authorize(pool, user.user.id, board_id, Action::View).await?;
    require_version_history_plan(&auth.effective_plan.limits())?;

    let version = BoardVersionRepo::find_by_id(pool, board_id, version_id)
        .await
        .map_err(map_store_error)?
        .ok_or_else(|| AppError::not_found("Version not found."))?;

    let v2_bytes = blob_store
        .get_snapshot(&version.blob_key)
        .await
        .map_err(map_store_error)?;
    let v1_bytes = v2_snapshot_to_v1(&v2_bytes).map_err(|err| AppError::Internal(err.into()))?;

    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/octet-stream")],
        v1_bytes,
    ))
}

/// `POST /api/v1/boards/{id}/versions/{versionId}/restore` — create `pre_restore` checkpoint and
/// apply the target version as a single forward edit (`202 Accepted`, owner/admin).
pub async fn restore_version(
    State(state): State<AppState>,
    user: AuthUser,
    Path((raw_board_id, raw_version_id)): Path<(String, String)>,
) -> Result<(StatusCode, Json<RestoreVersionResponse>), AppError> {
    let pool = state.require_pool()?;
    let blob_store = require_blob_store(&state)?;
    let board_id: BoardId = parse_id(&raw_board_id, "boardId")?;
    let version_id: VersionId = parse_id(&raw_version_id, "versionId")?;
    let auth = authorize(pool, user.user.id, board_id, Action::RestoreVersion).await?;
    require_version_history_plan(&auth.effective_plan.limits())?;

    let version = BoardVersionRepo::find_by_id(pool, board_id, version_id)
        .await
        .map_err(map_store_error)?
        .ok_or_else(|| AppError::not_found("Version not found."))?;

    let target_v2 = blob_store
        .get_snapshot(&version.blob_key)
        .await
        .map_err(map_store_error)?;

    let detail = match version.label.as_deref() {
        Some(label) => format!("Board restored to \"{label}\"."),
        None => "Board restored to an earlier checkpoint.".to_owned(),
    };

    let restore_res = if let Some(res) = state
        .rooms()
        .restore_version(board_id, target_v2.clone(), detail)
        .await
    {
        res.map_err(|err| AppError::Internal(err.into()))?
    } else {
        let loaded = load_persisted_room_state(pool, blob_store, board_id).await?;
        let (doc, _) =
            build_doc_from_loaded(&loaded).map_err(|err| AppError::Internal(err.into()))?;
        let res = apply_restore_forward_edit(&doc, &target_v2)
            .map_err(|err| AppError::Internal(err.into()))?;
        if !res.forward_update_v1.is_empty() && res.forward_update_v1.as_ref() != [0, 0] {
            let merged_v2 = merge_v1_updates_to_v2(std::slice::from_ref(&res.forward_update_v1))
                .map_err(|err| AppError::Internal(err.into()))?;
            let obj_count = i32::try_from(res.new_object_count).unwrap_or(i32::MAX);
            BoardUpdatesRepo::append_update(pool, board_id, &merged_v2, obj_count)
                .await
                .map_err(map_store_error)?;
        }
        res
    };

    let pre_object_count = i32::try_from(restore_res.pre_object_count).unwrap_or(i32::MAX);
    let pre_restore_version = persist_version_blob_and_row(
        pool,
        blob_store,
        board_id,
        VersionKind::PreRestore,
        None,
        Some(user.user.id),
        restore_res.pre_restore_v2,
        pre_object_count,
    )
    .await?;

    record_version_restored_audit(
        pool,
        auth.board.workspace_id,
        board_id,
        version.id,
        pre_restore_version.id,
        user.user.id,
    )
    .await;

    Ok((
        StatusCode::ACCEPTED,
        Json(RestoreVersionResponse {
            restored_version_id: version.id,
            pre_restore_version_id: pre_restore_version.id,
        }),
    ))
}

/// Persist `version.restored` audit event (`P14-04`, `P17-02`).
async fn record_version_restored_audit(
    pool: &PgPool,
    workspace_id: Option<inkroom_core::ids::WorkspaceId>,
    board_id: BoardId,
    restored_version_id: VersionId,
    pre_restore_version_id: VersionId,
    actor_id: UserId,
) {
    if let Some(ws_id) = workspace_id
        && let Err(err) = AuditLogRepo::record(
            pool,
            Some(actor_id),
            Some(ws_id),
            Some(board_id),
            "version.restored",
            json!({
                "restoredVersionId": restored_version_id,
                "preRestoreVersionId": pre_restore_version_id,
            }),
        )
        .await
    {
        tracing::warn!(error = %err, "failed to write version.restored audit log");
    }
    tracing::info!(
        audit_action = "version.restored",
        %board_id,
        %restored_version_id,
        %pre_restore_version_id,
        %actor_id,
        "board version restored"
    );
}

async fn load_persisted_room_state(
    pool: &PgPool,
    blob_store: &BlobStore,
    board_id: BoardId,
) -> Result<LoadedRoomState, AppError> {
    let Some((state, tail_rows)) = BoardUpdatesRepo::load_persistence_state(pool, board_id)
        .await
        .map_err(map_store_error)?
    else {
        return Err(AppError::not_found("Board not found."));
    };

    let snapshot = match state.snapshot_key {
        Some(key) => Some(
            blob_store
                .get_snapshot(&key)
                .await
                .map_err(map_store_error)?,
        ),
        None => None,
    };

    let tail_updates = tail_rows
        .into_iter()
        .map(|r| PersistedUpdate {
            id: r.id,
            data: r.data,
        })
        .collect();

    Ok(LoadedRoomState {
        snapshot,
        snapshot_update_id: state.snapshot_update_id,
        tail_updates,
        plan_limits: state.effective_plan.limits(),
    })
}

pub(crate) async fn load_and_encode_persisted_doc(
    pool: &PgPool,
    blob_store: &BlobStore,
    board_id: BoardId,
) -> Result<(Bytes, i32), AppError> {
    let loaded = load_persisted_room_state(pool, blob_store, board_id).await?;
    let (doc, _) = build_doc_from_loaded(&loaded).map_err(|err| AppError::Internal(err.into()))?;
    let snapshot_v2 = encode_doc_v2(&doc);
    let object_count = i32::try_from(count_doc_objects(&doc)).unwrap_or(i32::MAX);
    Ok((snapshot_v2, object_count))
}

#[expect(clippy::too_many_arguments)]
async fn persist_version_blob_and_row(
    pool: &PgPool,
    blob_store: &BlobStore,
    board_id: BoardId,
    kind: VersionKind,
    label: Option<String>,
    created_by: Option<UserId>,
    snapshot_v2: Bytes,
    object_count: i32,
) -> Result<BoardVersion, AppError> {
    let version_id = VersionId::new_v7();
    let size_bytes = i64::try_from(snapshot_v2.len()).unwrap_or(i64::MAX);
    let blob_key = blob_store
        .put_version(board_id, version_id, snapshot_v2)
        .await
        .map_err(map_store_error)?;

    match BoardVersionRepo::insert(
        pool,
        &CreateBoardVersion {
            id: version_id,
            board_id,
            kind,
            label,
            blob_key: blob_key.clone(),
            size_bytes,
            object_count,
            created_by,
        },
    )
    .await
    {
        Ok(version) => Ok(version),
        Err(err) => {
            if let Err(cleanup_err) = blob_store.delete_blob(&blob_key).await {
                tracing::warn!(%blob_key, error = %cleanup_err, "failed to clean up orphan version blob");
            }
            Err(match err {
                StoreError::NotFound => AppError::not_found("Board not found."),
                other => map_store_error(other),
            })
        }
    }
}

/// Delete expired version blobs and database rows older than `retention_days`.
pub async fn sweep_expired_versions(
    pool: &PgPool,
    blob_store: &BlobStore,
    retention_days: i64,
) -> Result<usize, StoreError> {
    let cutoff = OffsetDateTime::now_utc() - TimeDuration::days(retention_days.max(1));
    let mut total_deleted = 0_usize;

    loop {
        let expired = BoardVersionRepo::list_expired(pool, cutoff, RETENTION_BATCH_SIZE).await?;
        if expired.is_empty() {
            break;
        }

        let mut deleted_ids = Vec::with_capacity(expired.len());
        for version in &expired {
            if let Err(err) = blob_store.delete_blob(&version.blob_key).await {
                tracing::warn!(
                    version_id = %version.id,
                    blob_key = %version.blob_key,
                    error = %err,
                    "failed to delete expired version blob"
                );
                continue;
            }
            deleted_ids.push(version.id);
        }

        if deleted_ids.is_empty() {
            break;
        }

        let count = BoardVersionRepo::delete_by_ids(pool, &deleted_ids).await?;
        total_deleted = total_deleted.saturating_add(usize::try_from(count).unwrap_or(0));

        if expired.len() < usize::try_from(RETENTION_BATCH_SIZE).unwrap_or(200) {
            break;
        }
    }

    Ok(total_deleted)
}
