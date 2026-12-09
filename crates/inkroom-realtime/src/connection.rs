//! Per-connection reader/writer tasks, heartbeats, strikes, and rate limits (`P06-04`, `S-15`).

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use governor::{Quota, RateLimiter};

use crate::{
    metrics,
    protocol::{CodecError, Frame},
    queues::{CloseReason, DisconnectSignal, LossyQueue},
    room::{PeerSubscription, RoomCommand, RoomConfig, RoomHandle, StrikeCounter},
};

const CLOSE_SEND_TIMEOUT: Duration = Duration::from_millis(500);
const PONG_CHANNEL_CAP: usize = 8;
const WRITER_BATCH_LIMIT: usize = 16;

/// Transport-neutral WebSocket message passed between `inkroom-server` and `inkroom-realtime`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsMessage {
    /// Binary WebSocket frame carrying an Inkroom protocol packet.
    Binary(Bytes),
    /// Text WebSocket frame (always rejected with `1003`, `S-14`).
    Text,
    /// WebSocket Ping control frame.
    Ping(Bytes),
    /// WebSocket Pong control frame.
    Pong(Bytes),
    /// WebSocket Close control frame with optional code and reason.
    Close(Option<(u16, String)>),
}

/// Drive a single authenticated WebSocket connection until disconnect or error.
///
/// Spawns/runs two concurrent halves:
/// - **Writer**: `select! { biased; disconnect, reliable_rx, pong_rx, lossy_queue, heartbeat_ping }`.
/// - **Reader**: enforces frame size caps, rejects text frames (`1003`), counts malformed-frame
///   strikes (`max_strikes`), enforces the per-connection `UPDATE` token bucket, and enforces
///   pong heartbeat timeouts (`heartbeat_timeout`).
pub async fn run_connection<Si, St, E>(
    sink: Si,
    stream: St,
    sub: PeerSubscription,
    config: RoomConfig,
) -> CloseReason
where
    Si: Sink<WsMessage, Error = E> + Unpin + Send + 'static,
    St: Stream<Item = Result<WsMessage, E>> + Unpin + Send + 'static,
    E: std::fmt::Display + Send + 'static,
{
    let (pong_tx, pong_rx) = tokio::sync::mpsc::channel(PONG_CHANNEL_CAP);

    let writer_disconnect = Arc::clone(&sub.disconnect);
    let reader_disconnect = Arc::clone(&sub.disconnect);

    let writer_handle = tokio::spawn(run_writer(
        sink,
        sub.reliable_rx,
        sub.lossy_queue,
        pong_rx,
        writer_disconnect,
        config.heartbeat_interval,
    ));

    let reader_handle = tokio::spawn(run_reader(
        stream,
        sub.room,
        sub.conn_id,
        reader_disconnect,
        sub.strikes,
        pong_tx,
        config,
    ));

    let _ = tokio::join!(writer_handle, reader_handle);

    let final_reason = sub.disconnect.reason().unwrap_or(CloseReason::Normal);
    metrics::record_disconnect(final_reason.metric_label());
    final_reason
}

async fn run_writer<Si, E>(
    mut sink: Si,
    mut reliable_rx: tokio::sync::mpsc::Receiver<Bytes>,
    lossy_queue: Arc<LossyQueue>,
    mut pong_rx: tokio::sync::mpsc::Receiver<Bytes>,
    disconnect: Arc<DisconnectSignal>,
    heartbeat_interval: Duration,
) where
    Si: Sink<WsMessage, Error = E> + Unpin + Send + 'static,
    E: std::fmt::Display + Send + 'static,
{
    let start = tokio::time::Instant::now() + heartbeat_interval;
    let mut ping_tick = tokio::time::interval_at(start, heartbeat_interval);
    ping_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    let mut close_sent = false;

    loop {
        tokio::select! {
            biased;

            reason = disconnect.wait() => {
                if reason != CloseReason::Backpressure {
                    while let Ok(frame) = reliable_rx.try_recv() {
                        if sink.send(WsMessage::Binary(frame)).await.is_err() {
                            break;
                        }
                    }
                }
                send_close_frame(&mut sink, reason).await;
                close_sent = true;
                break;
            }

            maybe_reliable = reliable_rx.recv() => {
                if let Some(first) = maybe_reliable {
                    if !flush_ws_batch(&mut sink, first, || reliable_rx.try_recv().ok()).await {
                        tracing::debug!("ws writer reliable batch send failed");
                        disconnect.trigger(CloseReason::GoingAway);
                        break;
                    }
                } else {
                    let reason = disconnect.reason().unwrap_or(CloseReason::GoingAway);
                    send_close_frame(&mut sink, reason).await;
                    close_sent = true;
                    break;
                }
            }

            maybe_pong = pong_rx.recv() => {
                if let Some(payload) = maybe_pong
                    && let Err(err) = sink.send(WsMessage::Pong(payload)).await
                {
                    tracing::debug!(error = %err, "ws writer pong send failed");
                    disconnect.trigger(CloseReason::GoingAway);
                    break;
                }
            }

            maybe_lossy = lossy_queue.pop() => {
                if let Some(first) = maybe_lossy {
                    if !flush_ws_batch(&mut sink, first, || lossy_queue.try_pop()).await {
                        tracing::debug!("ws writer lossy batch send failed");
                        disconnect.trigger(CloseReason::GoingAway);
                        break;
                    }
                } else {
                    // Lossy queue closed alongside disconnect; wait briefly for disconnect reason.
                    let reason = disconnect.reason().unwrap_or(CloseReason::GoingAway);
                    send_close_frame(&mut sink, reason).await;
                    close_sent = true;
                    break;
                }
            }

            _ = ping_tick.tick() => {
                if let Err(err) = sink.send(WsMessage::Ping(Bytes::new())).await {
                    tracing::debug!(error = %err, "ws writer ping send failed");
                    disconnect.trigger(CloseReason::GoingAway);
                    break;
                }
            }
        }
    }

    if !close_sent && let Some(reason) = disconnect.reason() {
        send_close_frame(&mut sink, reason).await;
    }
    let _ = tokio::time::timeout(CLOSE_SEND_TIMEOUT, sink.close()).await;
}

