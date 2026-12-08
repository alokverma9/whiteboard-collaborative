//! Unit & actor tests for `RoomRegistry`, `RoomActor`, `run_connection`, heartbeats,
//! strike limits, token-bucket rate limits, backpressure, and role enforcement (`P06-04`..`P06-06`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_util::{Sink, Stream};
use inkroom_core::{
    board::Role,
    ids::{BoardId, UserId},
};
use inkroom_realtime::{
    connection::{WsMessage, run_connection},
    protocol::{ControlCode, Frame, FrameType, PresenceLocal, encode_raw_yjs_frame},
    queues::CloseReason,
    room::{JoinError, PeerIdentity, RoomConfig, RoomRegistry},
};
use tokio::sync::mpsc;
use yrs::{Doc, Map, Options, ReadTxn, StateVector, Transact, block::ClientID};

type BoxSink = Pin<Box<dyn Sink<WsMessage, Error = std::io::Error> + Send>>;
type BoxStream = Pin<Box<dyn Stream<Item = Result<WsMessage, std::io::Error>> + Send>>;

fn memory_ws_pair() -> (
    BoxSink,
    BoxStream,
    mpsc::Sender<WsMessage>,
    mpsc::Receiver<WsMessage>,
) {
    let (in_tx, in_rx) = mpsc::channel::<WsMessage>(512);
    let (out_tx, out_rx) = mpsc::channel::<WsMessage>(512);

    let stream: BoxStream = Box::pin(futures_util::stream::unfold(in_rx, |mut rx| async move {
        rx.recv().await.map(|msg| (Ok(msg), rx))
    }));

    let sink: BoxSink = Box::pin(futures_util::sink::unfold(
        out_tx,
        |tx, item: WsMessage| async move {
            tx.send(item).await.map_err(|_| {
                std::io::Error::new(std::io::ErrorKind::BrokenPipe, "client receiver dropped")
            })?;
            Ok(tx)
        },
    ));

    (sink, stream, in_tx, out_rx)
}

#[tokio::test]
async fn text_frame_and_oversized_frame_close_with_expected_codes() {
    let cfg = RoomConfig {
        max_frame_bytes: 64,
        ..RoomConfig::default()
    };
    let registry = RoomRegistry::new(cfg.clone());
    let board_id = BoardId::new_v7();

    // 1. Text frame -> 1003
    let sub1 = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Alice".to_owned(),
                role: Role::Editor,
            },
        )
        .await
        .unwrap();
    let (sink1, stream1, in_tx1, mut out_rx1) = memory_ws_pair();
    let conn1 = tokio::spawn(run_connection(sink1, stream1, sub1, cfg.clone()));

    in_tx1.send(WsMessage::Text).await.unwrap();
    assert_eq!(conn1.await.unwrap(), CloseReason::UnsupportedData);
    // Drain until Close frame
    let mut got_1003 = false;
    while let Some(msg) = out_rx1.recv().await {
        if let WsMessage::Close(Some((code, _))) = msg {
            assert_eq!(code, 1003);
            got_1003 = true;
            break;
        }
    }
    assert!(got_1003);

    // 2. Oversized binary frame -> 4413
    let sub2 = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Bob".to_owned(),
                role: Role::Editor,
            },
        )
        .await
        .unwrap();
    let (sink2, stream2, in_tx2, mut out_rx2) = memory_ws_pair();
    let conn2 = tokio::spawn(run_connection(sink2, stream2, sub2, cfg));

    in_tx2
        .send(WsMessage::Binary(Bytes::from(vec![0x02; 65])))
        .await
        .unwrap();
    assert_eq!(conn2.await.unwrap(), CloseReason::TooLarge);
    let mut got_4413 = false;
    while let Some(msg) = out_rx2.recv().await {
        if let WsMessage::Close(Some((code, _))) = msg {
            assert_eq!(code, 4413);
            got_4413 = true;
            break;
        }
    }
    assert!(got_4413);
}

#[tokio::test]
async fn strike_counter_closes_connection_after_5_malformed_frames() {
    let cfg = RoomConfig {
        max_strikes: 5,
        ..RoomConfig::default()
    };
    let registry = RoomRegistry::new(cfg.clone());
    let board_id = BoardId::new_v7();
    let sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Mallory".to_owned(),
                role: Role::Editor,
            },
        )
        .await
        .unwrap();
    let (sink, stream, in_tx, _out_rx) = memory_ws_pair();
    let conn = tokio::spawn(run_connection(sink, stream, sub, cfg));

    // Send 4 invalid frames (unknown opcode 0x99) -> connection stays alive
    for _ in 0..4 {
        in_tx
            .send(WsMessage::Binary(Bytes::from_static(&[0x99, 0x01])))
            .await
            .unwrap();
    }
    tokio::task::yield_now().await;
    assert!(!conn.is_finished());

    // 5th malformed frame -> ProtocolError (1002)
    in_tx
        .send(WsMessage::Binary(Bytes::from_static(&[0x99, 0x01])))
        .await
        .unwrap();
    assert_eq!(conn.await.unwrap(), CloseReason::ProtocolError);
}

#[tokio::test]
async fn token_bucket_rate_limit_closes_with_4429() {
    let cfg = RoomConfig {
        update_rate_per_sec: 5,
        update_burst: 5,
        ..RoomConfig::default()
    };
    let registry = RoomRegistry::new(cfg.clone());
    let board_id = BoardId::new_v7();
    let sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Spammer".to_owned(),
                role: Role::Editor,
            },
        )
        .await
        .unwrap();
    let (sink, stream, in_tx, _out_rx) = memory_ws_pair();
    let conn = tokio::spawn(run_connection(sink, stream, sub, cfg));

    let empty_update = encode_raw_yjs_frame(FrameType::Update, &[0, 0]);
    for _ in 0..10 {
        if in_tx
            .send(WsMessage::Binary(empty_update.clone()))
            .await
            .is_err()
        {
            break;
        }
    }
    assert_eq!(
        conn.await.unwrap(),
        CloseReason::RateLimitedOrTooManyConnections
    );
}

#[tokio::test(start_paused = true)]
async fn heartbeat_pings_every_20s_and_closes_after_60s_without_pong() {
    let cfg = RoomConfig {
        heartbeat_interval: Duration::from_secs(20),
        heartbeat_timeout: Duration::from_secs(60),
        ..RoomConfig::default()
    };
    let registry = RoomRegistry::new(cfg.clone());
    let board_id = BoardId::new_v7();
    let sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Idle".to_owned(),
                role: Role::Viewer,
            },
        )
        .await
        .unwrap();
    let (sink, stream, in_tx, mut out_rx) = memory_ws_pair();
    let conn = tokio::spawn(run_connection(sink, stream, sub, cfg));

    // Drain initial SYNC_STEP1.
    let _ = out_rx.recv().await.unwrap();

    // Advance 21s -> room emits initial PresenceBatch (50 ms) and writer emits Ping (20 s).
    tokio::time::advance(Duration::from_secs(21)).await;
    let mut got_ping = false;
    for _ in 0..4 {
        let msg = tokio::time::timeout(Duration::from_millis(50), out_rx.recv())
            .await
            .unwrap()
            .unwrap();
        if matches!(msg, WsMessage::Ping(_)) {
            got_ping = true;
            break;
        }
    }
    assert!(got_ping);

    // Respond with Pong -> keeps connection alive past 60s from start!
    in_tx.send(WsMessage::Pong(Bytes::new())).await.unwrap();
    tokio::time::advance(Duration::from_secs(45)).await;
    tokio::task::yield_now().await;
    assert!(!conn.is_finished());

    // Advance another 65s without Pong -> closes!
    tokio::time::advance(Duration::from_secs(65)).await;
    assert_eq!(conn.await.unwrap(), CloseReason::GoingAway);
}

