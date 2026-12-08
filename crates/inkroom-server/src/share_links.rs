//! Share links REST API handlers and per-user redeem rate limiter (`P04-05`, `P04-07`, `S-12`).

use std::num::NonZeroU32;
use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use governor::{
    Quota, RateLimiter,
    clock::{Clock, DefaultClock},
    state::keyed::DashMapStateStore,
};
use inkroom_core::{
    base64url,
    board::{Action, CollaboratorRole},
    ids::{BoardId, ShareLinkId, UserId},
};
use inkroom_store::{CreateShareLink, RedeemShareLinkOutcome, ShareLink, ShareLinkRepo};
use rand::RngExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::{Duration as TimeDuration, OffsetDateTime};

use crate::{
    auth::AuthUser,
    authz::authorize,
    boards::BoardResponse,
    error::{AppError, ErrorCode},
    http::AppState,
    validation::{ValidatedJson, map_store_error, parse_id},
};

const MAX_EXPIRES_IN_SECONDS: i64 = 365 * 24 * 3600;
const MAX_LINK_MAX_USES: i32 = 10_000;
const MAX_REDEEM_TOKEN_LEN: usize = 256;
const MAX_RATE_LIMITER_ENTRIES: usize = 10_000;
const DEFAULT_REDEEM_PER_MINUTE: u32 = 10;

/// Keyed per-user rate limiter for `POST /api/v1/share-links/redeem`.
pub type RedeemRateLimiter = RateLimiter<UserId, DashMapStateStore<UserId>, DefaultClock>;

/// Build the default per-user rate limiter for share-link redemptions (10 requests/minute).
pub fn default_redeem_limiter() -> Arc<RedeemRateLimiter> {
    let quota =
        Quota::per_minute(NonZeroU32::new(DEFAULT_REDEEM_PER_MINUTE).unwrap_or(NonZeroU32::MIN));
    Arc::new(RateLimiter::keyed(quota))
}

/// Request payload for `POST /api/v1/boards/{id}/share-links`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateShareLinkRequest {
    /// Collaborator role granted on redemption (`editor` or `viewer`).
    pub role: CollaboratorRole,
    /// Optional lifetime in seconds (`1..=31_536_000`).
    pub expires_in_seconds: Option<i64>,
    /// Optional maximum redemption count (`1..=10_000`).
    pub max_uses: Option<i32>,
}

/// Response payload for `POST /api/v1/boards/{id}/share-links` (token shown once).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateShareLinkResponse {
    /// Share link ID.
    pub id: ShareLinkId,
    /// Plaintext 256-bit base64url token (returned once at creation, never persisted).
    pub token: String,
    /// Complete shareable frontend URL (`/s/{token}`).
    pub url: String,
}

/// Metadata-only response item for `GET /api/v1/boards/{id}/share-links`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareLinkMetadataResponse {
    /// Share link ID.
    pub id: ShareLinkId,
    /// Board ID.
    pub board_id: BoardId,
    /// Role granted by this link.
    pub role: CollaboratorRole,
    /// Optional expiry timestamp (RFC 3339 UTC).
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    /// Optional maximum redemption count.
    pub max_uses: Option<i32>,
    /// Current redemption count.
    pub uses: i32,
    /// Creator user ID.
    pub created_by: UserId,
    /// Creation timestamp (RFC 3339 UTC).
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// Optional revocation timestamp (RFC 3339 UTC).
    #[serde(with = "time::serde::rfc3339::option")]
    pub revoked_at: Option<OffsetDateTime>,
}

impl From<ShareLink> for ShareLinkMetadataResponse {
    fn from(link: ShareLink) -> Self {
        Self {
            id: link.id,
            board_id: link.board_id,
            role: link.role,
            expires_at: link.expires_at,
            max_uses: link.max_uses,
            uses: link.uses,
            created_by: link.created_by,
            created_at: link.created_at,
            revoked_at: link.revoked_at,
        }
    }
}

/// Request payload for `POST /api/v1/share-links/redeem`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RedeemShareLinkRequest {
    /// Plaintext share-link token.
    pub token: String,
}

fn sha256_token(token: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(token.as_bytes());
    hasher.finalize().into()
}

fn check_redeem_rate_limit(limiter: &RedeemRateLimiter, user_id: UserId) -> Result<(), AppError> {
    if limiter.len() >= MAX_RATE_LIMITER_ENTRIES {
        limiter.retain_recent();
    }

    if let Err(not_until) = limiter.check_key(&user_id) {
        let wait = not_until.wait_time_from(limiter.clock().now());
        let retry_after_secs = wait
            .as_secs()
            .saturating_add(u64::from(wait.subsec_nanos() > 0))
            .max(1);
        return Err(AppError::rate_limited(
            retry_after_secs,
            "Too many share-link redemption attempts. Please retry shortly.",
        ));
    }

    Ok(())
}

