//! Version checkpointing and forward-edit restore convergence tests (`P14-05`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use inkroom_core::{
    board::{Role, VersionKind},
    ids::{BoardId, UserId, VersionId},
    plans::{PlanLimits, PlanTier},
};
use inkroom_realtime::{
    persistence::{
        LoadedRoomState, PersistFuture, RoomPersistence, apply_restore_forward_edit, encode_doc_v2,
    },
    protocol::{ControlCode, Frame, FrameType, encode_raw_yjs_frame},
    room::{PeerIdentity, RoomCommand, RoomConfig, RoomRegistry},
};
use yrs::{
    Doc, GetString, Map, MapPrelim, Out, ReadTxn, StateVector, TextPrelim, Transact, Update,
    WriteTxn, updates::decoder::Decode,
};

#[derive(Debug, Default)]
struct RecordingPersistence {
    plan: Mutex<Option<PlanLimits>>,
    checkpoints: Mutex<Vec<(VersionKind, Option<String>, i32, Bytes)>>,
}

impl RecordingPersistence {
    fn with_plan(plan: PlanTier) -> Self {
        Self {
            plan: Mutex::new(Some(plan.limits())),
            checkpoints: Mutex::new(Vec::new()),
        }
    }

    fn checkpoints_len(&self) -> usize {
        self.checkpoints.lock().unwrap().len()
    }
}

impl RoomPersistence for RecordingPersistence {
    fn load_room(&self, _board_id: BoardId) -> PersistFuture<'_, LoadedRoomState> {
        let plan_limits = self
            .plan
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| PlanTier::Team.limits());
        Box::pin(async move {
            Ok(LoadedRoomState {
                snapshot: None,
                snapshot_update_id: 0,
                tail_updates: Vec::new(),
                plan_limits,
            })
        })
    }

    fn append_updates(
        &self,
        _board_id: BoardId,
        _merged_v2: Bytes,
        _object_count: i32,
    ) -> PersistFuture<'_, i64> {
        Box::pin(async { Ok(1) })
    }

    fn save_snapshot_and_compact(
        &self,
        _board_id: BoardId,
        _snapshot_v2: Bytes,
        _through_update_id: i64,
        _object_count: i32,
        _size_bytes: i64,
    ) -> PersistFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn save_version_checkpoint(
        &self,
        _board_id: BoardId,
        kind: VersionKind,
        label: Option<String>,
        _created_by: Option<UserId>,
        snapshot_v2: Bytes,
        object_count: i32,
    ) -> PersistFuture<'_, VersionId> {
        self.checkpoints
            .lock()
            .unwrap()
            .push((kind, label, object_count, snapshot_v2));
        Box::pin(async { Ok(VersionId::new_v7()) })
    }
}

fn insert_rect(doc: &Doc, id: &str, x: f64, fill: &str) {
    let mut txn = doc.transact_mut();
    let objects = txn.get_or_insert_map("objects");
    let obj = objects.insert(&mut txn, id, MapPrelim::default());
    obj.insert(&mut txn, "type", "rect");
    obj.insert(&mut txn, "x", x);
    obj.insert(&mut txn, "fill", fill);
}

fn insert_text_obj(doc: &Doc, id: &str, content: &str) {
    let mut txn = doc.transact_mut();
    let objects = txn.get_or_insert_map("objects");
    let obj = objects.insert(&mut txn, id, MapPrelim::default());
    obj.insert(&mut txn, "type", "text");
    obj.insert(&mut txn, "text", TextPrelim::new(content));
}

fn snapshot_objects_summary(doc: &Doc) -> Vec<(String, String)> {
    let txn = doc.transact();
    let Some(objects) = txn.get_map("objects") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (id, val) in objects.iter(&txn) {
        if let Out::YMap(map) = val {
            let mut parts = Vec::new();
            for (k, v) in map.iter(&txn) {
                let s = match v {
                    Out::Any(a) => a.to_string(),
                    Out::YText(t) => format!("YText({})", t.get_string(&txn)),
                    _ => "other".to_owned(),
                };
                parts.push((k.to_owned(), s));
            }
            parts.sort();
            out.push((id.to_owned(), format!("{parts:?}")));
        }
    }
    out.sort();
    out
}