#[tokio::test(start_paused = true)]
async fn idle_room_evicts_after_timeout_and_enforces_room_cap() {
    let cfg = RoomConfig {
        idle_timeout: Duration::from_secs(5),
        max_connections_per_room: 2,
        ..RoomConfig::default()
    };
    let registry = RoomRegistry::new(cfg);
    let board_id = BoardId::new_v7();

    let s1 = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "U1".to_owned(),
                role: Role::Owner,
            },
        )
        .await
        .unwrap();
    let s2 = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "U2".to_owned(),
                role: Role::Editor,
            },
        )
        .await
        .unwrap();
    let s3 = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "U3".to_owned(),
                role: Role::Viewer,
            },
        )
        .await;
    assert!(matches!(s3, Err(JoinError::RoomFull)));
    assert_eq!(registry.active_rooms_count(), 1);

    // Leave both peers -> room becomes idle, evicts after 5s.
    s1.room
        .send(inkroom_realtime::room::RoomCommand::Leave {
            conn_id: s1.conn_id,
        })
        .await
        .unwrap();
    s2.room
        .send(inkroom_realtime::room::RoomCommand::Leave {
            conn_id: s2.conn_id,
        })
        .await
        .unwrap();

    // Let RoomActor process both Leave commands before advancing mock time.
    for _ in 0..5 {
        tokio::task::yield_now().await;
    }

    tokio::time::advance(Duration::from_secs(6)).await;
    for _ in 0..5 {
        tokio::task::yield_now().await;
    }
    assert_eq!(registry.active_rooms_count(), 0);
}

#[tokio::test]
async fn viewer_update_is_dropped_and_receives_control_read_only() {
    let cfg = RoomConfig::default();
    let registry = RoomRegistry::new(cfg.clone());
    let board_id = BoardId::new_v7();

    let viewer_sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Viewer".to_owned(),
                role: Role::Viewer,
            },
        )
        .await
        .unwrap();
    let editor_sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Editor".to_owned(),
                role: Role::Editor,
            },
        )
        .await
        .unwrap();

    let (vsink, vstream, v_in, mut v_out) = memory_ws_pair();
    let (esink, estream, _e_in, mut e_out) = memory_ws_pair();
    let _v_task = tokio::spawn(run_connection(vsink, vstream, viewer_sub, cfg.clone()));
    let _e_task = tokio::spawn(run_connection(esink, estream, editor_sub, cfg.clone()));

    // Drain initial handshake frames for viewer.
    let _ = v_out.recv().await.unwrap(); // SYNC_STEP1
    let _ = e_out.recv().await.unwrap(); // SYNC_STEP1

    // Viewer fabricates a real Yjs update and sends it.
    let rogue_doc = Doc::with_options(Options {
        client_id: ClientID::new(999),
        ..Options::default()
    });
    let objects = rogue_doc.get_or_insert_map("objects");
    {
        let mut txn = rogue_doc.transact_mut();
        objects.insert(&mut txn, "evil", "hacked");
    }
    let bytes = rogue_doc
        .transact()
        .encode_state_as_update_v1(&StateVector::default());
    let update_frame = encode_raw_yjs_frame(FrameType::Update, &bytes);
    v_in.send(WsMessage::Binary(update_frame)).await.unwrap();

    // Viewer must receive CONTROL read_only.
    let mut got_read_only = false;
    for _ in 0..5 {
        if let Some(WsMessage::Binary(raw)) = v_out.recv().await
            && let Ok(Frame::Control(ctrl)) = Frame::decode(&raw, cfg.max_frame_bytes)
            && ctrl.code == ControlCode::ReadOnly
        {
            got_read_only = true;
            break;
        }
    }
    assert!(got_read_only);

    // Editor must NOT receive any UPDATE from the viewer.
    let maybe_editor_msg = tokio::time::timeout(Duration::from_millis(80), e_out.recv()).await;
    if let Ok(Some(WsMessage::Binary(raw))) = maybe_editor_msg {
        let frame = Frame::decode(&raw, cfg.max_frame_bytes).unwrap();
        assert!(!matches!(frame, Frame::Update(_)));
    }
}

#[tokio::test]
async fn slow_client_is_disconnected_1013_without_stalling_fast_peer() {
    let cfg = RoomConfig {
        reliable_queue_cap: 4,
        update_rate_per_sec: 10_000,
        update_burst: 10_000,
        ..RoomConfig::default()
    };
    let registry = RoomRegistry::new(cfg.clone());
    let board_id = BoardId::new_v7();

    let sender_sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Sender".to_owned(),
                role: Role::Editor,
            },
        )
        .await
        .unwrap();
    let fast_sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Fast".to_owned(),
                role: Role::Editor,
            },
        )
        .await
        .unwrap();
    // Slow peer never polls `reliable_rx` or `run_connection` (simulates stalled consumer).
    let slow_sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Slow".to_owned(),
                role: Role::Viewer,
            },
        )
        .await
        .unwrap();

    let (ssink, sstream, s_in, _s_out) = memory_ws_pair();
    let (fsink, fstream, _f_in, mut f_out) = memory_ws_pair();
    let _s_task = tokio::spawn(run_connection(ssink, sstream, sender_sub, cfg.clone()));
    let _f_task = tokio::spawn(run_connection(fsink, fstream, fast_sub, cfg.clone()));

    // Wait until fast peer's writer task is actively draining (`SYNC_STEP1`).
    let _ = f_out.recv().await.unwrap();

    let doc = Doc::with_options(Options {
        client_id: ClientID::new(11),
        ..Options::default()
    });
    let map = doc.get_or_insert_map("objects");

    for idx in 0..20_u32 {
        let prev = doc.transact().state_vector();
        {
            let mut txn = doc.transact_mut();
            map.insert(&mut txn, format!("k-{idx}"), idx.to_string());
        }
        let diff = doc.transact().encode_diff_v1(&prev);
        s_in.send(WsMessage::Binary(encode_raw_yjs_frame(
            FrameType::Update,
            &diff,
        )))
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(2)).await;
    }

    // Slow consumer must have been triggered with Backpressure (`1013`).
    let slow_reason = tokio::time::timeout(Duration::from_secs(2), slow_sub.disconnect.wait())
        .await
        .expect("slow peer disconnected promptly");
    assert_eq!(slow_reason, CloseReason::Backpressure);

    // Fast peer must receive all 20 UPDATE frames without stalling.
    let mut updates_seen = 0_usize;
    while updates_seen < 20 {
        let msg = tokio::time::timeout(Duration::from_secs(2), f_out.recv())
            .await
            .expect("fast peer received update")
            .unwrap();
        if let WsMessage::Binary(raw) = msg
            && let Ok(Frame::Update(_)) = Frame::decode(&raw, cfg.max_frame_bytes)
        {
            updates_seen += 1;
        }
    }
    assert_eq!(updates_seen, 20);
}

