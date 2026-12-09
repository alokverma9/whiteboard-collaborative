//! Workspaces and audit log REST API handlers (`P17-01`, `P17-02`).

use axum::{
    Json,
    extract::{Path, RawQuery, State},
    http::StatusCode,
};
use inkroom_core::{
    ids::{UserId, WorkspaceId},
    plans::PlanTier,
    workspace::WorkspaceRole,
};
use inkroom_store::{
    AuditLogEntry, AuditLogRepo, RemoveWorkspaceMemberOutcome, UserRepo, WorkspaceMemberProfile,
    WorkspaceRepo, WorkspaceWithRole,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use time::OffsetDateTime;

use crate::{
    auth::AuthUser,
    error::{AppError, ErrorCode},
    http::AppState,
    validation::{ValidatedJson, map_store_error, parse_id},
};

const DEFAULT_AUDIT_LIMIT: i64 = 30;
const MAX_AUDIT_LIMIT: i64 = 100;

/// Workspace summary returned by workspace endpoints.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceResponse {
    /// Workspace `UUIDv7` identifier.
    pub id: WorkspaceId,
    /// Workspace display name.
    pub name: String,
    /// Unique workspace slug.
    pub slug: String,
    /// Owner user ID.
    pub owner_id: UserId,
    /// Effective workspace plan tier.
    pub plan: PlanTier,
    /// Caller's role in the workspace.
    pub my_role: WorkspaceRole,
    /// Total number of members in the workspace.
    pub member_count: i64,
    /// Creation timestamp (RFC 3339 UTC).
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// Last updated timestamp (RFC 3339 UTC).
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

impl From<WorkspaceWithRole> for WorkspaceResponse {
    fn from(value: WorkspaceWithRole) -> Self {
        Self {
            id: value.workspace.id,
            name: value.workspace.name,
            slug: value.workspace.slug,
            owner_id: value.workspace.owner_id,
            plan: value.workspace.plan,
            my_role: value.role,
            member_count: value.member_count,
            created_at: value.workspace.created_at,
            updated_at: value.workspace.updated_at,
        }
    }
}

/// Workspace member profile returned in `GET /api/v1/workspaces/{id}`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceMemberResponse {
    /// Member user ID.
    pub user_id: UserId,
    /// Member display name.
    pub display_name: String,
    /// Optional avatar URL.
    pub avatar_url: Option<String>,
    /// Assigned workspace role.
    pub role: WorkspaceRole,
    /// Membership creation timestamp (RFC 3339 UTC).
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

impl From<WorkspaceMemberProfile> for WorkspaceMemberResponse {
    fn from(value: WorkspaceMemberProfile) -> Self {
        Self {
            user_id: value.user_id,
            display_name: value.display_name,
            avatar_url: value.avatar_url,
            role: value.role,
            created_at: value.created_at,
        }
    }
}

/// Workspace detail response including member list.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDetailResponse {
    /// Workspace summary.
    #[serde(flatten)]
    pub workspace: WorkspaceResponse,
    /// Workspace members.
    pub members: Vec<WorkspaceMemberResponse>,
}

/// Audit log item returned by `GET /api/v1/workspaces/{id}/audit-log`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditLogEntryResponse {
    /// Monotonic audit log ID.
    pub id: i64,
    /// Acting user ID (if available).
    pub actor_id: Option<UserId>,
    /// Acting user display name (if available).
    pub actor_display_name: Option<String>,
    /// Workspace ID.
    pub workspace_id: Option<WorkspaceId>,
    /// Optional board ID.
    pub board_id: Option<inkroom_core::ids::BoardId>,
    /// Canonical action name.
    pub action: String,
    /// Structured non-PII metadata.
    pub metadata: serde_json::Value,
    /// Timestamp (RFC 3339 UTC).
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

impl From<AuditLogEntry> for AuditLogEntryResponse {
    fn from(value: AuditLogEntry) -> Self {
        Self {
            id: value.id,
            actor_id: value.actor_id,
            actor_display_name: value.actor_display_name,
            workspace_id: value.workspace_id,
            board_id: value.board_id,
            action: value.action,
            metadata: value.metadata,
            created_at: value.created_at,
        }
    }
}

/// Paginated audit log response.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditLogListResponse {
    /// Audit log entries ordered newest-first.
    pub items: Vec<AuditLogEntryResponse>,
    /// Next pagination cursor, or `null`.
    pub next_cursor: Option<String>,
}

/// Request payload for `POST /api/v1/workspaces`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateWorkspaceRequest {
    /// Workspace display name (1–120 chars).
    pub name: String,
    /// Unique workspace slug (1–64 lowercase `[a-z0-9-]`).
    pub slug: String,
}

