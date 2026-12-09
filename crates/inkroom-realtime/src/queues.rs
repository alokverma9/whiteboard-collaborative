//! Bounded outbound queues and connection disconnect signaling (`ARCHITECTURE.md` §3).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};

use bytes::Bytes;
use tokio::sync::Notify;

/// WebSocket close reason mapped to canonical `API_SPEC.md` close codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseReason {
    /// `1000` — Normal closure.
    Normal,
    /// `1001` — Client or peer going away.
    GoingAway,
    /// `1002` — Protocol error (repeated malformed frames / strike limit).
    ProtocolError,
    /// `1003` — Unsupported data (text WebSocket frame rejected, `S-14`).
    UnsupportedData,
    /// `1012` — Service restart.
    ServiceRestart,
    /// `1013` — Try again later (reliable outbound queue overflow / backpressure).
    Backpressure,
    /// `4401` — Unauthorized.
    Unauthorized,
    /// `4403` — Forbidden or board role revoked.
    ForbiddenOrRevoked,
    /// `4404` — Board not found or deleted.
    BoardNotFoundOrDeleted,
    /// `4408` — Ticket expired or already used.
    TicketExpiredOrUsed,
    /// `4413` — Frame or document too large.
    TooLarge,
    /// `4429` — Rate limited or too many connections.
    RateLimitedOrTooManyConnections,
}

impl CloseReason {
    /// Numeric WebSocket close code (`RFC 6455` + `API_SPEC.md` `44xx`).
    pub const fn code(self) -> u16 {
        match self {
            Self::Normal => 1000,
            Self::GoingAway => 1001,
            Self::ProtocolError => 1002,
            Self::UnsupportedData => 1003,
            Self::ServiceRestart => 1012,
            Self::Backpressure => 1013,
            Self::Unauthorized => 4401,
            Self::ForbiddenOrRevoked => 4403,
            Self::BoardNotFoundOrDeleted => 4404,
            Self::TicketExpiredOrUsed => 4408,
            Self::TooLarge => 4413,
            Self::RateLimitedOrTooManyConnections => 4429,
        }
    }

    /// Short human-readable close reason string (<= 123 UTF-8 bytes per RFC 6455).
    pub const fn reason_text(self) -> &'static str {
        match self {
            Self::Normal => "normal closure",
            Self::GoingAway => "going away",
            Self::ProtocolError => "malformed protocol frames",
            Self::UnsupportedData => "binary frames only",
            Self::ServiceRestart => "server restarting",
            Self::Backpressure => "slow consumer; reconnect to resync",
            Self::Unauthorized => "unauthorized",
            Self::ForbiddenOrRevoked => "forbidden or role revoked",
            Self::BoardNotFoundOrDeleted => "board not found or deleted",
            Self::TicketExpiredOrUsed => "ticket expired or already used",
            Self::TooLarge => "frame or document too large",
            Self::RateLimitedOrTooManyConnections => "rate limited or too many connections",
        }
    }

    /// Low-cardinality Prometheus disconnect label.
    pub const fn metric_label(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::GoingAway => "going_away",
            Self::ProtocolError => "strike_limit",
            Self::UnsupportedData => "text_frame",
            Self::ServiceRestart => "server_restarting",
            Self::Backpressure => "backpressure",
            Self::Unauthorized => "unauthorized",
            Self::ForbiddenOrRevoked => "role_revoked",
            Self::BoardNotFoundOrDeleted => "board_deleted",
            Self::TicketExpiredOrUsed => "ticket_invalid",
            Self::TooLarge => "oversized",
            Self::RateLimitedOrTooManyConnections => "rate_limited",
        }
    }
}

/// Shared signal allowing the room actor or gateway to instruct a connection's
/// writer/reader tasks to close with a specific [`CloseReason`].
#[derive(Debug, Default)]
pub struct DisconnectSignal {
    reason: OnceLock<CloseReason>,
    notify: Notify,
}

impl DisconnectSignal {
    /// Create a new unset [`DisconnectSignal`].
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Trigger connection closure with `reason` (first caller wins).
    pub fn trigger(&self, reason: CloseReason) {
        let _ = self.reason.set(reason);
        self.notify.notify_waiters();
    }

    /// Return the recorded close reason, if triggered.
    pub fn reason(&self) -> Option<CloseReason> {
        self.reason.get().copied()
    }

    /// Wait until a close reason is triggered.
    pub async fn wait(&self) -> CloseReason {
        loop {
            let notified = self.notify.notified();
            if let Some(reason) = self.reason() {
                return reason;
            }
            notified.await;
        }
    }
}

#[derive(Debug)]
struct LossyInner {
    queue: VecDeque<Bytes>,
    closed: bool,
}

/// Bounded drop-oldest outbound ring queue for ephemeral presence and live-stroke frames.
///
/// Never blocks the room actor and never holds a `std::sync::Mutex` across `.await`.
#[derive(Debug)]
pub struct LossyQueue {
    cap: usize,
    inner: Mutex<LossyInner>,
    notify: Notify,
}

impl LossyQueue {
    /// Create a new [`LossyQueue`] with capacity `cap` (clamped to at least 1).
    pub fn new(cap: usize) -> Arc<Self> {
        let cap = cap.max(1);
        Arc::new(Self {
            cap,
            inner: Mutex::new(LossyInner {
                queue: VecDeque::with_capacity(cap),
                closed: false,
            }),
            notify: Notify::new(),
        })
    }

    /// Enqueue a frame, dropping the oldest queued frame if full.
    ///
    /// Returns `true` if an older frame had to be dropped.
    pub fn push_drop_oldest(&self, frame: Bytes) -> bool {
        let dropped = {
            let mut inner = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if inner.closed {
                return false;
            }
            let mut dropped = false;
            if inner.queue.len() >= self.cap {
                let _ = inner.queue.pop_front();
                dropped = true;
            }
            inner.queue.push_back(frame);
            dropped
        };
        self.notify.notify_one();
        dropped
    }

    /// Non-blocking pop of the next queued frame, if any.
    pub fn try_pop(&self) -> Option<Bytes> {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.queue.pop_front()
    }

    /// Pop the next queued frame, waiting asynchronously if empty.
    ///
    /// Returns `None` once closed and drained.
    pub async fn pop(&self) -> Option<Bytes> {
        loop {
            let notified = self.notify.notified();
            {
                let mut inner = self
                    .inner
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(frame) = inner.queue.pop_front() {
                    return Some(frame);
                }
                if inner.closed {
                    return None;
                }
            }
            notified.await;
        }
    }

    /// Close the queue and wake any waiting consumer.
    pub fn close(&self) {
        {
            let mut inner = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            inner.closed = true;
        }
        self.notify.notify_waiters();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[tokio::test]
    async fn lossy_queue_drops_oldest_when_full() {
        let q = LossyQueue::new(3);
        assert!(!q.push_drop_oldest(Bytes::from_static(b"a")));
        assert!(!q.push_drop_oldest(Bytes::from_static(b"b")));
        assert!(!q.push_drop_oldest(Bytes::from_static(b"c")));
        assert!(q.push_drop_oldest(Bytes::from_static(b"d")));

        assert_eq!(q.pop().await, Some(Bytes::from_static(b"b")));
        assert_eq!(q.pop().await, Some(Bytes::from_static(b"c")));
        assert_eq!(q.pop().await, Some(Bytes::from_static(b"d")));
        q.close();
        assert_eq!(q.pop().await, None);
    }
}