#[tokio::test]
async fn biased_select_delivers_reliable_before_lossy() {
    let cfg = RoomConfig::default();
    let registry = RoomRegistry::new(cfg.clone());
    let board_id = BoardId::new_v7();
    let sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Biased".to_owned(),
                role: Role::Editor,
            },
        )
        .await
        .unwrap();

    // Enqueue a lossy frame, and also keep reliable SYNC_STEP1 already queued from join.
    let lossy_frame = Frame::PresenceBatch(inkroom_realtime::protocol::PresenceBatch::default())
        .encode(cfg.max_frame_bytes)
        .unwrap();
    sub.lossy_queue.push_drop_oldest(lossy_frame);

    let (sink, stream, in_tx, mut out_rx) = memory_ws_pair();
    let conn = tokio::spawn(run_connection(sink, stream, sub, cfg.clone()));

    let first = out_rx.recv().await.unwrap();
    let WsMessage::Binary(bytes) = first else {
        panic!("expected binary frame");
    };
    assert!(matches!(
        Frame::decode(&bytes, cfg.max_frame_bytes).unwrap(),
        Frame::SyncStep1(_)
    ));

    let second = out_rx.recv().await.unwrap();
    let WsMessage::Binary(bytes2) = second else {
        panic!("expected binary frame");
    };
    assert!(matches!(
        Frame::decode(&bytes2, cfg.max_frame_bytes).unwrap(),
        Frame::PresenceBatch(_)
    ));

    in_tx.send(WsMessage::Close(None)).await.unwrap();
    assert_eq!(conn.await.unwrap(), CloseReason::Normal);
}

#[derive(Default)]
struct StubPersistence {
    boards: std::sync::Mutex<
        std::collections::HashMap<BoardId, inkroom_realtime::persistence::LoadedRoomState>,
    >,
}

impl inkroom_realtime::persistence::RoomPersistence for StubPersistence {
    fn load_room(
        &self,
        board_id: BoardId,
    ) -> inkroom_realtime::persistence::PersistFuture<
        '_,
        inkroom_realtime::persistence::LoadedRoomState,
    > {
        Box::pin(async move {
            self.boards
                .lock()
                .unwrap()
                .get(&board_id)
                .cloned()
                .ok_or(inkroom_realtime::persistence::PersistenceError::BoardNotFound)
        })
    }

    fn append_updates(
        &self,
        _board_id: BoardId,
        _merged_v2: Bytes,
        _object_count: i32,
    ) -> inkroom_realtime::persistence::PersistFuture<'_, i64> {
        Box::pin(async move { Ok(1) })
    }

    fn save_snapshot_and_compact(
        &self,
        _board_id: BoardId,
        _snapshot_v2: Bytes,
        _through_update_id: i64,
        _object_count: i32,
        _size_bytes: i64,
    ) -> inkroom_realtime::persistence::PersistFuture<'_, ()> {
        Box::pin(async move { Ok(()) })
    }
}

#[tokio::test]
async fn room_loads_snapshot_and_tail_on_first_join() {
    use inkroom_core::plans::PlanTier;
    use inkroom_realtime::persistence::{LoadedRoomState, PersistedUpdate, encode_doc_v2};
    use yrs::{Doc, Map, StateVector, Transact, WriteTxn, updates::encoder::Encode};

    // Build a V2 snapshot containing shape_1, then a V2 tail update adding shape_2.
    let seed_doc = Doc::new();
    {
        let mut txn = seed_doc.transact_mut();
        let objects = txn.get_or_insert_map("objects");
        objects.insert(&mut txn, "shape_1", "rect");
    }
    let snapshot_v2 = encode_doc_v2(&seed_doc);
    let sv_before_tail = seed_doc.transact().state_vector();
    {
        let mut txn = seed_doc.transact_mut();
        let objects = txn.get_or_insert_map("objects");
        objects.insert(&mut txn, "shape_2", "ellipse");
    }
    let tail_v2 = Bytes::from(
        seed_doc
            .transact()
            .encode_state_as_update_v2(&sv_before_tail),
    );

    let board_id = BoardId::new_v7();
    let persistence = Arc::new(StubPersistence::default());
    persistence.boards.lock().unwrap().insert(
        board_id,
        LoadedRoomState {
            snapshot: Some(snapshot_v2),
            snapshot_update_id: 10,
            tail_updates: vec![PersistedUpdate {
                id: 11,
                data: tail_v2,
            }],
            plan_limits: PlanTier::Free.limits(),
        },
    );

    let cfg = RoomConfig::default();
    let registry = RoomRegistry::with_persistence(cfg.clone(), persistence);

    // Missing board returns BoardNotFound and does not leave a room registered.
    let missing_res = registry
        .join(
            BoardId::new_v7(),
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Ghost".to_owned(),
                role: Role::Viewer,
            },
        )
        .await;
    assert!(matches!(missing_res, Err(JoinError::BoardNotFound)));
    assert_eq!(registry.active_rooms_count(), 0);

    // First join loads snapshot + tail and sends SYNC_STEP2 diff containing both shapes.
    let mut sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Reader".to_owned(),
                role: Role::Viewer,
            },
        )
        .await
        .unwrap();

    // Consume server's initial SYNC_STEP1.
    let _ = sub.reliable_rx.recv().await.unwrap();

    // Send client's empty state vector to receive full state diff.
    let client_sv = Bytes::from(StateVector::default().encode_v1());
    let req_frame = Frame::SyncStep1(client_sv);
    let raw = req_frame.encode(cfg.max_frame_bytes).unwrap();
    sub.room
        .send(inkroom_realtime::room::RoomCommand::InboundFrame {
            conn_id: sub.conn_id,
            frame: req_frame,
            raw,
        })
        .await
        .unwrap();

    let diff_bytes = sub.reliable_rx.recv().await.unwrap();
    let Frame::SyncStep2(diff_payload) = Frame::decode(&diff_bytes, cfg.max_frame_bytes).unwrap()
    else {
        panic!("expected SYNC_STEP2");
    };

    let client_doc = Doc::new();
    let diff = inkroom_realtime::protocol::decode_yjs_update(&diff_payload).unwrap();
    client_doc.transact_mut().apply_update(diff).unwrap();
    let txn = client_doc.transact();
    let objects = txn.get_map("objects").unwrap();
    assert_eq!(objects.len(&txn), 2);
}

