//! Prometheus metric definitions and recording helpers for `inkroom-realtime`.
//!
//! Metric names follow `docs/ARCHITECTURE.md` §9.

use std::time::Duration;

use crate::protocol::FrameType;

/// Metric name for currently active board rooms.
pub const ROOMS_ACTIVE: &str = "rooms_active";
/// Metric name for currently active WebSocket connections.
pub const CONNECTIONS_ACTIVE: &str = "connections_active";
/// Metric name for total inbound WebSocket frames by `type`.
pub const WS_FRAMES_IN_TOTAL: &str = "ws_frames_in_total";
/// Metric name for total outbound WebSocket frames by `type`.
pub const WS_FRAMES_OUT_TOTAL: &str = "ws_frames_out_total";
/// Metric name for frames dropped from lossy outbound queues.
pub const WS_DROPPED_LOSSY_TOTAL: &str = "ws_dropped_lossy_total";
/// Metric name for connections closed due to reliable outbound backpressure (`1013`).
pub const WS_BACKPRESSURE_DISCONNECTS_TOTAL: &str = "ws_backpressure_disconnects_total";
/// Metric name for all WebSocket disconnects by `reason`.
pub const WS_DISCONNECTS_TOTAL: &str = "ws_disconnects_total";
/// Metric name for viewer write frames dropped and answered with `CONTROL read_only`.
pub const WS_VIEWER_WRITES_DROPPED_TOTAL: &str = "ws_viewer_writes_dropped_total";
/// Metric name for `yrs` update apply duration histogram in seconds.
pub const ROOM_UPDATE_APPLY_SECONDS: &str = "room_update_apply_seconds";
/// Metric name for per-update broadcast fan-out peer counts.
pub const ROOM_BROADCAST_FANOUT: &str = "room_broadcast_fanout";
/// Metric name for first-join room activation latency in seconds.
pub const ROOM_FIRST_JOIN_SECONDS: &str = "room_first_join_seconds";
/// Metric name for write-behind persistence flush duration in seconds.
pub const PERSIST_FLUSH_SECONDS: &str = "persist_flush_seconds";
/// Metric name for compacted snapshot byte sizes.
pub const SNAPSHOT_BYTES: &str = "snapshot_bytes";
/// Metric name for persistence flush/snapshot errors.
pub const PERSIST_ERRORS_TOTAL: &str = "persist_errors_total";
/// Metric name for completed snapshot compactions.
pub const ROOM_COMPACTIONS_TOTAL: &str = "room_compactions_total";
/// Metric name for rejected updates due to document byte or object caps.
pub const DOC_LIMIT_REJECTIONS_TOTAL: &str = "doc_limit_rejections_total";

/// Initialize realtime gauges/counters to zero so they appear on `/metrics` at startup.
pub fn init_realtime_metrics() {
    metrics::gauge!(ROOMS_ACTIVE).set(0.0);
    metrics::gauge!(CONNECTIONS_ACTIVE).set(0.0);
    metrics::counter!(WS_DROPPED_LOSSY_TOTAL).absolute(0);
    metrics::counter!(WS_BACKPRESSURE_DISCONNECTS_TOTAL).absolute(0);
    metrics::counter!(WS_VIEWER_WRITES_DROPPED_TOTAL).absolute(0);
    metrics::counter!(PERSIST_ERRORS_TOTAL).absolute(0);
    metrics::counter!(ROOM_COMPACTIONS_TOTAL).absolute(0);
    metrics::counter!(DOC_LIMIT_REJECTIONS_TOTAL).absolute(0);
}

/// Record the active room gauge delta (`+1` or `-1`).
pub fn set_rooms_active(count: usize) {
    #[expect(clippy::cast_precision_loss)]
    let val = count as f64;
    metrics::gauge!(ROOMS_ACTIVE).set(val);
}

/// Increment active WebSocket connections gauge.
pub fn inc_connections_active() {
    metrics::gauge!(CONNECTIONS_ACTIVE).increment(1.0);
}

