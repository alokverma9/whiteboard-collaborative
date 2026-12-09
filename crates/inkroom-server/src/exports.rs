//! HTTP handler for board exports (`POST /api/v1/boards/{id}/exports`).
//!
//! Enforces `Action::Export`, plan gating (PDF paid), 40 MP pixel-area cap,
//! bounded concurrency via `Semaphore` (`503 busy` + `Retry-After`), `spawn_blocking`,
//! and a hard 30 s rendering timeout (`docs/API_SPEC.md`, `docs/SECURITY.md` S-21).

use std::time::{Duration, Instant};

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderValue, StatusCode, header},
    response::IntoResponse,
};
use inkroom_core::board::Action;
use inkroom_core::ids::{BoardId, VersionId};
use inkroom_core::plans::ExportFormat;
use inkroom_export::render::{MAX_EXPORT_SCALE, MIN_EXPORT_SCALE};
use inkroom_export::{
    ExportBackground, ExportBounds, ExportError, ExportOptions, ExportScope, Scene, export_pdf,
    export_png, validate_pixel_area, write_svg,
};
use inkroom_store::BoardVersionRepo;
use serde::Deserialize;

use crate::auth::AuthUser;
use crate::authz::authorize;
use crate::error::{AppError, ErrorCode};
use crate::http::AppState;
use crate::validation::{map_store_error, parse_id};
use crate::versions::{load_and_encode_persisted_doc, require_blob_store};

const EXPORT_TIMEOUT: Duration = Duration::from_secs(30);
const EXPORT_BUSY_RETRY_SECS: u64 = 5;

const fn default_scale() -> f64 {
    1.0
}

/// Request body for `POST /api/v1/boards/{id}/exports`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportRequest {
    /// Output format (`"svg"`, `"png"`, or `"pdf"`).
    pub format: ExportFormat,
    /// Region scope (`"all"` or `"bounds"`).
    #[serde(default)]
    pub scope: ExportScope,
    /// Explicit world-space bounds when `scope == "bounds"`.
    pub bounds: Option<ExportBounds>,
    /// Raster scale factor (`0.25..=8.0`, default `1.0`).
    #[serde(default = "default_scale")]
    pub scale: f64,
    /// Canvas background mode (`"transparent"`, `"white"`, or `"dark"`).
    #[serde(default)]
    pub background: ExportBackground,
    /// Optional historical version ID to export instead of live board state.
    pub version_id: Option<String>,
}