#[derive(Clone)]
struct RecordedSnapshot {
    board_id: BoardId,
    data: Bytes,
    through_update_id: i64,
    object_count: i32,
    size_bytes: i64,
}

struct RecordingPersistence {
    boards: std::sync::Mutex<
        std::collections::HashMap<BoardId, inkroom_realtime::persistence::LoadedRoomState>,
    >,
    appended: std::sync::Mutex<Vec<(BoardId, Bytes, i32)>>,
    snapshots: std::sync::Mutex<Vec<RecordedSnapshot>>,
    fail_appends: std::sync::atomic::AtomicBool,
    next_id: std::sync::atomic::AtomicI64,
    append_notify: tokio::sync::Notify,
    snapshot_notify: tokio::sync::Notify,
}

impl RecordingPersistence {
    fn new(board_id: BoardId) -> Self {
        let mut boards = std::collections::HashMap::new();
        boards.insert(
            board_id,
            inkroom_realtime::persistence::LoadedRoomState {
                snapshot: None,
                snapshot_update_id: 0,
                tail_updates: Vec::new(),
                plan_limits: inkroom_core::plans::PlanTier::Free.limits(),
            },
        );
        Self {
            boards: std::sync::Mutex::new(boards),
            appended: std::sync::Mutex::new(Vec::new()),
            snapshots: std::sync::Mutex::new(Vec::new()),
            fail_appends: std::sync::atomic::AtomicBool::new(false),
            next_id: std::sync::atomic::AtomicI64::new(1),
            append_notify: tokio::sync::Notify::new(),
            snapshot_notify: tokio::sync::Notify::new(),
        }
    }
}

impl inkroom_realtime::persistence::RoomPersistence for RecordingPersistence {
    fn load_room(
        &self,
        board_id: BoardId,
    ) -> inkroom_realtime::persistence::PersistFuture<
        '_,
        inkroom_realtime::persistence::LoadedRoomState,
    > {
        Box::pin(async move {
            self.boards
                .lock()
                .unwrap()
                .get(&board_id)
                .cloned()
                .ok_or(inkroom_realtime::persistence::PersistenceError::BoardNotFound)
        })
    }

    fn append_updates(
        &self,
        board_id: BoardId,
        merged_v2: Bytes,
        object_count: i32,
    ) -> inkroom_realtime::persistence::PersistFuture<'_, i64> {
        Box::pin(async move {
            if self.fail_appends.load(std::sync::atomic::Ordering::SeqCst) {
                self.append_notify.notify_waiters();
                return Err(inkroom_realtime::persistence::PersistenceError::Backend(
                    "db unavailable".to_owned(),
                ));
            }
            let id = self
                .next_id
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.appended
                .lock()
                .unwrap()
                .push((board_id, merged_v2, object_count));
            self.append_notify.notify_waiters();
            Ok(id)
        })
    }

    fn save_snapshot_and_compact(
        &self,
        board_id: BoardId,
        snapshot_v2: Bytes,
        through_update_id: i64,
        object_count: i32,
        size_bytes: i64,
    ) -> inkroom_realtime::persistence::PersistFuture<'_, ()> {
        Box::pin(async move {
            self.snapshots.lock().unwrap().push(RecordedSnapshot {
                board_id,
                data: snapshot_v2,
                through_update_id,
                object_count,
                size_bytes,
            });
            self.snapshot_notify.notify_waiters();
            Ok(())
        })
    }
}

fn make_object_insert_v1(key: &str) -> Bytes {
    use yrs::{Doc, Map, Transact, WriteTxn};
    let doc = Doc::new();
    let mut txn = doc.transact_mut();
    let objects = txn.get_or_insert_map("objects");
    objects.insert(&mut txn, key, "rect");
    Bytes::from(txn.encode_update_v1())
}

#[tokio::test]
async fn write_behind_merges_flushes_on_interval_and_threshold() {
    use yrs::{Doc, Map, ReadTxn, Transact, Update, updates::decoder::Decode};

    let board_id = BoardId::new_v7();
    let persistence = Arc::new(RecordingPersistence::new(board_id));
    let cfg = RoomConfig {
        flush_interval: Duration::from_millis(80),
        flush_threshold_bytes: 1024,
        ..RoomConfig::default()
    };
    let registry = RoomRegistry::with_persistence(cfg.clone(), Arc::clone(&persistence) as _);

    let sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Writer".to_owned(),
                role: Role::Editor,
            },
        )
        .await
        .unwrap();

    // Send 3 small updates within the flush interval -> merged into 1 V2 row.
    for i in 0..3 {
        let update = make_object_insert_v1(&format!("k{i}"));
        let frame = Frame::Update(update);
        let raw = frame.encode(cfg.max_frame_bytes).unwrap();
        sub.room
            .send(inkroom_realtime::room::RoomCommand::InboundFrame {
                conn_id: sub.conn_id,
                frame,
                raw,
            })
            .await
            .unwrap();
    }

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if !persistence.appended.lock().unwrap().is_empty() {
                break;
            }
            persistence.append_notify.notified().await;
        }
    })
    .await
    .unwrap();

    let rows = persistence.appended.lock().unwrap().clone();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].2, 3);

    // Verify stored V2 payload decodes cleanly and reconstructs all 3 objects.
    let verify_doc = Doc::new();
    let decoded = Update::decode_v2(&rows[0].1).unwrap();
    verify_doc.transact_mut().apply_update(decoded).unwrap();
    let txn = verify_doc.transact();
    assert_eq!(txn.get_map("objects").unwrap().len(&txn), 3);
}

