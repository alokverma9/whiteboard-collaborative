//! WebSocket upgrade gateway (`GET /ws/boards/{id}?ticket=...`), Origin allowlist,
//! ticket consumption, per-IP/room connection caps, and `axum` adapter (`P06-03`, `S-14`, `S-15`).

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use axum::{
    Extension, Router,
    extract::{
        ConnectInfo, Path, RawQuery, State,
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, header},
    response::Response,
    routing::get,
};
use futures_util::{SinkExt, StreamExt};
use inkroom_core::ids::BoardId;
use inkroom_realtime::{
    connection::{WsMessage, run_connection},
    metrics,
    queues::CloseReason,
    room::{JoinError, PeerIdentity},
};
use inkroom_store::MemberRepo;

use crate::{
    error::{AppError, ErrorCode},
    http::AppState,
    validation::parse_id,
    ws_tickets::TicketConsumeError,
};

const DEFAULT_MAX_TRACKED_IPS: usize = 100_000;

/// Bounded per-IP concurrent WebSocket connection tracker (`S-15`, `S-16`).
#[derive(Debug)]
pub struct IpConnectionTracker {
    max_per_ip: usize,
    max_tracked_ips: usize,
    counts: Mutex<HashMap<IpAddr, usize>>,
}

impl IpConnectionTracker {
    /// Create a new tracker allowing at most `max_per_ip` concurrent connections per IP.
    pub fn new(max_per_ip: usize) -> Arc<Self> {
        Arc::new(Self {
            max_per_ip: max_per_ip.max(1),
            max_tracked_ips: DEFAULT_MAX_TRACKED_IPS,
            counts: Mutex::new(HashMap::new()),
        })
    }

    /// Attempt to acquire a connection slot for `ip`, returning an RAII guard.
    pub fn try_acquire(self: &Arc<Self>, ip: IpAddr) -> Option<IpConnectionGuard> {
        let mut guard = self
            .counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let current = guard.get(&ip).copied().unwrap_or(0);
        if current >= self.max_per_ip {
            return None;
        }
        if current == 0 && guard.len() >= self.max_tracked_ips {
            return None;
        }
        guard.insert(ip, current + 1);
        Some(IpConnectionGuard {
            tracker: Arc::clone(self),
            ip,
        })
    }

    fn release(&self, ip: IpAddr) {
        let mut guard = self
            .counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(count) = guard.get_mut(&ip) {
            if *count <= 1 {
                let _ = guard.remove(&ip);
            } else {
                *count -= 1;
            }
        }
    }

    /// Return current tracked connections for `ip` (primarily for diagnostics/tests).
    pub fn count_for(&self, ip: IpAddr) -> usize {
        self.counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&ip)
            .copied()
            .unwrap_or(0)
    }
}

/// RAII guard decrementing an IP's active WebSocket connection count on drop.
#[derive(Debug)]
pub struct IpConnectionGuard {
    tracker: Arc<IpConnectionTracker>,
    ip: IpAddr,
}

impl Drop for IpConnectionGuard {
    fn drop(&mut self) {
        self.tracker.release(self.ip);
    }
}

/// Build the uncompressed WebSocket router (`GET /ws/boards/{id}`).
pub fn ws_router(state: AppState) -> Router {
    Router::new()
        .route("/ws/boards/{id}", get(ws_upgrade_handler))
        .with_state(state)
}