/// `POST /api/v1/boards/{id}/exports` — export a board (or historical version) as SVG, PNG, or PDF.
pub async fn export_board(
    State(state): State<AppState>,
    user: AuthUser,
    Path(raw_board_id): Path<String>,
    Json(body): Json<ExportRequest>,
) -> Result<impl IntoResponse, AppError> {
    let pool = state.require_pool()?;
    let blob_store = require_blob_store(&state)?;
    let board_id: BoardId = parse_id(&raw_board_id, "boardId")?;

    // 1. Authz + plan gating
    let auth = authorize(pool, user.user.id, board_id, Action::Export).await?;
    let limits = auth.effective_plan.limits();
    if !limits.allows_export(body.format) {
        return Err(AppError::new(
            ErrorCode::PlanLimitReached,
            "PDF export requires a Pro or Team plan.",
        ));
    }

    // 2. Request validation (bounds, scale, 40 MP pre-check when bounds are known)
    validate_export_request(&body)?;

    // 3. Acquire export semaphore permit (503 busy + Retry-After if saturated)
    let _permit = state
        .export_semaphore()
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            AppError::busy(
                EXPORT_BUSY_RETRY_SECS,
                "Export workers are currently busy; please retry shortly.",
            )
        })?;

    // 4. Load V2 snapshot bytes (either specific version or live/persisted board)
    let snapshot_v2 = load_export_snapshot(
        &state,
        pool,
        blob_store,
        board_id,
        body.version_id.as_deref(),
        limits.has_version_history(),
    )
    .await?;

    // 5. Render on blocking pool with hard 30s timeout
    let format = body.format;
    let scale = body.scale;
    let export_opts = ExportOptions {
        scope: body.scope,
        bounds: body.bounds,
        background: body.background,
        ..ExportOptions::default()
    };

    let started = Instant::now();
    let rendered = tokio::time::timeout(
        EXPORT_TIMEOUT,
        tokio::task::spawn_blocking(move || -> Result<Vec<u8>, AppError> {
            let scene = Scene::from_yrs_v2_snapshot(&snapshot_v2)
                .map_err(|err| AppError::Internal(anyhow::anyhow!("invalid snapshot: {err}")))?;
            match format {
                ExportFormat::Svg => write_svg(&scene, &export_opts)
                    .map(String::into_bytes)
                    .map_err(map_export_error),
                ExportFormat::Png => {
                    export_png(&scene, &export_opts, scale).map_err(map_export_error)
                }
                ExportFormat::Pdf => export_pdf(&scene, &export_opts).map_err(map_export_error),
            }
        }),
    )
    .await
    .map_err(|_| AppError::new(ErrorCode::RequestTimeout, "Export rendering timed out."))?
    .map_err(|join_err| {
        AppError::Internal(anyhow::anyhow!("export worker failed: {join_err}"))
    })??;

    let format_label = match format {
        ExportFormat::Svg => "svg",
        ExportFormat::Png => "png",
        ExportFormat::Pdf => "pdf",
    };
    metrics::histogram!("export_seconds", "format" => format_label)
        .record(started.elapsed().as_secs_f64());

    let (content_type, disposition) = match format {
        ExportFormat::Svg => (
            HeaderValue::from_static("image/svg+xml; charset=utf-8"),
            HeaderValue::from_static("attachment; filename=\"board.svg\""),
        ),
        ExportFormat::Png => (
            HeaderValue::from_static("image/png"),
            HeaderValue::from_static("attachment; filename=\"board.png\""),
        ),
        ExportFormat::Pdf => (
            HeaderValue::from_static("application/pdf"),
            HeaderValue::from_static("attachment; filename=\"board.pdf\""),
        ),
    };

    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, content_type),
            (header::CONTENT_DISPOSITION, disposition),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
        ],
        rendered,
    ))
}

async fn load_export_snapshot(
    state: &AppState,
    pool: &inkroom_store::PgPool,
    blob_store: &inkroom_store::BlobStore,
    board_id: BoardId,
    raw_version_id: Option<&str>,
    has_version_history: bool,
) -> Result<bytes::Bytes, AppError> {
    if let Some(raw_vid) = raw_version_id {
        if !has_version_history {
            return Err(AppError::new(
                ErrorCode::PlanLimitReached,
                "Version history is available on Pro and Team plans.",
            ));
        }
        let version_id: VersionId = parse_id(raw_vid, "versionId")?;
        let version = BoardVersionRepo::find_by_id(pool, board_id, version_id)
            .await
            .map_err(map_store_error)?
            .ok_or_else(|| AppError::not_found("Version not found."))?;
        return blob_store
            .get_snapshot(&version.blob_key)
            .await
            .map_err(map_store_error);
    }

    if let Some((live_v2, _)) = state.rooms().capture_snapshot(board_id).await {
        return Ok(live_v2);
    }

    Ok(load_and_encode_persisted_doc(pool, blob_store, board_id)
        .await?
        .0)
}

fn validate_export_request(body: &ExportRequest) -> Result<(), AppError> {
    if body.scope == ExportScope::Bounds && body.bounds.is_none_or(|b| !b.is_valid()) {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "Valid bounds (positive finite width and height) are required when scope is 'bounds'.",
        ));
    }
    if !body.scale.is_finite() || !(MIN_EXPORT_SCALE..=MAX_EXPORT_SCALE).contains(&body.scale) {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "Export scale must be between 0.25 and 8.0.",
        ));
    }
    if body.format == ExportFormat::Png
        && body.scope == ExportScope::Bounds
        && let Some(bounds) = body.bounds
    {
        validate_pixel_area(bounds, body.scale).map_err(map_export_error)?;
    }
    Ok(())
}

fn map_export_error(err: ExportError) -> AppError {
    match err {
        ExportError::InvalidBounds | ExportError::InvalidScale | ExportError::PixelAreaExceeded => {
            AppError::new(ErrorCode::ValidationFailed, err.to_string())
        }
        ExportError::RenderFailed(msg) => AppError::Internal(anyhow::anyhow!(msg)),
    }
}