#[tokio::test]
async fn write_behind_retries_with_backoff_and_caps_buffer_with_read_only() {
    let board_id = BoardId::new_v7();
    let persistence = Arc::new(RecordingPersistence::new(board_id));
    persistence
        .fail_appends
        .store(true, std::sync::atomic::Ordering::SeqCst);

    let u1 = make_object_insert_v1("obj_1");
    let u2 = make_object_insert_v1("obj_2");

    let cfg = RoomConfig {
        flush_interval: Duration::from_millis(20),
        flush_threshold_bytes: 10,
        max_pending_persist_bytes: u1.len(),
        persist_retry_base: Duration::from_millis(30),
        persist_retry_max: Duration::from_millis(120),
        ..RoomConfig::default()
    };
    let registry = RoomRegistry::with_persistence(cfg.clone(), Arc::clone(&persistence) as _);

    let mut sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Writer".to_owned(),
                role: Role::Editor,
            },
        )
        .await
        .unwrap();
    let _ = sub.reliable_rx.recv().await.unwrap(); // initial SYNC_STEP1

    // First update triggers immediate flush (which fails -> stays buffered at cap).
    let f1 = Frame::Update(u1.clone());
    let raw1 = f1.encode(cfg.max_frame_bytes).unwrap();
    sub.room
        .send(inkroom_realtime::room::RoomCommand::InboundFrame {
            conn_id: sub.conn_id,
            frame: f1,
            raw: raw1,
        })
        .await
        .unwrap();
    persistence.append_notify.notified().await;

    // Second update while buffer is at cap is rejected with CONTROL read_only.
    let f2 = Frame::Update(u2.clone());
    let raw2 = f2.encode(cfg.max_frame_bytes).unwrap();
    sub.room
        .send(inkroom_realtime::room::RoomCommand::InboundFrame {
            conn_id: sub.conn_id,
            frame: f2,
            raw: raw2,
        })
        .await
        .unwrap();

    let ctrl_bytes = sub.reliable_rx.recv().await.unwrap();
    let Frame::Control(ctrl) = Frame::decode(&ctrl_bytes, cfg.max_frame_bytes).unwrap() else {
        panic!("expected CONTROL read_only when buffer is full");
    };
    assert_eq!(ctrl.code, inkroom_realtime::protocol::ControlCode::ReadOnly);

    // Recover DB -> backoff retry succeeds and persists u1.
    persistence
        .fail_appends
        .store(false, std::sync::atomic::Ordering::SeqCst);
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if !persistence.appended.lock().unwrap().is_empty() {
                break;
            }
            persistence.append_notify.notified().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(persistence.appended.lock().unwrap().len(), 1);
    assert_eq!(persistence.appended.lock().unwrap()[0].2, 1);

    // Now writes work again.
    let f2_retry = Frame::Update(u2);
    let raw2_retry = f2_retry.encode(cfg.max_frame_bytes).unwrap();
    sub.room
        .send(inkroom_realtime::room::RoomCommand::InboundFrame {
            conn_id: sub.conn_id,
            frame: f2_retry,
            raw: raw2_retry,
        })
        .await
        .unwrap();

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if persistence.appended.lock().unwrap().len() >= 2 {
                break;
            }
            persistence.append_notify.notified().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(persistence.appended.lock().unwrap()[1].2, 2);
}

#[tokio::test]
async fn compaction_triggers_on_tail_rows_and_evicts_after_idle() {
    use yrs::{Doc, Map, ReadTxn, Transact, Update, updates::decoder::Decode};

    let board_id = BoardId::new_v7();
    let persistence = Arc::new(RecordingPersistence::new(board_id));
    let cfg = RoomConfig {
        idle_timeout: Duration::from_millis(80),
        flush_interval: Duration::from_millis(20),
        flush_threshold_bytes: 1,
        compaction_tail_rows: 2,
        compaction_tail_bytes: 10 * 1024 * 1024,
        ..RoomConfig::default()
    };
    let registry = RoomRegistry::with_persistence(cfg.clone(), Arc::clone(&persistence) as _);

    let sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Compactor".to_owned(),
                role: Role::Editor,
            },
        )
        .await
        .unwrap();

    // Send 3 separate updates (threshold=1 flushes each, tail_rows reaches 3 > 2 -> triggers compaction).
    for i in 0..3 {
        let f = Frame::Update(make_object_insert_v1(&format!("c{i}")));
        let raw = f.encode(cfg.max_frame_bytes).unwrap();
        sub.room
            .send(inkroom_realtime::room::RoomCommand::InboundFrame {
                conn_id: sub.conn_id,
                frame: f,
                raw,
            })
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while persistence.appended.lock().unwrap().len() <= i {
                persistence.append_notify.notified().await;
            }
        })
        .await
        .unwrap();
    }

    tokio::time::timeout(Duration::from_secs(2), async {
        while persistence.snapshots.lock().unwrap().is_empty() {
            persistence.snapshot_notify.notified().await;
        }
    })
    .await
    .unwrap();

    let first_snap = persistence.snapshots.lock().unwrap()[0].clone();
    assert_eq!(first_snap.board_id, board_id);
    assert_eq!(first_snap.through_update_id, 3);
    assert_eq!(first_snap.object_count, 3);
    assert!(first_snap.size_bytes > 0);

    // Add 1 more object and leave -> idle eviction writes final snapshot and frees room.
    let f4 = Frame::Update(make_object_insert_v1("c3"));
    let raw4 = f4.encode(cfg.max_frame_bytes).unwrap();
    sub.room
        .send(inkroom_realtime::room::RoomCommand::InboundFrame {
            conn_id: sub.conn_id,
            frame: f4,
            raw: raw4,
        })
        .await
        .unwrap();
    sub.room
        .send(inkroom_realtime::room::RoomCommand::Leave {
            conn_id: sub.conn_id,
        })
        .await
        .unwrap();

    tokio::time::timeout(Duration::from_secs(2), async {
        while registry.active_rooms_count() > 0 || persistence.snapshots.lock().unwrap().len() < 2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();

    let final_snap = persistence
        .snapshots
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(final_snap.object_count, 4);
    let verify_doc = Doc::new();
    let decoded = Update::decode_v2(&final_snap.data).unwrap();
    verify_doc.transact_mut().apply_update(decoded).unwrap();
    let txn = verify_doc.transact();
    assert_eq!(txn.get_map("objects").unwrap().len(&txn), 4);
}

#[tokio::test]
async fn shutdown_all_flushes_dirty_rooms_and_notifies_peers() {
    let board_id = BoardId::new_v7();
    let persistence = Arc::new(RecordingPersistence::new(board_id));
    let cfg = RoomConfig {
        flush_interval: Duration::from_secs(60),
        flush_threshold_bytes: 1024 * 1024,
        shutdown_flush_timeout: Duration::from_secs(2),
        ..RoomConfig::default()
    };
    let registry = RoomRegistry::with_persistence(cfg.clone(), Arc::clone(&persistence) as _);

    let mut sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "ShutdownUser".to_owned(),
                role: Role::Editor,
            },
        )
        .await
        .unwrap();
    let _ = sub.reliable_rx.recv().await.unwrap(); // SYNC_STEP1

    let f = Frame::Update(make_object_insert_v1("shut_obj"));
    let raw = f.encode(cfg.max_frame_bytes).unwrap();
    sub.room
        .send(inkroom_realtime::room::RoomCommand::InboundFrame {
            conn_id: sub.conn_id,
            frame: f,
            raw,
        })
        .await
        .unwrap();
    for _ in 0..5 {
        tokio::task::yield_now().await;
    }

    registry.shutdown_all().await;
    assert_eq!(registry.active_rooms_count(), 0);
    let snaps = persistence.snapshots.lock().unwrap().clone();
    assert_eq!(snaps.len(), 1);
    assert_eq!(snaps[0].object_count, 1);

    let ctrl_bytes = sub.reliable_rx.recv().await.unwrap();
    let Frame::Control(ctrl) = Frame::decode(&ctrl_bytes, cfg.max_frame_bytes).unwrap() else {
        panic!("expected CONTROL server_restarting");
    };
    assert_eq!(
        ctrl.code,
        inkroom_realtime::protocol::ControlCode::ServerRestarting
    );
}