/// Decrement active WebSocket connections gauge.
pub fn dec_connections_active() {
    metrics::gauge!(CONNECTIONS_ACTIVE).decrement(1.0);
}

/// Record an inbound WebSocket protocol frame.
pub fn record_frame_in(frame_type: FrameType) {
    metrics::counter!(WS_FRAMES_IN_TOTAL, "type" => frame_type_label(frame_type)).increment(1);
}

/// Record an outbound WebSocket protocol frame.
pub fn record_frame_out(frame_type: FrameType) {
    record_frames_out(frame_type, 1);
}

/// Record `count` outbound WebSocket protocol frames of `frame_type`.
pub fn record_frames_out(frame_type: FrameType, count: u64) {
    if count > 0 {
        metrics::counter!(WS_FRAMES_OUT_TOTAL, "type" => frame_type_label(frame_type))
            .increment(count);
    }
}

/// Record one dropped frame from a connection's bounded lossy queue.
pub fn record_lossy_drop() {
    metrics::counter!(WS_DROPPED_LOSSY_TOTAL).increment(1);
}

/// Record a slow-consumer reliable-queue overflow disconnect (`1013`).
pub fn record_backpressure_disconnect() {
    metrics::counter!(WS_BACKPRESSURE_DISCONNECTS_TOTAL).increment(1);
}

/// Record a WebSocket disconnect reason.
pub fn record_disconnect(reason: &'static str) {
    metrics::counter!(WS_DISCONNECTS_TOTAL, "reason" => reason).increment(1);
}

/// Record a dropped write attempt from a `Viewer` connection.
pub fn record_viewer_write_dropped() {
    metrics::counter!(WS_VIEWER_WRITES_DROPPED_TOTAL).increment(1);
}

/// Record duration spent applying an update to a room's `yrs::Doc`.
pub fn record_update_apply(elapsed: Duration) {
    metrics::histogram!(ROOM_UPDATE_APPLY_SECONDS).record(elapsed.as_secs_f64());
}

/// Record the number of peers receiving a broadcast update.
pub fn record_broadcast_fanout(peers: usize) {
    #[expect(clippy::cast_precision_loss)]
    let count = peers as f64;
    metrics::histogram!(ROOM_BROADCAST_FANOUT).record(count);
}

/// Record first-join room load + activation latency.
pub fn record_first_join(elapsed: Duration) {
    metrics::histogram!(ROOM_FIRST_JOIN_SECONDS).record(elapsed.as_secs_f64());
}

/// Record write-behind flush duration.
pub fn record_persist_flush(elapsed: Duration) {
    metrics::histogram!(PERSIST_FLUSH_SECONDS).record(elapsed.as_secs_f64());
}

/// Record compacted V2 snapshot size in bytes.
pub fn record_snapshot_bytes(bytes: usize) {
    #[expect(clippy::cast_precision_loss)]
    let val = bytes as f64;
    metrics::histogram!(SNAPSHOT_BYTES).record(val);
}

/// Record one persistence flush or snapshot error.
pub fn record_persist_error() {
    metrics::counter!(PERSIST_ERRORS_TOTAL).increment(1);
}

/// Record one completed snapshot compaction.
pub fn record_room_compaction() {
    metrics::counter!(ROOM_COMPACTIONS_TOTAL).increment(1);
}

/// Record one document byte or object-count limit rejection.
pub fn record_doc_limit_rejection() {
    metrics::counter!(DOC_LIMIT_REJECTIONS_TOTAL).increment(1);
}

const fn frame_type_label(frame_type: FrameType) -> &'static str {
    match frame_type {
        FrameType::SyncStep1 => "sync_step1",
        FrameType::SyncStep2 => "sync_step2",
        FrameType::Update => "update",
        FrameType::PresenceLocal => "presence_local",
        FrameType::PresenceBatch => "presence_batch",
        FrameType::LiveStroke => "live_stroke",
        FrameType::Control => "control",
        FrameType::ControlAck => "control_ack",
    }
}