async fn ws_upgrade_handler(
    State(state): State<AppState>,
    Path(raw_board_id): Path<String>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    ws: WebSocketUpgrade,
) -> Result<Response, AppError> {
    // 1. Validate `Origin` against allowlist BEFORE WebSocket upgrade (`S-14`, `API_SPEC.md`).
    let origin = validate_required_origin(&headers, state.allowed_origins())?;

    // 2. Validate board UUID path parameter.
    let board_id: BoardId = parse_id(&raw_board_id, "board")?;

    // 3. Extract ticket parameter from query string (validated inside upgrade so errors return
    //    explicit 44xx WS close codes that browser clients can observe).
    let ticket_token = extract_query_param(raw_query.as_deref(), "ticket");
    let client_ip = connect_info.map_or(IpAddr::V4(Ipv4Addr::LOCALHOST), |Extension(ci)| ci.0.ip());

    // Set a hard tungstenite frame ceiling above `ws_max_message_bytes` so oversized frames up to
    // 4x the configured limit reach `run_reader` and receive our explicit `4413` close frame,
    // while pathological multi-megabyte frames are rejected before allocating.
    let max_frame_bytes = state.rooms().config().max_frame_bytes;
    let tungstenite_cap = max_frame_bytes.saturating_mul(4).max(2 * 1024 * 1024);

    let ws = ws
        .max_message_size(tungstenite_cap)
        .max_frame_size(tungstenite_cap);

    Ok(ws.on_upgrade(move |socket| {
        handle_ws_socket(socket, state, board_id, ticket_token, origin, client_ip)
    }))
}

async fn handle_ws_socket(
    mut socket: WebSocket,
    state: AppState,
    board_id: BoardId,
    ticket_token: Option<String>,
    origin: String,
    client_ip: IpAddr,
) {
    let Some(token) = ticket_token.filter(|t| !t.is_empty()) else {
        close_with_reason(&mut socket, CloseReason::Unauthorized).await;
        metrics::record_disconnect(CloseReason::Unauthorized.metric_label());
        return;
    };

    let ticket = match state.ws_tickets().consume(&token, board_id, &origin).await {
        Ok(ticket) => ticket,
        Err(TicketConsumeError::ExpiredOrUsed) => {
            close_with_reason(&mut socket, CloseReason::TicketExpiredOrUsed).await;
            metrics::record_disconnect(CloseReason::TicketExpiredOrUsed.metric_label());
            return;
        }
        Err(TicketConsumeError::BoardMismatch | TicketConsumeError::OriginMismatch) => {
            close_with_reason(&mut socket, CloseReason::ForbiddenOrRevoked).await;
            metrics::record_disconnect(CloseReason::ForbiddenOrRevoked.metric_label());
            return;
        }
    };

    let current_role = if let Some(pool) = state.db_pool() {
        match MemberRepo::find_role(pool, board_id, ticket.user_id).await {
            Ok(Some(role)) => role,
            Ok(None) => {
                close_with_reason(&mut socket, CloseReason::ForbiddenOrRevoked).await;
                metrics::record_disconnect(CloseReason::ForbiddenOrRevoked.metric_label());
                return;
            }
            Err(err) => {
                tracing::error!(board_id = %board_id, error = %err, "failed to re-verify role during ws upgrade");
                close_with_reason(&mut socket, CloseReason::Backpressure).await;
                metrics::record_disconnect(CloseReason::Backpressure.metric_label());
                return;
            }
        }
    } else {
        ticket.role
    };

    let Some(_ip_guard) = state.ip_tracker().try_acquire(client_ip) else {
        close_with_reason(&mut socket, CloseReason::RateLimitedOrTooManyConnections).await;
        metrics::record_disconnect(CloseReason::RateLimitedOrTooManyConnections.metric_label());
        return;
    };

    let sub = match state
        .rooms()
        .join(
            board_id,
            PeerIdentity {
                user_id: ticket.user_id,
                display_name: ticket.display_name,
                role: current_role,
            },
        )
        .await
    {
        Ok(sub) => sub,
        Err(JoinError::RoomFull) => {
            close_with_reason(&mut socket, CloseReason::RateLimitedOrTooManyConnections).await;
            metrics::record_disconnect(CloseReason::RateLimitedOrTooManyConnections.metric_label());
            return;
        }
        Err(JoinError::BoardNotFound) => {
            close_with_reason(&mut socket, CloseReason::BoardNotFoundOrDeleted).await;
            metrics::record_disconnect(CloseReason::BoardNotFoundOrDeleted.metric_label());
            return;
        }
        Err(JoinError::RegistryAtCapacity | JoinError::RoomClosed | JoinError::LoadFailed) => {
            close_with_reason(&mut socket, CloseReason::Backpressure).await;
            metrics::record_disconnect(CloseReason::Backpressure.metric_label());
            return;
        }
    };

    let (raw_sink, raw_stream) = socket.split();
    let sink = raw_sink.with(|msg: WsMessage| {
        futures_util::future::ready(Ok::<Message, axum::Error>(ws_to_axum_msg(msg)))
    });
    let stream = raw_stream.map(|res| res.map(axum_to_ws_msg));

    let config = state.rooms().config().clone();
    let _close_reason = run_connection(sink, stream, sub, config).await;
}

