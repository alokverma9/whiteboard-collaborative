//! Board members REST API handlers (`P04-04`, `P04-06`).

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use inkroom_core::{
    board::{Action, CollaboratorRole, Role, can, can_remove_member},
    ids::{BoardId, UserId},
};
use inkroom_store::{AuditLogRepo, BoardMemberProfile, MemberRepo, RemoveMemberOutcome, UserRepo};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    auth::AuthUser,
    authz::authorize,
    error::{AppError, ErrorCode},
    http::AppState,
    validation::{ValidatedJson, map_store_error, parse_id},
};

/// Member entry returned by `GET /api/v1/boards/{id}/members` and `PUT /api/v1/boards/{id}/members/{userId}`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardMemberResponse {
    /// Member user ID.
    pub user_id: UserId,
    /// Display name.
    pub display_name: String,
    /// Optional avatar URL.
    pub avatar_url: Option<String>,
    /// Assigned board role.
    pub role: Role,
}

impl From<BoardMemberProfile> for BoardMemberResponse {
    fn from(profile: BoardMemberProfile) -> Self {
        Self {
            user_id: profile.user_id,
            display_name: profile.display_name,
            avatar_url: profile.avatar_url,
            role: profile.role,
        }
    }
}

/// Request payload for `PUT /api/v1/boards/{id}/members/{userId}`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PutMemberRequest {
    /// Collaborator role (`editor` or `viewer`).
    pub role: CollaboratorRole,
}

/// `GET /api/v1/boards/{id}/members`
pub async fn list_members(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path(raw_board_id): Path<String>,
) -> Result<Json<Vec<BoardMemberResponse>>, AppError> {
    let pool = state.require_pool()?;
    let board_id: BoardId = parse_id(&raw_board_id, "board")?;

    authorize(pool, auth_user.user.id, board_id, Action::View).await?;

    let members = MemberRepo::list_for_board(pool, board_id)
        .await
        .map_err(map_store_error)?;

    Ok(Json(
        members.into_iter().map(BoardMemberResponse::from).collect(),
    ))
}

/// `PUT /api/v1/boards/{id}/members/{userId}`
pub async fn put_member(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path((raw_board_id, raw_target_user_id)): Path<(String, String)>,
    ValidatedJson(payload): ValidatedJson<PutMemberRequest>,
) -> Result<Json<BoardMemberResponse>, AppError> {
    let pool = state.require_pool()?;
    let board_id: BoardId = parse_id(&raw_board_id, "board")?;
    let target_user_id: UserId = parse_id(&raw_target_user_id, "user")?;

    let authz = authorize(pool, auth_user.user.id, board_id, Action::ManageMembers).await?;
    let limits = authz.effective_plan.limits();

    let member = MemberRepo::upsert_within_limit(
        pool,
        board_id,
        target_user_id,
        payload.role,
        Some(auth_user.user.id),
        &limits,
    )
    .await
    .map_err(map_store_error)?;

    state
        .rooms()
        .member_changed(board_id, target_user_id, Some(member.role))
        .await;

    if let Some(ws_id) = authz.board.workspace_id
        && let Err(err) = AuditLogRepo::record(
            pool,
            Some(auth_user.user.id),
            Some(ws_id),
            Some(board_id),
            "board.member_updated",
            json!({ "targetUserId": target_user_id, "role": member.role }),
        )
        .await
    {
        tracing::warn!(error = %err, "failed to write board.member_updated audit log");
    }

    let user = UserRepo::find_by_id(pool, member.user_id)
        .await
        .map_err(map_store_error)?
        .ok_or_else(|| AppError::not_found("User not found."))?;

    Ok(Json(BoardMemberResponse {
        user_id: user.id,
        display_name: user.display_name,
        avatar_url: user.avatar_url,
        role: member.role,
    }))
}

/// `DELETE /api/v1/boards/{id}/members/{userId}`
pub async fn delete_member(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path((raw_board_id, raw_target_user_id)): Path<(String, String)>,
) -> Result<StatusCode, AppError> {
    let pool = state.require_pool()?;
    let board_id: BoardId = parse_id(&raw_board_id, "board")?;
    let target_user_id: UserId = parse_id(&raw_target_user_id, "user")?;

    let authz = authorize(pool, auth_user.user.id, board_id, Action::View).await?;

    let is_self_leave = target_user_id == auth_user.user.id;
    if !is_self_leave && !can(authz.role, Action::ManageMembers) {
        return Err(AppError::new(
            ErrorCode::Forbidden,
            "You do not have permission to remove members from this board.",
        ));
    }

    if target_user_id == authz.board.owner_id {
        return Err(AppError::new(
            ErrorCode::Conflict,
            "The board owner cannot be removed or leave the board.",
        ));
    }

    // Double-check against pure core invariant before mutating storage.
    if !can_remove_member(authz.role, auth_user.user.id, Role::Viewer, target_user_id) {
        return Err(AppError::new(
            ErrorCode::Forbidden,
            "You do not have permission to remove this member.",
        ));
    }

    match MemberRepo::remove_checked(pool, board_id, target_user_id)
        .await
        .map_err(map_store_error)?
    {
        RemoveMemberOutcome::Removed => {
            state
                .rooms()
                .member_changed(board_id, target_user_id, None)
                .await;
            if let Some(ws_id) = authz.board.workspace_id
                && let Err(err) = AuditLogRepo::record(
                    pool,
                    Some(auth_user.user.id),
                    Some(ws_id),
                    Some(board_id),
                    "board.member_removed",
                    json!({ "targetUserId": target_user_id }),
                )
                .await
            {
                tracing::warn!(error = %err, "failed to write board.member_removed audit log");
            }
            Ok(StatusCode::NO_CONTENT)
        }
        RemoveMemberOutcome::NotFound => Err(AppError::not_found("Board member not found.")),
        RemoveMemberOutcome::CannotRemoveOwner => Err(AppError::new(
            ErrorCode::Conflict,
            "The board owner cannot be removed or leave the board.",
        )),
    }
}
