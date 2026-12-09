//! Single-use, short-lived WebSocket authentication ticket service (`P06-02`, `D-009`, `S-14`).

use std::time::{Duration, Instant};

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
};
use inkroom_core::{
    base64url,
    board::{Action, Role},
    ids::{BoardId, UserId},
};
use inkroom_store::BoardRepo;
use moka::future::Cache;
use rand::RngExt;
use serde::Serialize;
use thiserror::Error;
use time::{Duration as TimeDuration, OffsetDateTime};

use crate::{
    auth::AuthUser,
    authz::authorize,
    error::{AppError, ErrorCode},
    http::AppState,
    validation::parse_id,
};

/// Default ticket TTL (30 seconds per `docs/API_SPEC.md`).
pub const DEFAULT_WS_TICKET_TTL: Duration = Duration::from_secs(30);
/// Maximum concurrent unconsumed tickets cached in memory (`S-16`).
pub const DEFAULT_MAX_WS_TICKETS: u64 = 100_000;
const MAX_TICKET_TOKEN_LEN: usize = 128;

/// Ticket metadata bound at issuance time.
#[derive(Debug, Clone)]
pub struct WsTicket {
    /// Authenticated user ID.
    pub user_id: UserId,
    /// User display name for presence join announcements.
    pub display_name: String,
    /// Target board ID.
    pub board_id: BoardId,
    /// User's authorized role on the board at ticket issuance.
    pub role: Role,
    /// Bound `Origin` header from the ticket request, if present.
    pub origin: Option<String>,
    expires_at: Instant,
}

/// Errors returned when consuming a WebSocket ticket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum TicketConsumeError {
    /// Ticket was missing, malformed, expired, or already consumed (`4408`).
    #[error("ticket is invalid, expired, or already used")]
    ExpiredOrUsed,
    /// Ticket was issued for a different board (`4403`).
    #[error("ticket does not match requested board")]
    BoardMismatch,
    /// Ticket was issued for a different browser Origin (`4403`).
    #[error("ticket origin mismatch")]
    OriginMismatch,
}

/// In-memory `moka`-backed single-use WebSocket ticket store (`D-009`).
#[derive(Clone)]
pub struct WsTicketService {
    cache: Cache<String, WsTicket>,
    ttl: Duration,
}

impl WsTicketService {
    /// Create a ticket service with `ttl` and bounded cache `max_capacity`.
    pub fn new(ttl: Duration, max_capacity: u64) -> Self {
        let cache = Cache::builder()
            .max_capacity(max_capacity.max(1))
            .time_to_live(ttl)
            .build();
        Self { cache, ttl }
    }

    /// Create a ticket service with the default 30 s TTL and 100k entry cap.
    pub fn with_defaults() -> Self {
        Self::new(DEFAULT_WS_TICKET_TTL, DEFAULT_MAX_WS_TICKETS)
    }

    /// Issue a single-use 256-bit random ticket bound to user, board, role, and optional Origin.
    pub async fn issue(
        &self,
        user_id: UserId,
        display_name: String,
        board_id: BoardId,
        role: Role,
        origin: Option<String>,
    ) -> (String, OffsetDateTime) {
        let mut random_bytes = [0_u8; 32];
        rand::rng().fill(&mut random_bytes);
        let token = base64url::encode(&random_bytes);
        let expires_at = Instant::now() + self.ttl;
        let expires_at_utc = OffsetDateTime::now_utc()
            + TimeDuration::try_from(self.ttl).unwrap_or_else(|_| TimeDuration::seconds(30));

        let ticket = WsTicket {
            user_id,
            display_name,
            board_id,
            role,
            origin,
            expires_at,
        };
        self.cache.insert(token.clone(), ticket).await;
        (token, expires_at_utc)
    }

    /// Atomically consume a ticket, enforcing single-use, TTL, board binding, and Origin binding.
    pub async fn consume(
        &self,
        token: &str,
        expected_board_id: BoardId,
        request_origin: &str,
    ) -> Result<WsTicket, TicketConsumeError> {
        if token.is_empty()
            || token.len() > MAX_TICKET_TOKEN_LEN
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(TicketConsumeError::ExpiredOrUsed);
        }

        let ticket = self
            .cache
            .remove(token)
            .await
            .ok_or(TicketConsumeError::ExpiredOrUsed)?;

        if Instant::now() > ticket.expires_at {
            return Err(TicketConsumeError::ExpiredOrUsed);
        }
        if ticket.board_id != expected_board_id {
            return Err(TicketConsumeError::BoardMismatch);
        }
        if let Some(bound_origin) = &ticket.origin
            && bound_origin != request_origin
        {
            return Err(TicketConsumeError::OriginMismatch);
        }
        Ok(ticket)
    }
}

/// Response payload for `POST /api/v1/boards/{id}/ws-ticket`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WsTicketResponse {
    /// Single-use 256-bit base64url ticket.
    pub ticket: String,
    /// Ticket expiration timestamp (RFC 3339 UTC).
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    /// Ready-to-connect WebSocket URL carrying `?ticket=...`.
    pub ws_url: String,
}