#[test]
fn restore_equals_checkpoint_and_converges_with_concurrent_edit() {
    let server_doc = Doc::with_client_id(1);
    insert_rect(&server_doc, "rect-1", 10.0, "#111111");
    insert_text_obj(&server_doc, "text-1", "hello checkpoint");
    let checkpoint_v2 = encode_doc_v2(&server_doc);
    let expected_at_checkpoint = snapshot_objects_summary(&server_doc);

    // Further edits happen after the checkpoint.
    {
        let mut txn = server_doc.transact_mut();
        let objects = txn.get_or_insert_map("objects");
        objects.remove(&mut txn, "rect-1");
    }
    insert_rect(&server_doc, "rect-2", 99.0, "#222222");

    // Client B syncs to the post-checkpoint state before the restore happens.
    let client_b = Doc::with_client_id(2);
    {
        let full_v1 = server_doc
            .transact()
            .encode_state_as_update_v1(&StateVector::default());
        let mut txn = client_b.transact_mut();
        txn.apply_update(Update::decode_v1(&full_v1).unwrap())
            .unwrap();
    }

    // Client B makes a concurrent edit right before receiving the restore update.
    let b_before = client_b.transact().state_vector();
    insert_rect(&client_b, "rect-concurrent", 42.0, "#333333");
    let b_concurrent_v1 = client_b.transact().encode_state_as_update_v1(&b_before);

    // Server applies restore as a forward edit.
    let restore_res = apply_restore_forward_edit(&server_doc, &checkpoint_v2).unwrap();
    assert_eq!(restore_res.pre_object_count, 2);
    assert_eq!(restore_res.new_object_count, 2);
    assert_eq!(
        snapshot_objects_summary(&server_doc),
        expected_at_checkpoint
    );

    // Exchange updates between server and client B.
    {
        let mut txn = client_b.transact_mut();
        txn.apply_update(Update::decode_v1(&restore_res.forward_update_v1).unwrap())
            .unwrap();
    }
    {
        let mut txn = server_doc.transact_mut();
        txn.apply_update(Update::decode_v1(&b_concurrent_v1).unwrap())
            .unwrap();
    }

    assert_eq!(
        snapshot_objects_summary(&server_doc),
        snapshot_objects_summary(&client_b)
    );
}