#[tokio::test]
async fn pre_apply_byte_cap_rejects_and_disconnects_offender_4413() {
    use inkroom_core::plans::PlanTier;

    let mut limits = PlanTier::Free.limits();
    limits.max_doc_bytes = 60;

    let cfg = RoomConfig {
        default_plan_limits: Some(limits),
        ..RoomConfig::default()
    };
    let registry = RoomRegistry::new(cfg.clone());
    let board_id = BoardId::new_v7();

    let offender_sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Offender".to_owned(),
                role: Role::Editor,
            },
        )
        .await
        .unwrap();
    let bystander_sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Bystander".to_owned(),
                role: Role::Editor,
            },
        )
        .await
        .unwrap();

    let (sink_o, stream_o, in_o, mut out_o) = memory_ws_pair();
    let conn_o = tokio::spawn(run_connection(sink_o, stream_o, offender_sub, cfg.clone()));

    let (sink_b, stream_b, in_b, mut out_b) = memory_ws_pair();
    let conn_b = tokio::spawn(run_connection(sink_b, stream_b, bystander_sub, cfg.clone()));

    // Drain initial SYNC_STEP1 / PresenceBatch on bystander and offender.
    let _ = out_o.recv().await.unwrap();
    let _ = out_b.recv().await.unwrap();

    // Send a large update (> 60 bytes) -> rejected pre-apply with CONTROL limit_reached + 4413.
    let big_update = make_object_insert_v1(&"x".repeat(80));
    assert!(big_update.len() > 60);
    let raw_big = Frame::Update(big_update)
        .encode(cfg.max_frame_bytes)
        .unwrap();
    in_o.send(WsMessage::Binary(raw_big)).await.unwrap();

    let mut saw_limit_reached = false;
    let mut close_code = None;
    while let Some(msg) = out_o.recv().await {
        match msg {
            WsMessage::Binary(bytes) => {
                if let Frame::Control(ctrl) = Frame::decode(&bytes, cfg.max_frame_bytes).unwrap()
                    && ctrl.code == inkroom_realtime::protocol::ControlCode::LimitReached
                {
                    saw_limit_reached = true;
                }
            }
            WsMessage::Close(Some((code, _))) => {
                close_code = Some(code);
                break;
            }
            _ => {}
        }
    }
    assert!(saw_limit_reached);
    assert_eq!(close_code, Some(4413));
    assert_eq!(conn_o.await.unwrap(), CloseReason::TooLarge);

    // Bystander never received the rejected update.
    tokio::time::sleep(Duration::from_millis(30)).await;
    while let Ok(msg) = out_b.try_recv() {
        if let WsMessage::Binary(bytes) = msg {
            assert!(
                !matches!(
                    Frame::decode(&bytes, cfg.max_frame_bytes).unwrap(),
                    Frame::Update(_)
                ),
                "oversized update must not be fanned out"
            );
        }
    }

    in_b.send(WsMessage::Close(None)).await.unwrap();
    assert_eq!(conn_b.await.unwrap(), CloseReason::Normal);
}

#[tokio::test]
async fn post_apply_object_cap_disconnects_offender_and_locks_room_read_only() {
    use inkroom_core::plans::PlanTier;

    let mut limits = PlanTier::Free.limits();
    limits.max_objects_per_board = Some(2);

    let cfg = RoomConfig {
        default_plan_limits: Some(limits),
        ..RoomConfig::default()
    };
    let registry = RoomRegistry::new(cfg.clone());
    let board_id = BoardId::new_v7();

    let offender_sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Offender".to_owned(),
                role: Role::Editor,
            },
        )
        .await
        .unwrap();
    let peer_sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "Peer".to_owned(),
                role: Role::Editor,
            },
        )
        .await
        .unwrap();

    let (sink_o, stream_o, in_o, mut out_o) = memory_ws_pair();
    let conn_o = tokio::spawn(run_connection(sink_o, stream_o, offender_sub, cfg.clone()));

    let (sink_p, stream_p, in_p, mut out_p) = memory_ws_pair();
    let conn_p = tokio::spawn(run_connection(sink_p, stream_p, peer_sub, cfg.clone()));

    let _ = out_o.recv().await.unwrap();
    let _ = out_p.recv().await.unwrap();

    // Insert 2 objects (within cap) -> succeeds.
    for key in ["o1", "o2"] {
        let raw = Frame::Update(make_object_insert_v1(key))
            .encode(cfg.max_frame_bytes)
            .unwrap();
        in_o.send(WsMessage::Binary(raw)).await.unwrap();
    }

    // 3rd object crosses cap (3 > 2) -> offender gets CONTROL limit_reached + 4413, room turns read-only.
    let raw3 = Frame::Update(make_object_insert_v1("o3"))
        .encode(cfg.max_frame_bytes)
        .unwrap();
    in_o.send(WsMessage::Binary(raw3)).await.unwrap();

    let mut offender_saw_limit = false;
    let mut offender_close_code = None;
    while let Some(msg) = out_o.recv().await {
        match msg {
            WsMessage::Binary(bytes) => {
                if let Frame::Control(ctrl) = Frame::decode(&bytes, cfg.max_frame_bytes).unwrap()
                    && ctrl.code == inkroom_realtime::protocol::ControlCode::LimitReached
                {
                    offender_saw_limit = true;
                }
            }
            WsMessage::Close(Some((code, _))) => {
                offender_close_code = Some(code);
                break;
            }
            _ => {}
        }
    }
    assert!(offender_saw_limit);
    assert_eq!(offender_close_code, Some(4413));
    assert_eq!(conn_o.await.unwrap(), CloseReason::TooLarge);

    // Peer tries to insert a 4th object -> rejected with CONTROL limit_reached (room read-only).
    let raw4 = Frame::Update(make_object_insert_v1("o4"))
        .encode(cfg.max_frame_bytes)
        .unwrap();
    in_p.send(WsMessage::Binary(raw4)).await.unwrap();

    let peer_saw_limit = tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(msg) = out_p.recv().await {
            if let WsMessage::Binary(bytes) = msg
                && let Frame::Control(ctrl) = Frame::decode(&bytes, cfg.max_frame_bytes).unwrap()
                && ctrl.code == inkroom_realtime::protocol::ControlCode::LimitReached
            {
                return true;
            }
        }
        false
    })
    .await
    .unwrap();
    assert!(peer_saw_limit);

    in_p.send(WsMessage::Close(None)).await.unwrap();
    assert_eq!(conn_p.await.unwrap(), CloseReason::Normal);
}

