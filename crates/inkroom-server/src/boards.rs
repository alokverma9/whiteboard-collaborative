//! Boards REST API handlers (`P04-03`, `P04-06`).

use axum::{
    Json,
    extract::{Path, RawQuery, State},
    http::StatusCode,
};
use inkroom_core::{
    board::{Action, BoardVisibility, Role},
    ids::{BoardId, UserId, WorkspaceId},
};
use inkroom_store::{
    AuditLogRepo, Board, BoardCursor, BoardRepo, BoardScope, BoardWithRole, CreateBoard,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use time::OffsetDateTime;

use crate::{
    auth::AuthUser,
    authz::authorize,
    error::{AppError, ErrorCode},
    http::AppState,
    validation::{ValidatedJson, map_store_error, parse_id},
};

const DEFAULT_LIST_LIMIT: i64 = 20;
const MAX_LIST_LIMIT: i64 = 100;

/// Canonical `Board` JSON response (`docs/API_SPEC.md`).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardResponse {
    /// Board `UUIDv7` identifier.
    pub id: BoardId,
    /// Normalized board title (1–120 chars).
    pub title: String,
    /// Board visibility mode.
    pub visibility: BoardVisibility,
    /// Owner user ID.
    pub owner_id: UserId,
    /// Optional workspace ID.
    pub workspace_id: Option<WorkspaceId>,
    /// Caller's role on this board.
    pub my_role: Role,
    /// Cached object count in the board document.
    pub object_count: i32,
    /// Last updated timestamp (RFC 3339 UTC).
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    /// Creation timestamp (RFC 3339 UTC).
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

impl BoardResponse {
    /// Construct a [`BoardResponse`] from a [`Board`] and caller's [`Role`].
    pub fn from_board(board: Board, my_role: Role) -> Self {
        Self {
            id: board.id,
            title: board.title,
            visibility: board.visibility,
            owner_id: board.owner_id,
            workspace_id: board.workspace_id,
            my_role,
            object_count: board.object_count,
            updated_at: board.updated_at,
            created_at: board.created_at,
        }
    }
}

impl From<BoardWithRole> for BoardResponse {
    fn from(value: BoardWithRole) -> Self {
        Self::from_board(value.board, value.role)
    }
}

/// Cursor-paginated response for `GET /api/v1/boards`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListBoardsResponse {
    /// Boards matching the requested scope and page.
    pub items: Vec<BoardResponse>,
    /// Opaque pagination cursor for the next page, or `null`.
    pub next_cursor: Option<String>,
}

/// Request payload for `POST /api/v1/boards`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateBoardRequest {
    /// Desired board title (Unicode NFC normalized, 1–120 chars).
    pub title: String,
    /// Optional team workspace ID to create the board in.
    #[serde(default)]
    pub workspace_id: Option<WorkspaceId>,
}

/// Request payload for `PATCH /api/v1/boards/{id}`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PatchBoardRequest {
    /// Optional updated title.
    pub title: Option<String>,
    /// Optional updated visibility mode.
    pub visibility: Option<BoardVisibility>,
}

struct ListBoardsParams {
    scope: BoardScope,
    limit: i64,
    cursor: Option<BoardCursor>,
}

fn parse_list_params(raw_query: Option<&str>) -> Result<ListBoardsParams, AppError> {
    let mut scope = BoardScope::All;
    let mut limit = DEFAULT_LIST_LIMIT;
    let mut cursor: Option<BoardCursor> = None;

    let Some(query) = raw_query else {
        return Ok(ListBoardsParams {
            scope,
            limit,
            cursor,
        });
    };

    for pair in query.split('&').filter(|s| !s.is_empty()) {
        let (key, raw_val) = pair.split_once('=').ok_or_else(|| {
            AppError::new(ErrorCode::ValidationFailed, "Malformed query parameter.")
        })?;
        match key {
            "scope" => {
                scope = match raw_val {
                    "owned" => BoardScope::Owned,
                    "shared" => BoardScope::Shared,
                    "all" => BoardScope::All,
                    _ => {
                        return Err(AppError::new(
                            ErrorCode::ValidationFailed,
                            "Invalid scope parameter; expected owned, shared, or all.",
                        ));
                    }
                };
            }
            "limit" => {
                let parsed: i64 = raw_val.parse().map_err(|_| {
                    AppError::new(
                        ErrorCode::ValidationFailed,
                        "Invalid limit parameter; expected integer between 1 and 100.",
                    )
                })?;
                if !(1..=MAX_LIST_LIMIT).contains(&parsed) {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        "Invalid limit parameter; must be between 1 and 100.",
                    ));
                }
                limit = parsed;
            }
            "cursor" => {
                cursor = Some(BoardCursor::decode(raw_val).map_err(map_store_error)?);
            }
            _ => {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    "Unknown query parameter.",
                ));
            }
        }
    }

    Ok(ListBoardsParams {
        scope,
        limit,
        cursor,
    })
}