#[tokio::test]
async fn room_actor_auto_checkpoints_are_plan_gated_and_restore_broadcasts() {
    let team_persistence = Arc::new(RecordingPersistence::with_plan(PlanTier::Team));
    let registry = RoomRegistry::with_persistence(
        RoomConfig {
            checkpoint_interval: Duration::from_millis(40),
            ..RoomConfig::default()
        },
        team_persistence.clone(),
    );

    let board_id = BoardId::new_v7();
    let user_id = UserId::new_v7();
    let mut peer = registry
        .join(
            board_id,
            PeerIdentity {
                user_id,
                role: Role::Owner,
                display_name: "Alice".to_owned(),
            },
        )
        .await
        .unwrap();

    // Send a mutation and wait past checkpoint_interval -> auto checkpoint fires.
    let client_doc = Doc::with_client_id(10);
    insert_rect(&client_doc, "obj-a", 5.0, "#abcdef");
    let v1 = Bytes::from(
        client_doc
            .transact()
            .encode_state_as_update_v1(&StateVector::default()),
    );
    let frame = encode_raw_yjs_frame(FrameType::Update, &v1);
    peer.room
        .send(RoomCommand::InboundFrame {
            conn_id: peer.conn_id,
            frame: Frame::Update(v1),
            raw: frame,
        })
        .await
        .unwrap();

    tokio::time::sleep(Duration::from_millis(90)).await;
    assert!(
        team_persistence.checkpoints_len() >= 1,
        "expected periodic auto checkpoint on Team plan"
    );

    // Capture checkpoint, make another edit, then restore and verify CONTROL version_restored.
    let (cp_v2, cp_count) = registry.capture_snapshot(board_id).await.unwrap();
    assert_eq!(cp_count, 1);

    let sv_before = client_doc.transact().state_vector();
    insert_rect(&client_doc, "obj-b", 15.0, "#123456");
    let v1_b = Bytes::from(client_doc.transact().encode_state_as_update_v1(&sv_before));
    let frame_b = encode_raw_yjs_frame(FrameType::Update, &v1_b);
    peer.room
        .send(RoomCommand::InboundFrame {
            conn_id: peer.conn_id,
            frame: Frame::Update(v1_b),
            raw: frame_b,
        })
        .await
        .unwrap();

    // Drain initial frames before restore.
    while peer.reliable_rx.try_recv().is_ok() {}

    let restore_out = registry
        .restore_version(board_id, cp_v2, "Restored to cp".to_owned())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(restore_out.pre_object_count, 2);
    assert_eq!(restore_out.new_object_count, 1);

    let mut saw_update = false;
    let mut saw_control = false;
    while let Ok(raw) =
        tokio::time::timeout(Duration::from_millis(100), peer.reliable_rx.recv()).await
    {
        let Some(raw_bytes) = raw else { break };
        if let Ok(decoded) = Frame::decode(&raw_bytes, 1024 * 1024) {
            match decoded {
                Frame::Update(_) => saw_update = true,
                Frame::Control(msg) if msg.code == ControlCode::VersionRestored => {
                    saw_control = true;
                }
                _ => {}
            }
        }
        if saw_update && saw_control {
            break;
        }
    }
    assert!(saw_update, "expected forward-edit UPDATE broadcast");
    assert!(saw_control, "expected CONTROL version_restored broadcast");

    // Make one more edit and disconnect last peer -> auto checkpoint on last disconnect.
    let before_leave = team_persistence.checkpoints_len();
    let sv_c = client_doc.transact().state_vector();
    insert_rect(&client_doc, "obj-c", 25.0, "#654321");
    let v1_c = Bytes::from(client_doc.transact().encode_state_as_update_v1(&sv_c));
    let frame_c = encode_raw_yjs_frame(FrameType::Update, &v1_c);
    peer.room
        .send(RoomCommand::InboundFrame {
            conn_id: peer.conn_id,
            frame: Frame::Update(v1_c),
            raw: frame_c,
        })
        .await
        .unwrap();
    peer.room
        .send(RoomCommand::Leave {
            conn_id: peer.conn_id,
        })
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(
        team_persistence.checkpoints_len() > before_leave,
        "expected auto checkpoint on last disconnect"
    );

    // Free plan should never record auto checkpoints.
    let free_persistence = Arc::new(RecordingPersistence::with_plan(PlanTier::Free));
    let free_registry = RoomRegistry::with_persistence(
        RoomConfig {
            checkpoint_interval: Duration::from_millis(20),
            ..RoomConfig::default()
        },
        free_persistence.clone(),
    );
    let free_board = BoardId::new_v7();
    let free_peer = free_registry
        .join(
            free_board,
            PeerIdentity {
                user_id,
                role: Role::Owner,
                display_name: "Alice".to_owned(),
            },
        )
        .await
        .unwrap();
    let free_doc = Doc::new();
    insert_rect(&free_doc, "free-1", 1.0, "#000000");
    let free_v1 = Bytes::from(
        free_doc
            .transact()
            .encode_state_as_update_v1(&StateVector::default()),
    );
    let free_frame = encode_raw_yjs_frame(FrameType::Update, &free_v1);
    free_peer
        .room
        .send(RoomCommand::InboundFrame {
            conn_id: free_peer.conn_id,
            frame: Frame::Update(free_v1),
            raw: free_frame,
        })
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    free_peer
        .room
        .send(RoomCommand::Leave {
            conn_id: free_peer.conn_id,
        })
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert_eq!(free_persistence.checkpoints_len(), 0);
}