/// Request payload for `PUT /api/v1/workspaces/{id}/members/{userId}`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PutWorkspaceMemberRequest {
    /// Role to assign (`admin` or `member`).
    pub role: WorkspaceRole,
}

/// `POST /api/v1/workspaces`
pub async fn create_workspace(
    State(state): State<AppState>,
    auth_user: AuthUser,
    ValidatedJson(body): ValidatedJson<CreateWorkspaceRequest>,
) -> Result<(StatusCode, Json<WorkspaceResponse>), AppError> {
    let pool = state.require_pool()?;
    let user = UserRepo::find_by_id(pool, auth_user.user.id)
        .await
        .map_err(|err| AppError::Internal(err.into()))?
        .ok_or_else(|| {
            AppError::new(ErrorCode::Unauthenticated, "Authenticated user not found.")
        })?;

    let initial_plan = if matches!(user.plan, PlanTier::Team | PlanTier::Enterprise) {
        user.plan
    } else {
        PlanTier::Free
    };

    let created = WorkspaceRepo::create(
        pool,
        auth_user.user.id,
        &body.name,
        &body.slug,
        initial_plan,
    )
    .await
    .map_err(map_store_error)?;

    if let Err(err) = AuditLogRepo::record(
        pool,
        Some(auth_user.user.id),
        Some(created.workspace.id),
        None,
        "workspace.created",
        json!({ "slug": created.workspace.slug }),
    )
    .await
    {
        tracing::warn!(error = %err, "failed to write workspace.created audit log");
    }

    Ok((StatusCode::CREATED, Json(WorkspaceResponse::from(created))))
}

/// `GET /api/v1/workspaces`
pub async fn list_workspaces(
    State(state): State<AppState>,
    auth_user: AuthUser,
) -> Result<Json<Vec<WorkspaceResponse>>, AppError> {
    let pool = state.require_pool()?;
    let items = WorkspaceRepo::list_for_user(pool, auth_user.user.id)
        .await
        .map_err(|err| AppError::Internal(err.into()))?;
    Ok(Json(
        items.into_iter().map(WorkspaceResponse::from).collect(),
    ))
}

/// `GET /api/v1/workspaces/{id}`
pub async fn get_workspace(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path(raw_id): Path<String>,
) -> Result<Json<WorkspaceDetailResponse>, AppError> {
    let pool = state.require_pool()?;
    let workspace_id: WorkspaceId = parse_id(&raw_id, "workspace")?;

    let ws = WorkspaceRepo::find_for_user(pool, workspace_id, auth_user.user.id)
        .await
        .map_err(|err| AppError::Internal(err.into()))?
        .ok_or_else(|| AppError::not_found("Workspace not found."))?;

    let members = WorkspaceRepo::list_members(pool, workspace_id)
        .await
        .map_err(|err| AppError::Internal(err.into()))?;

    Ok(Json(WorkspaceDetailResponse {
        workspace: WorkspaceResponse::from(ws),
        members: members
            .into_iter()
            .map(WorkspaceMemberResponse::from)
            .collect(),
    }))
}