/// `GET /api/v1/boards?scope=owned|shared|all&limit&cursor`
pub async fn list_boards(
    State(state): State<AppState>,
    auth_user: AuthUser,
    RawQuery(raw_query): RawQuery,
) -> Result<Json<ListBoardsResponse>, AppError> {
    let pool = state.require_pool()?;
    let params = parse_list_params(raw_query.as_deref())?;

    let page = BoardRepo::list_for_user_paginated(
        pool,
        auth_user.user.id,
        params.scope,
        params.limit,
        params.cursor,
    )
    .await
    .map_err(map_store_error)?;

    Ok(Json(ListBoardsResponse {
        items: page.items.into_iter().map(BoardResponse::from).collect(),
        next_cursor: page.next_cursor,
    }))
}

/// `POST /api/v1/boards`
pub async fn create_board(
    State(state): State<AppState>,
    auth_user: AuthUser,
    ValidatedJson(payload): ValidatedJson<CreateBoardRequest>,
) -> Result<(StatusCode, Json<BoardResponse>), AppError> {
    let pool = state.require_pool()?;

    let board = BoardRepo::create_enforcing_limit(
        pool,
        CreateBoard {
            owner_id: auth_user.user.id,
            workspace_id: payload.workspace_id,
            title: payload.title,
            visibility: BoardVisibility::Private,
        },
    )
    .await
    .map_err(map_store_error)?;

    if let Some(ws_id) = board.workspace_id
        && let Err(err) = AuditLogRepo::record(
            pool,
            Some(auth_user.user.id),
            Some(ws_id),
            Some(board.id),
            "board.created",
            json!({ "title": board.title }),
        )
        .await
    {
        tracing::warn!(error = %err, "failed to write board.created audit log");
    }

    Ok((
        StatusCode::CREATED,
        Json(BoardResponse::from_board(board, Role::Owner)),
    ))
}

/// `GET /api/v1/boards/{id}`
pub async fn get_board(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path(raw_board_id): Path<String>,
) -> Result<Json<BoardResponse>, AppError> {
    let pool = state.require_pool()?;
    let board_id: BoardId = parse_id(&raw_board_id, "board")?;

    let authz = authorize(pool, auth_user.user.id, board_id, Action::View).await?;
    Ok(Json(BoardResponse::from_board(authz.board, authz.role)))
}

/// `PATCH /api/v1/boards/{id}`
pub async fn patch_board(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path(raw_board_id): Path<String>,
    ValidatedJson(payload): ValidatedJson<PatchBoardRequest>,
) -> Result<Json<BoardResponse>, AppError> {
    let pool = state.require_pool()?;
    let board_id: BoardId = parse_id(&raw_board_id, "board")?;

    if payload.title.is_none() && payload.visibility.is_none() {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "At least one of title or visibility must be provided.",
        ));
    }

    let authz = authorize(pool, auth_user.user.id, board_id, Action::UpdateMetadata).await?;
    if BoardRepo::is_board_over_plan_limit(pool, &authz.board, authz.effective_plan)
        .await
        .map_err(map_store_error)?
    {
        return Err(AppError::new(
            ErrorCode::PlanLimitReached,
            "This board is read-only because it exceeds your current plan's board limit.",
        ));
    }

    let updated =
        BoardRepo::update_metadata(pool, board_id, payload.title.as_deref(), payload.visibility)
            .await
            .map_err(map_store_error)?
            .ok_or_else(|| AppError::not_found("Board not found."))?;

    if let Some(ws_id) = updated.workspace_id
        && let Err(err) = AuditLogRepo::record(
            pool,
            Some(auth_user.user.id),
            Some(ws_id),
            Some(updated.id),
            "board.updated",
            json!({
                "titleChanged": payload.title.is_some(),
                "visibility": payload.visibility,
            }),
        )
        .await
    {
        tracing::warn!(error = %err, "failed to write board.updated audit log");
    }

    Ok(Json(BoardResponse::from_board(updated, authz.role)))
}

/// `DELETE /api/v1/boards/{id}`
pub async fn delete_board(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path(raw_board_id): Path<String>,
) -> Result<StatusCode, AppError> {
    let pool = state.require_pool()?;
    let board_id: BoardId = parse_id(&raw_board_id, "board")?;

    let authz = authorize(pool, auth_user.user.id, board_id, Action::DeleteBoard).await?;
    let deleted = BoardRepo::soft_delete(pool, board_id)
        .await
        .map_err(map_store_error)?;
    if !deleted {
        return Err(AppError::not_found("Board not found."));
    }

    if let Some(ws_id) = authz.board.workspace_id
        && let Err(err) = AuditLogRepo::record(
            pool,
            Some(auth_user.user.id),
            Some(ws_id),
            Some(board_id),
            "board.deleted",
            json!({}),
        )
        .await
    {
        tracing::warn!(error = %err, "failed to write board.deleted audit log");
    }

    Ok(StatusCode::NO_CONTENT)
}