#[tokio::test]
async fn compaction_triggers_on_tail_bytes_threshold() {
    let board_id = BoardId::new_v7();
    let persistence = Arc::new(RecordingPersistence::new(board_id));
    let cfg = RoomConfig {
        flush_interval: Duration::from_millis(20),
        flush_threshold_bytes: 1,
        compaction_tail_rows: 1000,
        compaction_tail_bytes: 40,
        ..RoomConfig::default()
    };
    let registry = RoomRegistry::with_persistence(cfg.clone(), Arc::clone(&persistence) as _);

    let sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "ByteCompactor".to_owned(),
                role: Role::Editor,
            },
        )
        .await
        .unwrap();

    let big_update = make_object_insert_v1(&"byte_compaction_key_1234567890".repeat(3));
    let frame = Frame::Update(big_update);
    let raw = frame.encode(cfg.max_frame_bytes).unwrap();
    sub.room
        .send(inkroom_realtime::room::RoomCommand::InboundFrame {
            conn_id: sub.conn_id,
            frame,
            raw,
        })
        .await
        .unwrap();

    tokio::time::timeout(Duration::from_secs(2), async {
        while persistence.snapshots.lock().unwrap().is_empty() {
            persistence.snapshot_notify.notified().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(persistence.snapshots.lock().unwrap()[0].object_count, 1);
}

async fn join_peer_with_ws(
    registry: &Arc<RoomRegistry>,
    board_id: BoardId,
    user_id: UserId,
    name: &str,
    role: Role,
    cfg: &RoomConfig,
) -> (
    u32,
    mpsc::Sender<WsMessage>,
    mpsc::Receiver<WsMessage>,
    tokio::task::JoinHandle<CloseReason>,
) {
    let sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id,
                display_name: name.to_owned(),
                role,
            },
        )
        .await
        .unwrap();
    let conn_id = sub.conn_id;
    let (sink, stream, in_tx, out_rx) = memory_ws_pair();
    let task = tokio::spawn(run_connection(sink, stream, sub, cfg.clone()));
    (conn_id, in_tx, out_rx, task)
}

async fn recv_presence_until<F>(
    out_rx: &mut mpsc::Receiver<WsMessage>,
    max_frame_bytes: usize,
    mut predicate: F,
) -> bool
where
    F: FnMut(&inkroom_realtime::protocol::PresenceBatch) -> bool,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Some(WsMessage::Binary(bytes))) =
            tokio::time::timeout(Duration::from_millis(300), out_rx.recv()).await
            && let Ok(Frame::PresenceBatch(batch)) = Frame::decode(&bytes, max_frame_bytes)
            && predicate(&batch)
        {
            return true;
        }
    }
    false
}

#[tokio::test]
async fn presence_coalesces_20hz_broadcasts_join_cursor_selection_leave_and_never_persists() {
    use inkroom_realtime::presence::presence_color_for_user;

    let board_id = BoardId::new_v7();
    let persistence = Arc::new(RecordingPersistence::new(board_id));
    let cfg = RoomConfig {
        presence_tick: Duration::from_millis(25),
        flush_interval: Duration::from_millis(40),
        ..RoomConfig::default()
    };
    let registry = RoomRegistry::with_persistence(cfg.clone(), Arc::clone(&persistence) as _);

    let alice_id = UserId::new_v7();
    let bob_id = UserId::new_v7();
    let carol_id = UserId::new_v7();

    let (alice_conn, in_a, mut out_a, conn_a) =
        join_peer_with_ws(&registry, board_id, alice_id, "Alice", Role::Editor, &cfg).await;
    let (bob_conn, in_b, mut out_b, conn_b) =
        join_peer_with_ws(&registry, board_id, bob_id, "Bob", Role::Viewer, &cfg).await;

    // Alice sends 5 rapid cursor updates in one tick; only the latest should reach Bob.
    for seq in 1_u16..=5 {
        let frame = Frame::PresenceLocal(PresenceLocal {
            client_seq: u64::from(seq),
            x: f32::from(seq) * 10.0,
            y: f32::from(seq) * 20.0,
            tool: 2,
            selection_hash: if seq == 5 { 0xdead_beef } else { 1 },
        })
        .encode(cfg.max_frame_bytes)
        .unwrap();
        in_a.send(WsMessage::Binary(frame)).await.unwrap();
    }

    let mut saw_join = false;
    let mut saw_cursor = false;
    assert!(
        recv_presence_until(&mut out_b, cfg.max_frame_bytes, |batch| {
            for j in &batch.joins {
                assert_ne!(j.conn_id, bob_conn);
                if j.conn_id == alice_conn {
                    assert_eq!(j.user_id, alice_id);
                    assert_eq!(j.name, "Alice");
                    assert_eq!(j.color, presence_color_for_user(alice_id));
                    saw_join = true;
                }
            }
            for c in &batch.cursors {
                assert_ne!(c.conn_id, bob_conn);
                if c.conn_id == alice_conn && (c.x - 50.0).abs() < f32::EPSILON {
                    assert!((c.y - 100.0).abs() < f32::EPSILON);
                    assert_eq!(c.tool, 2);
                    assert_eq!(c.selection_hash, 0xdead_beef);
                    saw_cursor = true;
                }
            }
            saw_join && saw_cursor
        })
        .await
    );

    // Carol joins later -> receives initial presence snapshot containing Alice and Bob.
    let (_carol_conn, in_c, mut out_c, conn_c) =
        join_peer_with_ws(&registry, board_id, carol_id, "Carol", Role::Editor, &cfg).await;

    let (mut snap_a, mut snap_b, mut snap_cursor) = (false, false, false);
    assert!(
        recv_presence_until(&mut out_c, cfg.max_frame_bytes, |batch| {
            snap_a |= batch.joins.iter().any(|j| j.conn_id == alice_conn);
            snap_b |= batch.joins.iter().any(|j| j.conn_id == bob_conn);
            snap_cursor |= batch
                .cursors
                .iter()
                .any(|c| c.conn_id == alice_conn && (c.x - 50.0).abs() < f32::EPSILON);
            snap_a && snap_b && snap_cursor
        })
        .await
    );

    // Bob disconnects -> Alice receives leave event for bob_conn.
    in_b.send(WsMessage::Close(None)).await.unwrap();
    assert_eq!(conn_b.await.unwrap(), CloseReason::Normal);

    assert!(
        recv_presence_until(&mut out_a, cfg.max_frame_bytes, |batch| {
            batch.leaves.contains(&bob_conn)
        })
        .await
    );

    // Presence activity must never trigger persistence writes.
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(persistence.appended.lock().unwrap().is_empty());
    assert!(persistence.snapshots.lock().unwrap().is_empty());

    in_a.send(WsMessage::Close(None)).await.unwrap();
    in_c.send(WsMessage::Close(None)).await.unwrap();
    assert_eq!(conn_a.await.unwrap(), CloseReason::Normal);
    assert_eq!(conn_c.await.unwrap(), CloseReason::Normal);
}