/// `PUT /api/v1/workspaces/{id}/members/{userId}`
pub async fn put_workspace_member(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path((raw_ws_id, raw_user_id)): Path<(String, String)>,
    ValidatedJson(body): ValidatedJson<PutWorkspaceMemberRequest>,
) -> Result<StatusCode, AppError> {
    let pool = state.require_pool()?;
    let workspace_id: WorkspaceId = parse_id(&raw_ws_id, "workspace")?;
    let target_user_id: UserId = parse_id(&raw_user_id, "user")?;

    let ws = WorkspaceRepo::find_for_user(pool, workspace_id, auth_user.user.id)
        .await
        .map_err(|err| AppError::Internal(err.into()))?
        .ok_or_else(|| AppError::not_found("Workspace not found."))?;

    if !ws.role.is_admin() {
        return Err(AppError::new(
            ErrorCode::Forbidden,
            "Only workspace admins can manage workspace members.",
        ));
    }

    if target_user_id == ws.workspace.owner_id && body.role != WorkspaceRole::Admin {
        return Err(AppError::new(
            ErrorCode::Conflict,
            "The workspace owner must remain an admin.",
        ));
    }

    let target_exists = UserRepo::find_by_id(pool, target_user_id)
        .await
        .map_err(|err| AppError::Internal(err.into()))?
        .is_some();
    if !target_exists {
        return Err(AppError::not_found("User not found."));
    }

    WorkspaceRepo::upsert_member(pool, workspace_id, target_user_id, body.role)
        .await
        .map_err(map_store_error)?;

    if let Err(err) = AuditLogRepo::record(
        pool,
        Some(auth_user.user.id),
        Some(workspace_id),
        None,
        "member.updated",
        json!({ "targetUserId": target_user_id, "role": body.role }),
    )
    .await
    {
        tracing::warn!(error = %err, "failed to write member.updated audit log");
    }

    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/v1/workspaces/{id}/members/{userId}`
pub async fn delete_workspace_member(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path((raw_ws_id, raw_user_id)): Path<(String, String)>,
) -> Result<StatusCode, AppError> {
    let pool = state.require_pool()?;
    let workspace_id: WorkspaceId = parse_id(&raw_ws_id, "workspace")?;
    let target_user_id: UserId = parse_id(&raw_user_id, "user")?;

    let ws = WorkspaceRepo::find_for_user(pool, workspace_id, auth_user.user.id)
        .await
        .map_err(|err| AppError::Internal(err.into()))?
        .ok_or_else(|| AppError::not_found("Workspace not found."))?;

    if !ws.role.is_admin() && auth_user.user.id != target_user_id {
        return Err(AppError::new(
            ErrorCode::Forbidden,
            "Only workspace admins can remove other members.",
        ));
    }

    match WorkspaceRepo::remove_member(pool, workspace_id, target_user_id)
        .await
        .map_err(map_store_error)?
    {
        RemoveWorkspaceMemberOutcome::Removed => {
            if let Err(err) = AuditLogRepo::record(
                pool,
                Some(auth_user.user.id),
                Some(workspace_id),
                None,
                "member.removed",
                json!({ "targetUserId": target_user_id }),
            )
            .await
            {
                tracing::warn!(error = %err, "failed to write member.removed audit log");
            }
            Ok(StatusCode::NO_CONTENT)
        }
        RemoveWorkspaceMemberOutcome::NotFound => {
            Err(AppError::not_found("Workspace member not found."))
        }
        RemoveWorkspaceMemberOutcome::CannotRemoveOwner => Err(AppError::new(
            ErrorCode::Conflict,
            "The workspace owner cannot be removed.",
        )),
    }
}

/// `GET /api/v1/workspaces/{id}/audit-log?limit&cursor`
pub async fn list_audit_log(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path(raw_ws_id): Path<String>,
    RawQuery(raw_query): RawQuery,
) -> Result<Json<AuditLogListResponse>, AppError> {
    let pool = state.require_pool()?;
    let workspace_id: WorkspaceId = parse_id(&raw_ws_id, "workspace")?;

    let ws = WorkspaceRepo::find_for_user(pool, workspace_id, auth_user.user.id)
        .await
        .map_err(|err| AppError::Internal(err.into()))?
        .ok_or_else(|| AppError::not_found("Workspace not found."))?;

    if !ws.role.is_admin() {
        return Err(AppError::new(
            ErrorCode::Forbidden,
            "Only workspace admins can view the audit log.",
        ));
    }

    let (limit, cursor) = parse_audit_query(raw_query.as_deref())?;
    let page = AuditLogRepo::list_for_workspace(pool, workspace_id, limit, cursor)
        .await
        .map_err(map_store_error)?;

    Ok(Json(AuditLogListResponse {
        items: page
            .items
            .into_iter()
            .map(AuditLogEntryResponse::from)
            .collect(),
        next_cursor: page.next_cursor.map(|id| id.to_string()),
    }))
}

fn parse_audit_query(raw_query: Option<&str>) -> Result<(i64, Option<i64>), AppError> {
    let mut limit = DEFAULT_AUDIT_LIMIT;
    let mut cursor = None;
    let Some(query) = raw_query else {
        return Ok((limit, cursor));
    };

    for pair in query.split('&').filter(|s| !s.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        match key {
            "limit" => {
                let parsed: i64 = value.parse().map_err(|_| {
                    AppError::new(ErrorCode::ValidationFailed, "Invalid limit parameter.")
                })?;
                if !(1..=MAX_AUDIT_LIMIT).contains(&parsed) {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        "limit must be between 1 and 100.",
                    ));
                }
                limit = parsed;
            }
            "cursor" if !value.is_empty() => {
                let parsed: i64 = value.parse().map_err(|_| {
                    AppError::new(ErrorCode::ValidationFailed, "Invalid cursor parameter.")
                })?;
                cursor = Some(parsed);
            }
            _ => {}
        }
    }
    Ok((limit, cursor))
}