/// `POST /api/v1/boards/{id}/share-links`
pub async fn create_share_link(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path(raw_board_id): Path<String>,
    ValidatedJson(payload): ValidatedJson<CreateShareLinkRequest>,
) -> Result<(StatusCode, Json<CreateShareLinkResponse>), AppError> {
    let pool = state.require_pool()?;
    let board_id: BoardId = parse_id(&raw_board_id, "board")?;

    let expires_at = match payload.expires_in_seconds {
        Some(secs) if !(1..=MAX_EXPIRES_IN_SECONDS).contains(&secs) => {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("expiresInSeconds must be between 1 and {MAX_EXPIRES_IN_SECONDS}."),
            ));
        }
        Some(secs) => Some(OffsetDateTime::now_utc() + TimeDuration::seconds(secs)),
        None => None,
    };

    if let Some(max_uses) = payload.max_uses
        && !(1..=MAX_LINK_MAX_USES).contains(&max_uses)
    {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("maxUses must be between 1 and {MAX_LINK_MAX_USES}."),
        ));
    }

    authorize(pool, auth_user.user.id, board_id, Action::ManageMembers).await?;

    let mut random_bytes = [0_u8; 32];
    rand::rng().fill(&mut random_bytes);
    let token = base64url::encode(&random_bytes);
    let token_hash = sha256_token(&token);

    let created = ShareLinkRepo::create(
        pool,
        CreateShareLink {
            board_id,
            token_hash,
            role: payload.role,
            expires_at,
            max_uses: payload.max_uses,
            created_by: auth_user.user.id,
        },
    )
    .await
    .map_err(map_store_error)?;

    let url = format!("{}/s/{token}", state.public_app_origin());
    Ok((
        StatusCode::CREATED,
        Json(CreateShareLinkResponse {
            id: created.id,
            token,
            url,
        }),
    ))
}

/// `GET /api/v1/boards/{id}/share-links`
pub async fn list_share_links(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path(raw_board_id): Path<String>,
) -> Result<Json<Vec<ShareLinkMetadataResponse>>, AppError> {
    let pool = state.require_pool()?;
    let board_id: BoardId = parse_id(&raw_board_id, "board")?;

    authorize(pool, auth_user.user.id, board_id, Action::ManageMembers).await?;

    let links = ShareLinkRepo::list_for_board(pool, board_id)
        .await
        .map_err(map_store_error)?;

    Ok(Json(
        links
            .into_iter()
            .map(ShareLinkMetadataResponse::from)
            .collect(),
    ))
}

/// `DELETE /api/v1/boards/{id}/share-links/{linkId}`
pub async fn revoke_share_link(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path((raw_board_id, raw_link_id)): Path<(String, String)>,
) -> Result<StatusCode, AppError> {
    let pool = state.require_pool()?;
    let board_id: BoardId = parse_id(&raw_board_id, "board")?;
    let link_id: ShareLinkId = parse_id(&raw_link_id, "shareLink")?;

    authorize(pool, auth_user.user.id, board_id, Action::ManageMembers).await?;

    let revoked = ShareLinkRepo::revoke(pool, board_id, link_id)
        .await
        .map_err(map_store_error)?;
    if !revoked {
        return Err(AppError::not_found("Share link not found."));
    }

    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/v1/share-links/redeem`
pub async fn redeem_share_link(
    State(state): State<AppState>,
    auth_user: AuthUser,
    ValidatedJson(payload): ValidatedJson<RedeemShareLinkRequest>,
) -> Result<Json<BoardResponse>, AppError> {
    check_redeem_rate_limit(state.redeem_limiter(), auth_user.user.id)?;

    let pool = state.require_pool()?;
    let trimmed = payload.token.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_REDEEM_TOKEN_LEN {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "Share link token must be between 1 and 256 characters.",
        ));
    }

    let token_hash = sha256_token(trimmed);
    match ShareLinkRepo::redeem(pool, token_hash, auth_user.user.id)
        .await
        .map_err(map_store_error)?
    {
        RedeemShareLinkOutcome::Joined(board_with_role) => {
            state
                .rooms()
                .member_changed(
                    board_with_role.board.id,
                    auth_user.user.id,
                    Some(board_with_role.role),
                )
                .await;
            Ok(Json(BoardResponse::from(board_with_role)))
        }
        RedeemShareLinkOutcome::InvalidOrUnavailable => {
            // Identical error for nonexistent, expired, revoked, exhausted, or deleted-board links (S-12).
            Err(AppError::not_found("Share link is invalid or unavailable."))
        }
        RedeemShareLinkOutcome::CollaboratorLimitReached => Err(AppError::new(
            ErrorCode::PlanLimitReached,
            "Collaborator limit reached for this board.",
        )),
    }
}