async fn close_with_reason(socket: &mut WebSocket, reason: CloseReason) {
    let close = Message::Close(Some(CloseFrame {
        code: reason.code(),
        reason: reason.reason_text().into(),
    }));
    let _ = socket.send(close).await;
    let _ = socket.close().await;
}

fn validate_required_origin(
    headers: &HeaderMap,
    allowed_origins: &[String],
) -> Result<String, AppError> {
    let raw = headers.get(header::ORIGIN).ok_or_else(|| {
        AppError::new(
            ErrorCode::Forbidden,
            "Origin header is required for WebSocket connections.",
        )
    })?;
    let origin = raw
        .to_str()
        .map_err(|_| AppError::new(ErrorCode::Forbidden, "Invalid Origin header."))?;
    if !allowed_origins.iter().any(|allowed| allowed == origin) {
        return Err(AppError::new(
            ErrorCode::Forbidden,
            "Origin is not in the allowlist.",
        ));
    }
    Ok(origin.to_owned())
}

fn extract_query_param(raw_query: Option<&str>, key: &str) -> Option<String> {
    let query = raw_query?;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == key
        {
            return Some(v.to_owned());
        }
    }
    None
}

fn axum_to_ws_msg(msg: Message) -> WsMessage {
    match msg {
        Message::Binary(bytes) => WsMessage::Binary(bytes),
        Message::Text(_) => WsMessage::Text,
        Message::Ping(bytes) => WsMessage::Ping(bytes),
        Message::Pong(bytes) => WsMessage::Pong(bytes),
        Message::Close(frame) => {
            WsMessage::Close(frame.map(|f| (f.code, f.reason.as_str().to_owned())))
        }
    }
}

fn ws_to_axum_msg(msg: WsMessage) -> Message {
    match msg {
        WsMessage::Binary(bytes) => Message::Binary(bytes),
        WsMessage::Text => Message::Text(String::new().into()),
        WsMessage::Ping(bytes) => Message::Ping(bytes),
        WsMessage::Pong(bytes) => Message::Pong(bytes),
        WsMessage::Close(frame) => Message::Close(frame.map(|(code, reason)| CloseFrame {
            code,
            reason: reason.into(),
        })),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn ip_connection_tracker_enforces_cap_and_releases_on_drop() {
        let tracker = IpConnectionTracker::new(2);
        let ip = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1));

        let g1 = tracker.try_acquire(ip).unwrap();
        let g2 = tracker.try_acquire(ip).unwrap();
        assert!(tracker.try_acquire(ip).is_none());
        assert_eq!(tracker.count_for(ip), 2);

        drop(g1);
        assert_eq!(tracker.count_for(ip), 1);
        let g3 = tracker.try_acquire(ip).unwrap();
        assert_eq!(tracker.count_for(ip), 2);
        drop(g2);
        drop(g3);
        assert_eq!(tracker.count_for(ip), 0);
    }

    #[test]
    fn validate_required_origin_rejects_missing_and_unlisted() {
        let allowed = vec!["http://localhost:5173".to_owned()];
        let empty = HeaderMap::new();
        assert!(validate_required_origin(&empty, &allowed).is_err());

        let mut bad = HeaderMap::new();
        bad.insert(header::ORIGIN, "https://evil.example".parse().unwrap());
        assert!(validate_required_origin(&bad, &allowed).is_err());

        let mut ok = HeaderMap::new();
        ok.insert(header::ORIGIN, "http://localhost:5173".parse().unwrap());
        assert_eq!(
            validate_required_origin(&ok, &allowed).unwrap(),
            "http://localhost:5173"
        );
    }
}