async fn flush_ws_batch<Si, E, F>(sink: &mut Si, first: Bytes, mut try_next: F) -> bool
where
    Si: Sink<WsMessage, Error = E> + Unpin,
    F: FnMut() -> Option<Bytes>,
{
    if sink.feed(WsMessage::Binary(first)).await.is_err() {
        return false;
    }
    let mut count = 1usize;
    while count < WRITER_BATCH_LIMIT {
        let Some(next) = try_next() else {
            break;
        };
        if sink.feed(WsMessage::Binary(next)).await.is_err() {
            return false;
        }
        count += 1;
    }
    sink.flush().await.is_ok()
}

async fn send_close_frame<Si, E>(sink: &mut Si, reason: CloseReason)
where
    Si: Sink<WsMessage, Error = E> + Unpin,
{
    let close_msg = WsMessage::Close(Some((reason.code(), reason.reason_text().to_owned())));
    let _ = tokio::time::timeout(CLOSE_SEND_TIMEOUT, sink.send(close_msg)).await;
}

async fn run_reader<St, E>(
    mut stream: St,
    room: RoomHandle,
    conn_id: u32,
    disconnect: Arc<DisconnectSignal>,
    strikes: Arc<StrikeCounter>,
    pong_tx: tokio::sync::mpsc::Sender<Bytes>,
    config: RoomConfig,
) where
    St: Stream<Item = Result<WsMessage, E>> + Unpin + Send + 'static,
    E: std::fmt::Display + Send + 'static,
{
    let update_rate = NonZeroU32::new(config.update_rate_per_sec).unwrap_or(NonZeroU32::MIN);
    let update_burst = NonZeroU32::new(config.update_burst).unwrap_or(NonZeroU32::MIN);
    let update_quota = Quota::per_second(update_rate).allow_burst(update_burst);
    let update_limiter = RateLimiter::direct(update_quota);

    let mut last_pong = tokio::time::Instant::now();

    loop {
        let pong_deadline = last_pong + config.heartbeat_timeout;

        tokio::select! {
            biased;

            _ = disconnect.wait() => {
                break;
            }

            () = tokio::time::sleep_until(pong_deadline) => {
                tracing::debug!(conn_id, "closing ws connection after pong timeout");
                disconnect.trigger(CloseReason::GoingAway);
                break;
            }

            maybe_msg = stream.next() => {
                let Some(msg_res) = maybe_msg else {
                    disconnect.trigger(CloseReason::Normal);
                    break;
                };
                let msg = match msg_res {
                    Ok(msg) => msg,
                    Err(err) => {
                        tracing::debug!(conn_id, error = %err, "ws stream read error");
                        disconnect.trigger(CloseReason::GoingAway);
                        break;
                    }
                };

                match msg {
                    WsMessage::Text => {
                        disconnect.trigger(CloseReason::UnsupportedData);
                        break;
                    }
                    WsMessage::Ping(payload) => {
                        let _ = pong_tx.try_send(payload);
                    }
                    WsMessage::Pong(_) => {
                        last_pong = tokio::time::Instant::now();
                    }
                    WsMessage::Close(_) => {
                        disconnect.trigger(CloseReason::Normal);
                        break;
                    }
                    WsMessage::Binary(bytes) => {
                        if bytes.len() > config.max_frame_bytes {
                            disconnect.trigger(CloseReason::TooLarge);
                            break;
                        }
                        let frame = match Frame::decode(&bytes, config.max_frame_bytes) {
                            Ok(frame) => frame,
                            Err(CodecError::FrameTooLarge { .. }) => {
                                disconnect.trigger(CloseReason::TooLarge);
                                break;
                            }
                            Err(_) => {
                                if strikes.record_strike() {
                                    disconnect.trigger(CloseReason::ProtocolError);
                                    break;
                                }
                                continue;
                            }
                        };

                        metrics::record_frame_in(frame.frame_type());

                        if matches!(frame, Frame::Update(_) | Frame::SyncStep2(_))
                            && update_limiter.check().is_err()
                        {
                            disconnect.trigger(CloseReason::RateLimitedOrTooManyConnections);
                            break;
                        }

                        if room
                            .send(RoomCommand::InboundFrame {
                                conn_id,
                                frame,
                                raw: bytes,
                            })
                            .await
                            .is_err()
                        {
                            disconnect.trigger(CloseReason::BoardNotFoundOrDeleted);
                            break;
                        }
                    }
                }
            }
        }
    }

    let _ = room.try_send(RoomCommand::Leave { conn_id });
}