/// `POST /api/v1/boards/{id}/ws-ticket`
///
/// Requires `Action::View` (`>= viewer`). Issues a 30 s single-use ticket bound to
/// caller user ID, board ID, role, and allowed `Origin` (`S-14`).
pub async fn issue_ws_ticket(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path(raw_board_id): Path<String>,
    headers: HeaderMap,
) -> Result<(StatusCode, Json<WsTicketResponse>), AppError> {
    let pool = state.require_pool()?;
    let board_id: BoardId = parse_id(&raw_board_id, "board")?;

    let bound_origin = extract_and_validate_optional_origin(&headers, state.allowed_origins())?;
    let authz = authorize(pool, auth_user.user.id, board_id, Action::View).await?;
    let over_limit = BoardRepo::is_board_over_plan_limit(pool, &authz.board, authz.effective_plan)
        .await
        .map_err(crate::validation::map_store_error)?;
    let ws_role = if over_limit { Role::Viewer } else { authz.role };

    let (ticket, expires_at) = state
        .ws_tickets()
        .issue(
            auth_user.user.id,
            auth_user.user.display_name,
            board_id,
            ws_role,
            bound_origin.clone(),
        )
        .await;

    let ws_url = build_ws_url(&headers, board_id, &ticket, bound_origin.as_deref());

    Ok((
        StatusCode::OK,
        Json(WsTicketResponse {
            ticket,
            expires_at,
            ws_url,
        }),
    ))
}

fn extract_and_validate_optional_origin(
    headers: &HeaderMap,
    allowed_origins: &[String],
) -> Result<Option<String>, AppError> {
    let Some(raw) = headers.get(header::ORIGIN) else {
        return Ok(None);
    };
    let origin = raw
        .to_str()
        .map_err(|_| AppError::new(ErrorCode::Forbidden, "Invalid Origin header."))?;
    if !allowed_origins.iter().any(|allowed| allowed == origin) {
        return Err(AppError::new(
            ErrorCode::Forbidden,
            "Origin is not in the allowlist.",
        ));
    }
    Ok(Some(origin.to_owned()))
}

fn build_ws_url(
    headers: &HeaderMap,
    board_id: BoardId,
    ticket: &str,
    origin: Option<&str>,
) -> String {
    let path = format!("/ws/boards/{board_id}?ticket={ticket}");
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|h| !h.is_empty() && !h.contains('/') && !h.contains(' '));

    let Some(host) = host else {
        return path;
    };

    let forwarded_https = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|p| p.eq_ignore_ascii_case("https"));
    let origin_https = origin.is_some_and(|o| o.starts_with("https://"));
    let scheme = if forwarded_https || origin_https {
        "wss"
    } else {
        "ws"
    };
    format!("{scheme}://{host}{path}")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[tokio::test]
    async fn ticket_is_single_use_and_bound_to_board_and_origin() {
        let svc = WsTicketService::new(Duration::from_secs(30), 100);
        let user_id = UserId::new_v7();
        let board_id = BoardId::new_v7();
        let other_board = BoardId::new_v7();

        let (t1, _) = svc
            .issue(
                user_id,
                "Ada".to_owned(),
                board_id,
                Role::Editor,
                Some("http://localhost:5173".to_owned()),
            )
            .await;
        assert_eq!(t1.len(), 43);

        // Wrong origin consumes and rejects.
        assert_eq!(
            svc.consume(&t1, board_id, "https://evil.example")
                .await
                .unwrap_err(),
            TicketConsumeError::OriginMismatch
        );
        // Replay after failed attempt is also rejected (single-use!).
        assert_eq!(
            svc.consume(&t1, board_id, "http://localhost:5173")
                .await
                .unwrap_err(),
            TicketConsumeError::ExpiredOrUsed
        );

        let (t2, _) = svc
            .issue(
                user_id,
                "Ada".to_owned(),
                board_id,
                Role::Viewer,
                Some("http://localhost:5173".to_owned()),
            )
            .await;
        // Wrong board rejects.
        assert_eq!(
            svc.consume(&t2, other_board, "http://localhost:5173")
                .await
                .unwrap_err(),
            TicketConsumeError::BoardMismatch
        );

        let (t3, _) = svc
            .issue(
                user_id,
                "Ada".to_owned(),
                board_id,
                Role::Owner,
                Some("http://localhost:5173".to_owned()),
            )
            .await;
        let consumed = svc
            .consume(&t3, board_id, "http://localhost:5173")
            .await
            .unwrap();
        assert_eq!(consumed.user_id, user_id);
        assert_eq!(consumed.role, Role::Owner);
        // Second use rejected.
        assert_eq!(
            svc.consume(&t3, board_id, "http://localhost:5173")
                .await
                .unwrap_err(),
            TicketConsumeError::ExpiredOrUsed
        );
    }

    #[tokio::test]
    async fn expired_ticket_is_rejected() {
        let svc = WsTicketService::new(Duration::from_millis(20), 100);
        let board_id = BoardId::new_v7();
        let (token, _) = svc
            .issue(
                UserId::new_v7(),
                "Ada".to_owned(),
                board_id,
                Role::Editor,
                None,
            )
            .await;
        tokio::time::sleep(Duration::from_millis(35)).await;
        assert_eq!(
            svc.consume(&token, board_id, "http://localhost:5173")
                .await
                .unwrap_err(),
            TicketConsumeError::ExpiredOrUsed
        );
    }
}