#[tokio::test]
async fn presence_lossy_queue_drops_under_load_without_affecting_doc_updates() {
    let cfg = RoomConfig {
        presence_tick: Duration::from_millis(5),
        lossy_queue_cap: 4,
        reliable_queue_cap: 64,
        ..RoomConfig::default()
    };
    let registry = RoomRegistry::new(cfg.clone());
    let board_id = BoardId::new_v7();

    let (_alice, in_a, _out_a, conn_a) = join_peer_with_ws(
        &registry,
        board_id,
        UserId::new_v7(),
        "Alice",
        Role::Editor,
        &cfg,
    )
    .await;
    let (_fast, in_f, mut out_f, conn_f) = join_peer_with_ws(
        &registry,
        board_id,
        UserId::new_v7(),
        "Fast",
        Role::Editor,
        &cfg,
    )
    .await;

    // Slow-lossy subscriber leaves its lossy queue undrained while receiving all reliable updates.
    let mut lagging_sub = registry
        .join(
            board_id,
            PeerIdentity {
                user_id: UserId::new_v7(),
                display_name: "LaggingLossy".to_owned(),
                role: Role::Viewer,
            },
        )
        .await
        .unwrap();
    let _ = out_f.recv().await.unwrap();

    for round in 1_u16..=25 {
        let p_frame = Frame::PresenceLocal(PresenceLocal {
            client_seq: u64::from(round),
            x: f32::from(round),
            y: f32::from(round * 2),
            tool: 1,
            selection_hash: 0,
        })
        .encode(cfg.max_frame_bytes)
        .unwrap();
        in_a.send(WsMessage::Binary(p_frame)).await.unwrap();

        if round <= 10 {
            let upd = make_object_insert_v1(&format!("obj-{round}"));
            let raw = encode_raw_yjs_frame(FrameType::Update, &upd);
            in_a.send(WsMessage::Binary(raw)).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(8)).await;
    }

    let mut fast_updates = 0_usize;
    let fast_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while fast_updates < 10 && tokio::time::Instant::now() < fast_deadline {
        if let Ok(Some(WsMessage::Binary(bytes))) =
            tokio::time::timeout(Duration::from_millis(300), out_f.recv()).await
            && matches!(
                Frame::decode(&bytes, cfg.max_frame_bytes),
                Ok(Frame::Update(_))
            )
        {
            fast_updates += 1;
        }
    }
    assert_eq!(fast_updates, 10);

    // Lossy overflow never disconnects a peer and caps queued presence frames at 4.
    assert!(
        tokio::time::timeout(Duration::from_millis(20), lagging_sub.disconnect.wait())
            .await
            .is_err()
    );
    lagging_sub.lossy_queue.close();
    let mut lossy_count = 0_usize;
    while lagging_sub.lossy_queue.pop().await.is_some() {
        lossy_count += 1;
    }
    assert!(lossy_count <= 4);

    let mut lagging_updates = 0_usize;
    while let Ok(frame_bytes) = lagging_sub.reliable_rx.try_recv() {
        if matches!(
            Frame::decode(&frame_bytes, cfg.max_frame_bytes),
            Ok(Frame::Update(_))
        ) {
            lagging_updates += 1;
        }
    }
    assert_eq!(lagging_updates, 10);

    in_a.send(WsMessage::Close(None)).await.unwrap();
    in_f.send(WsMessage::Close(None)).await.unwrap();
    assert_eq!(conn_a.await.unwrap(), CloseReason::Normal);
    assert_eq!(conn_f.await.unwrap(), CloseReason::Normal);
}

async fn recv_control_code(
    out_rx: &mut mpsc::Receiver<WsMessage>,
    max_frame_bytes: usize,
    expected: ControlCode,
) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Some(WsMessage::Binary(bytes))) =
            tokio::time::timeout(Duration::from_millis(200), out_rx.recv()).await
            && let Ok(Frame::Control(ctrl)) = Frame::decode(&bytes, max_frame_bytes)
            && ctrl.code == expected
        {
            return true;
        }
    }
    false
}

#[tokio::test]
async fn member_changed_downgrades_editor_to_viewer_and_revokes_with_4403() {
    let cfg = RoomConfig::default();
    let registry = RoomRegistry::new(cfg.clone());
    let board_id = BoardId::new_v7();
    let owner_id = UserId::new_v7();
    let bob_id = UserId::new_v7();

    let (_owner_conn, in_owner, mut out_owner, conn_owner) =
        join_peer_with_ws(&registry, board_id, owner_id, "Owner", Role::Owner, &cfg).await;
    let (_bob_conn, in_bob, mut out_bob, conn_bob) =
        join_peer_with_ws(&registry, board_id, bob_id, "Bob", Role::Editor, &cfg).await;

    let _ = out_owner.recv().await.unwrap();
    let _ = out_bob.recv().await.unwrap();

    // 1. Downgrade Bob from Editor -> Viewer.
    registry
        .member_changed(board_id, bob_id, Some(Role::Viewer))
        .await;
    assert!(recv_control_code(&mut out_bob, cfg.max_frame_bytes, ControlCode::RoleChanged).await);

    // Bob's subsequent UPDATE is dropped and answered with CONTROL read_only.
    let update = make_object_insert_v1("after-downgrade");
    in_bob
        .send(WsMessage::Binary(encode_raw_yjs_frame(
            FrameType::Update,
            &update,
        )))
        .await
        .unwrap();
    assert!(recv_control_code(&mut out_bob, cfg.max_frame_bytes, ControlCode::ReadOnly).await);
    while let Ok(Some(WsMessage::Binary(bytes))) =
        tokio::time::timeout(Duration::from_millis(80), out_owner.recv()).await
    {
        assert!(
            !matches!(
                Frame::decode(&bytes, cfg.max_frame_bytes),
                Ok(Frame::Update(_))
            ),
            "downgraded viewer update must not fan out to owner"
        );
    }

    // 2. Upgrade Bob back to Editor -> UPDATE now succeeds and fans out to Owner.
    registry
        .member_changed(board_id, bob_id, Some(Role::Editor))
        .await;
    assert!(recv_control_code(&mut out_bob, cfg.max_frame_bytes, ControlCode::RoleChanged).await);

    let allowed_update = make_object_insert_v1("after-upgrade");
    in_bob
        .send(WsMessage::Binary(encode_raw_yjs_frame(
            FrameType::Update,
            &allowed_update,
        )))
        .await
        .unwrap();

    let mut owner_received = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while !owner_received && tokio::time::Instant::now() < deadline {
        if let Ok(Some(WsMessage::Binary(bytes))) =
            tokio::time::timeout(Duration::from_millis(200), out_owner.recv()).await
            && matches!(
                Frame::decode(&bytes, cfg.max_frame_bytes),
                Ok(Frame::Update(_))
            )
        {
            owner_received = true;
        }
    }
    assert!(owner_received);

    // 3. Revoke Bob's access -> closes immediately with ForbiddenOrRevoked (4403).
    registry.member_changed(board_id, bob_id, None).await;
    let bob_close = tokio::time::timeout(Duration::from_secs(2), conn_bob)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(bob_close, CloseReason::ForbiddenOrRevoked);

    in_owner.send(WsMessage::Close(None)).await.unwrap();
    assert_eq!(conn_owner.await.unwrap(), CloseReason::Normal);
}
