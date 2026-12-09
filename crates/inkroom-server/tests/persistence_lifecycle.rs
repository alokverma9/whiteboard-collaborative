//! Phase 09 end-to-end persistence, restart, compaction, idle eviction, and cap tests (`P09-07`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use inkroom_core::ids::BoardId;
use inkroom_realtime::{
    presence::PRESENCE_COLORS,
    protocol::{
        ControlCode, Frame, FrameType, PresenceLocal, decode_yjs_state_vector, decode_yjs_update,
        encode_raw_yjs_frame,
    },
    room::{RoomConfig, RoomRegistry},
};
use inkroom_server::{
    http::{AppState, build_router_with_state},
    persistence::ServerRoomPersistence,
    server::serve_routers_with_listeners,
    telemetry::{init_prometheus, metrics_router},
};
use inkroom_store::{BlobStore, PgPool};
use metrics_exporter_prometheus::PrometheusHandle;
use serde_json::json;
use tokio::net::TcpListener;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message as WsMsg, client::IntoClientRequest},
};
use tokio_util::sync::CancellationToken;
use yrs::{Doc, Map, ReadTxn, StateVector, Transact, WriteTxn, updates::encoder::Encode};

use support::{KEY_1_ID, TEST_AZP, TestAuthHarness, TestJwtClaims, mint_rs256_token};

type WsConn =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

fn metrics_handle() -> PrometheusHandle {
    static HANDLE: OnceLock<PrometheusHandle> = OnceLock::new();
    HANDLE
        .get_or_init(|| init_prometheus().expect("prometheus recorder installs"))
        .clone()
}

async fn test_serial_guard() -> tokio::sync::MutexGuard<'static, ()> {
    static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    SERIAL.lock().await
}

fn token_for(clerk_sub: &str, display_name: &str) -> String {
    let mut claims = TestJwtClaims::valid(clerk_sub);
    claims.name = Some(display_name.to_owned());
    mint_rs256_token(Some(KEY_1_ID), &claims)
}

struct TempBlobDir(PathBuf);

impl TempBlobDir {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "inkroom-p09-{label}-{}-{}",
            std::process::id(),
            uuid::Uuid::now_v7()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn url(&self) -> String {
        format!("file://{}", self.0.display())
    }
}

impl Drop for TempBlobDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct PersistedServer {
    http_addr: SocketAddr,
    metrics_addr: SocketAddr,
    rooms: Arc<RoomRegistry>,
    shutdown: CancellationToken,
    join_handle: tokio::task::JoinHandle<()>,
    _harness: TestAuthHarness,
    http_client: reqwest::Client,
}

impl PersistedServer {
    async fn start(pool: PgPool, blob_url: &str, room_cfg: RoomConfig) -> Self {
        let harness = TestAuthHarness::start().await;
        let mut cfg = harness.config.clone();
        cfg.blob_store_url = blob_url.to_owned();
        cfg.ws_max_message_bytes = room_cfg.max_frame_bytes;
        cfg.room_idle_secs = room_cfg.idle_timeout.as_secs().max(10);
        cfg.max_connections_per_room = room_cfg.max_connections_per_room;

        let blob_store = BlobStore::from_url(blob_url).unwrap();
        let persistence = Arc::new(ServerRoomPersistence::new(pool.clone(), blob_store.clone()));
        let rooms = RoomRegistry::with_persistence(room_cfg, persistence);

        let state = AppState::with_pool_and_config(pool, &cfg)
            .with_auth(harness.validator())
            .with_blob_store(blob_store)
            .with_rooms(Arc::clone(&rooms))
            .with_allowed_origins(vec![TEST_AZP.to_owned()]);

        let app = build_router_with_state(&cfg, state);
        let metrics_app = metrics_router(metrics_handle());

        let http_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let http_addr = http_listener.local_addr().unwrap();
        let metrics_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let metrics_addr = metrics_listener.local_addr().unwrap();

        let shutdown = CancellationToken::new();
        let task_shutdown = shutdown.clone();
        let join_handle = tokio::spawn(async move {
            serve_routers_with_listeners(
                &cfg,
                http_listener,
                app,
                metrics_listener,
                metrics_app,
                task_shutdown,
                None,
            )
            .await
            .unwrap();
        });

        Self {
            http_addr,
            metrics_addr,
            rooms,
            shutdown,
            join_handle,
            _harness: harness,
            http_client: reqwest::Client::new(),
        }
    }

    fn base_http(&self) -> String {
        format!("http://{}", self.http_addr)
    }

    async fn create_board(&self, jwt: &str, title: &str) -> BoardId {
        let res = self
            .http_client
            .post(format!("{}/api/v1/boards", self.base_http()))
            .bearer_auth(jwt)
            .json(&json!({ "title": title }))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), reqwest::StatusCode::CREATED);
        let body: serde_json::Value = res.json().await.unwrap();
        body["id"].as_str().unwrap().parse().unwrap()
    }

    async fn invite_editor(&self, owner_jwt: &str, board_id: BoardId, guest_jwt: &str) {
        let me = self
            .http_client
            .get(format!("{}/api/v1/me", self.base_http()))
            .bearer_auth(guest_jwt)
            .send()
            .await
            .unwrap();
        assert_eq!(me.status(), reqwest::StatusCode::OK);
        let guest_id: String = me.json::<serde_json::Value>().await.unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();

        let put = self
            .http_client
            .put(format!(
                "{}/api/v1/boards/{board_id}/members/{guest_id}",
                self.base_http()
            ))
            .bearer_auth(owner_jwt)
            .json(&json!({ "role": "editor" }))
            .send()
            .await
            .unwrap();
        assert_eq!(put.status(), reqwest::StatusCode::OK);
    }

    async fn connect_ws(&self, jwt: &str, board_id: BoardId) -> WsConn {
        let ticket_res = self
            .http_client
            .post(format!(
                "{}/api/v1/boards/{board_id}/ws-ticket",
                self.base_http()
            ))
            .bearer_auth(jwt)
            .header("Origin", TEST_AZP)
            .send()
            .await
            .unwrap();
        assert_eq!(ticket_res.status(), reqwest::StatusCode::OK);
        let ticket = ticket_res.json::<serde_json::Value>().await.unwrap()["ticket"]
            .as_str()
            .unwrap()
            .to_owned();

        let url = format!(
            "ws://{}/ws/boards/{board_id}?ticket={ticket}",
            self.http_addr
        );
        let mut req = url.into_client_request().unwrap();
        req.headers_mut()
            .insert("Origin", TEST_AZP.parse().unwrap());
        let (ws, _) = connect_async(req).await.unwrap();
        ws
    }

    async fn scrape_metrics(&self) -> String {
        reqwest::get(format!("http://{}/metrics", self.metrics_addr))
            .await
            .unwrap()
            .text()
            .await
            .unwrap()
    }

    async fn graceful_shutdown(self) {
        self.rooms.shutdown_all().await;
        self.shutdown.cancel();
        let _ = self.join_handle.await;
    }

    async fn kill9_abort(self, board_id: BoardId) {
        // Simulate SIGKILL: abort server task and terminate room actor without flushing.
        self.join_handle.abort();
        self.rooms
            .close_room(
                board_id,
                inkroom_realtime::queues::CloseReason::ServiceRestart,
            )
            .await;
        while self.rooms.active_rooms_count() > 0 {
            tokio::task::yield_now().await;
        }
    }
}

async fn sync_with_server(ws: &mut WsConn, doc: &Doc, max_frame_bytes: usize) {
    let decode_cap = max_frame_bytes.max(32 * 1024 * 1024);
    let local_sv = doc.transact().state_vector().encode_v1();
    let step1 = Frame::SyncStep1(Bytes::from(local_sv))
        .encode(max_frame_bytes)
        .unwrap();
    ws.send(WsMsg::Binary(step1)).await.unwrap();

    let mut saw_server_step1 = false;
    let mut saw_server_step2 = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);

    while !(saw_server_step1 && saw_server_step2) {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out waiting for y-sync handshake"
        );
        let Some(Ok(WsMsg::Binary(bytes))) =
            tokio::time::timeout(remaining, ws.next()).await.unwrap()
        else {
            continue;
        };
        match Frame::decode(&bytes, decode_cap).unwrap() {
            Frame::SyncStep1(remote_sv_bytes) => {
                let remote_sv = decode_yjs_state_vector(&remote_sv_bytes).unwrap();
                let diff = doc.transact().encode_state_as_update_v1(&remote_sv);
                let step2 = Frame::SyncStep2(Bytes::from(diff))
                    .encode(max_frame_bytes)
                    .unwrap();
                ws.send(WsMsg::Binary(step2)).await.unwrap();
                saw_server_step1 = true;
            }
            Frame::SyncStep2(diff_bytes) => {
                let update = decode_yjs_update(&diff_bytes).unwrap();
                doc.transact_mut().apply_update(update).unwrap();
                saw_server_step2 = true;
            }
            Frame::Update(upd) => {
                let update = decode_yjs_update(&upd).unwrap();
                doc.transact_mut().apply_update(update).unwrap();
            }
            _ => {}
        }
    }
}

fn insert_object_on_doc(doc: &Doc, key: &str, value: &str) -> Bytes {
    let sv_before = doc.transact().state_vector();
    {
        let mut txn = doc.transact_mut();
        let objects = txn.get_or_insert_map("objects");
        objects.insert(&mut txn, key, value);
    }
    Bytes::from(doc.transact().encode_state_as_update_v1(&sv_before))
}

fn doc_object_keys(doc: &Doc) -> Vec<String> {
    let txn = doc.transact();
    let Some(objects) = txn.get_map("objects") else {
        return Vec::new();
    };
    let mut keys: Vec<String> = objects.iter(&txn).map(|(k, _)| k.to_owned()).collect();
    keys.sort();
    keys
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn graceful_shutdown_and_kill9_restart_preserve_state_and_remerge_clients(pool: PgPool) {
    let _guard = test_serial_guard().await;
    let blob_dir = TempBlobDir::new("restart");
    let alice_jwt = token_for("clerk_p09_alice", "Alice");
    let bob_jwt = token_for("clerk_p09_bob", "Bob");
    let carol_jwt = token_for("clerk_p09_carol", "Carol");

    let cfg = RoomConfig {
        flush_interval: Duration::from_millis(80),
        flush_threshold_bytes: 64 * 1024,
        ..RoomConfig::default()
    };

    // 1. Server 1: Alice inserts o1..o3, then server shuts down gracefully (flushes snapshot).
    let srv1 = PersistedServer::start(pool.clone(), &blob_dir.url(), cfg.clone()).await;
    let board_id = srv1.create_board(&alice_jwt, "Survives Restart").await;
    srv1.invite_editor(&alice_jwt, board_id, &bob_jwt).await;
    srv1.invite_editor(&alice_jwt, board_id, &carol_jwt).await;

    let mut ws_alice = srv1.connect_ws(&alice_jwt, board_id).await;
    let alice_doc = Doc::new();
    sync_with_server(&mut ws_alice, &alice_doc, cfg.max_frame_bytes).await;

    for key in ["o1", "o2", "o3"] {
        let upd = insert_object_on_doc(&alice_doc, key, "rect");
        let raw = encode_raw_yjs_frame(FrameType::Update, &upd);
        ws_alice.send(WsMsg::Binary(raw)).await.unwrap();
    }
    // Wait deterministically for the room actor to process all 3 frames via FIFO SyncStep1 round-trip.
    wait_for_server_barrier(&mut ws_alice, cfg.max_frame_bytes).await;
    srv1.graceful_shutdown().await;

    // Verify Alice received CONTROL server_restarting on graceful shutdown.
    let mut saw_restarting = false;
    while let Ok(Some(Ok(msg))) =
        tokio::time::timeout(Duration::from_millis(500), ws_alice.next()).await
    {
        if let WsMsg::Binary(bytes) = msg
            && let Frame::Control(ctrl) = Frame::decode(&bytes, cfg.max_frame_bytes).unwrap()
            && ctrl.code == ControlCode::ServerRestarting
        {
            saw_restarting = true;
            break;
        }
    }
    assert!(saw_restarting);

    // 2. Server 2: Bob joins and receives o1..o3, adds o4 (flushed), then adds o5 right before SIGKILL.
    let srv2 = PersistedServer::start(pool.clone(), &blob_dir.url(), cfg.clone()).await;
    let mut ws_bob = srv2.connect_ws(&bob_jwt, board_id).await;
    let bob_doc = Doc::new();
    sync_with_server(&mut ws_bob, &bob_doc, cfg.max_frame_bytes).await;
    assert_eq!(doc_object_keys(&bob_doc), vec!["o1", "o2", "o3"]);

    let u4 = insert_object_on_doc(&bob_doc, "o4", "ellipse");
    ws_bob
        .send(WsMsg::Binary(encode_raw_yjs_frame(FrameType::Update, &u4)))
        .await
        .unwrap();

    // Wait for o4 flush into board_updates.
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM board_updates WHERE board_id = $1")
                    .bind(board_id.as_uuid())
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            if count >= 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();

    // Unflushed local edit o5 on Bob + offline edit o6 on Alice right as server 2 is aborted (kill -9).
    let _u5 = insert_object_on_doc(&bob_doc, "o5", "text");
    let _u6 = insert_object_on_doc(&alice_doc, "o6", "sticky");
    srv2.kill9_abort(board_id).await;

    // 3. Server 3: Bob and Alice reconnect and re-merge o5 + o6 on top of persisted o1..o4.
    let srv3 = PersistedServer::start(pool.clone(), &blob_dir.url(), cfg.clone()).await;
    let mut ws_bob3 = srv3.connect_ws(&bob_jwt, board_id).await;
    sync_with_server(&mut ws_bob3, &bob_doc, cfg.max_frame_bytes).await;
    wait_for_server_barrier(&mut ws_bob3, cfg.max_frame_bytes).await;

    let mut ws_alice3 = srv3.connect_ws(&alice_jwt, board_id).await;
    sync_with_server(&mut ws_alice3, &alice_doc, cfg.max_frame_bytes).await;
    wait_for_server_barrier(&mut ws_alice3, cfg.max_frame_bytes).await;

    // Verify Carol loads all 6 converged objects (o1..o4 persisted + o5, o6 re-merged).
    let mut ws_carol3 = srv3.connect_ws(&carol_jwt, board_id).await;
    let carol_doc = Doc::new();
    sync_with_server(&mut ws_carol3, &carol_doc, cfg.max_frame_bytes).await;
    assert_eq!(
        doc_object_keys(&carol_doc),
        vec!["o1", "o2", "o3", "o4", "o5", "o6"]
    );

    srv3.graceful_shutdown().await;
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn compaction_and_idle_eviction_roundtrip_and_metrics_return_to_zero(pool: PgPool) {
    let _guard = test_serial_guard().await;
    let blob_dir = TempBlobDir::new("compact");
    let alice_jwt = token_for("clerk_p09_compact_a", "Alice");
    let bob_jwt = token_for("clerk_p09_compact_b", "Bob");

    let cfg = RoomConfig {
        idle_timeout: Duration::from_millis(120),
        flush_interval: Duration::from_millis(20),
        flush_threshold_bytes: 1,
        compaction_tail_rows: 3,
        compaction_tail_bytes: 10 * 1024 * 1024,
        ..RoomConfig::default()
    };

    let srv = PersistedServer::start(pool.clone(), &blob_dir.url(), cfg.clone()).await;
    let board_id = srv.create_board(&alice_jwt, "Compact & Evict").await;
    srv.invite_editor(&alice_jwt, board_id, &bob_jwt).await;

    let mut ws_alice = srv.connect_ws(&alice_jwt, board_id).await;
    let alice_doc = Doc::new();
    sync_with_server(&mut ws_alice, &alice_doc, cfg.max_frame_bytes).await;

    // 4 updates flush as 4 separate tail rows (> 3) -> triggers compaction.
    for i in 1..=4 {
        let upd = insert_object_on_doc(&alice_doc, &format!("k{i}"), "stroke");
        ws_alice
            .send(WsMsg::Binary(encode_raw_yjs_frame(FrameType::Update, &upd)))
            .await
            .unwrap();
        if i < 4 {
            // Wait for each of the first 3 flushes to land in Postgres so updates
            // cannot coalesce into <= 3 rows under CI load.
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let count: i64 = sqlx::query_scalar(
                        "SELECT COUNT(*) FROM board_updates WHERE board_id = $1",
                    )
                    .bind(board_id.as_uuid())
                    .fetch_one(&pool)
                    .await
                    .unwrap();
                    if count >= i {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
        }
    }

    // Wait for compaction to record snapshot_key and prune tail rows.
    let snapshot_key: String = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let row: (Option<String>, i64, i32, i64) = sqlx::query_as(
                "SELECT snapshot_key, snapshot_update_id, object_count, size_bytes FROM boards WHERE id = $1",
            )
            .bind(board_id.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
            if let (Some(key), seq, count, size) = row
                && seq >= 4
                && count == 4
                && size > 0
            {
                break key;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert!(snapshot_key.starts_with(&format!("boards/{board_id}/snapshots/")));
    assert!(blob_dir.0.join(&snapshot_key).is_file());

    let metrics_while_active = srv.scrape_metrics().await;
    for expected in [
        "room_first_join_seconds",
        "persist_flush_seconds",
        "snapshot_bytes",
        "room_compactions_total",
    ] {
        assert!(
            metrics_while_active.contains(expected),
            "missing metric {expected}:\n{metrics_while_active}"
        );
    }

    // Add 5th object and disconnect -> idle eviction writes final snapshot and resets rooms_active to 0.
    let u5 = insert_object_on_doc(&alice_doc, "k5", "rect");
    ws_alice
        .send(WsMsg::Binary(encode_raw_yjs_frame(FrameType::Update, &u5)))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    let _ = ws_alice.close(None).await;

    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let tail_count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM board_updates WHERE board_id = $1")
                    .bind(board_id.as_uuid())
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            let obj_count: i32 =
                sqlx::query_scalar("SELECT object_count FROM boards WHERE id = $1")
                    .bind(board_id.as_uuid())
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            if srv.rooms.active_rooms_count() == 0 && tail_count == 0 && obj_count == 5 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();

    let metrics_idle = srv.scrape_metrics().await;
    assert!(
        metrics_idle.contains("rooms_active 0"),
        "expected rooms_active 0 after idle eviction:\n{metrics_idle}"
    );

    // Bob joins after eviction -> round-trip equality with Alice's 5 objects.
    let mut ws_bob = srv.connect_ws(&bob_jwt, board_id).await;
    let bob_doc = Doc::new();
    sync_with_server(&mut ws_bob, &bob_doc, cfg.max_frame_bytes).await;
    assert_eq!(doc_object_keys(&bob_doc), doc_object_keys(&alice_doc));

    srv.graceful_shutdown().await;
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn server_enforces_byte_and_object_caps_end_to_end(pool: PgPool) {
    let _guard = test_serial_guard().await;
    let blob_dir = TempBlobDir::new("caps");
    let alice_jwt = token_for("clerk_p09_caps_a", "Alice");

    let cfg = RoomConfig::default();
    let srv = PersistedServer::start(pool.clone(), &blob_dir.url(), cfg.clone()).await;

    // 1. Object cap on Free plan (2,000 objects): inserting 2000 succeeds, 2001st disconnects with 4413 + limit_reached.
    let obj_board = srv.create_board(&alice_jwt, "Object Cap Board").await;
    let mut ws_obj = srv.connect_ws(&alice_jwt, obj_board).await;
    let obj_doc = Doc::new();
    sync_with_server(&mut ws_obj, &obj_doc, cfg.max_frame_bytes).await;

    let sv_before = obj_doc.transact().state_vector();
    {
        let mut txn = obj_doc.transact_mut();
        let objects = txn.get_or_insert_map("objects");
        for i in 0..2000 {
            objects.insert(&mut txn, format!("obj_{i}"), "r");
        }
    }
    let batch_2000 = Bytes::from(obj_doc.transact().encode_state_as_update_v1(&sv_before));
    ws_obj
        .send(WsMsg::Binary(encode_raw_yjs_frame(
            FrameType::Update,
            &batch_2000,
        )))
        .await
        .unwrap();

    let u2001 = insert_object_on_doc(&obj_doc, "obj_2000", "r");
    ws_obj
        .send(WsMsg::Binary(encode_raw_yjs_frame(
            FrameType::Update,
            &u2001,
        )))
        .await
        .unwrap();

    let (saw_limit, close_code) =
        read_until_limit_and_close(&mut ws_obj, cfg.max_frame_bytes).await;
    assert!(saw_limit);
    assert_eq!(close_code, Some(4413));

    // Reconnecting loads 2001 objects and receives CONTROL limit_reached on join.
    let mut ws_obj2 = srv.connect_ws(&alice_jwt, obj_board).await;
    let saw_join_limit = tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(Ok(WsMsg::Binary(bytes))) = ws_obj2.next().await {
            if let Frame::Control(ctrl) = Frame::decode(&bytes, cfg.max_frame_bytes).unwrap()
                && ctrl.code == ControlCode::LimitReached
            {
                return true;
            }
        }
        false
    })
    .await
    .unwrap();
    assert!(saw_join_limit);

    // 2. Byte cap on Free plan (2 MiB): 3 x 850 KiB updates trips pre-apply byte cap with 4413 + limit_reached.
    let byte_board = srv.create_board(&alice_jwt, "Byte Cap Board").await;
    let mut ws_byte = srv.connect_ws(&alice_jwt, byte_board).await;
    let byte_doc = Doc::new();
    sync_with_server(&mut ws_byte, &byte_doc, cfg.max_frame_bytes).await;

    let big_val = "a".repeat(850_000);
    for i in 0..3 {
        let upd = insert_object_on_doc(&byte_doc, &format!("big_{i}"), &big_val);
        ws_byte
            .send(WsMsg::Binary(encode_raw_yjs_frame(FrameType::Update, &upd)))
            .await
            .unwrap();
    }

    let (saw_byte_limit, byte_close) =
        read_until_limit_and_close(&mut ws_byte, cfg.max_frame_bytes).await;
    assert!(saw_byte_limit);
    assert_eq!(byte_close, Some(4413));

    // Verify 3rd oversized update was NOT applied to the board.
    let mut ws_verify = srv.connect_ws(&alice_jwt, byte_board).await;
    let verify_doc = Doc::new();
    sync_with_server(&mut ws_verify, &verify_doc, cfg.max_frame_bytes).await;
    assert_eq!(doc_object_keys(&verify_doc), vec!["big_0", "big_1"]);

    let metrics_text = srv.scrape_metrics().await;
    assert!(metrics_text.contains("doc_limit_rejections_total"));

    srv.graceful_shutdown().await;
}

async fn read_until_limit_and_close(
    ws: &mut WsConn,
    max_frame_bytes: usize,
) -> (bool, Option<u16>) {
    let mut saw_limit = false;
    let mut close_code = None;
    let res = tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(msg) = ws.next().await {
            match msg {
                Ok(WsMsg::Binary(bytes)) => {
                    if let Frame::Control(ctrl) = Frame::decode(&bytes, max_frame_bytes).unwrap()
                        && ctrl.code == ControlCode::LimitReached
                    {
                        saw_limit = true;
                    }
                }
                Ok(WsMsg::Close(frame)) => {
                    close_code = frame.map(|f| u16::from(f.code));
                    break;
                }
                Err(_) => break,
                _ => {}
            }
        }
    })
    .await;
    assert!(res.is_ok(), "timed out waiting for limit_reached + close");
    (saw_limit, close_code)
}

async fn wait_for_server_barrier(ws: &mut WsConn, max_frame_bytes: usize) {
    let probe = Frame::SyncStep1(Bytes::from(StateVector::default().encode_v1()))
        .encode(max_frame_bytes)
        .unwrap();
    ws.send(WsMsg::Binary(probe)).await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(Ok(msg)) = ws.next().await {
            if let WsMsg::Binary(bytes) = msg
                && matches!(
                    Frame::decode(&bytes, max_frame_bytes.max(32 * 1024 * 1024)),
                    Ok(Frame::SyncStep2(_))
                )
            {
                return;
            }
        }
        panic!("ws closed before barrier SyncStep2");
    })
    .await
    .unwrap();
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn presence_broadcasts_over_ws_and_leaves_zero_rows_in_db(pool: PgPool) {
    let _guard = test_serial_guard().await;
    let blob_dir = TempBlobDir::new("presence-zero-db");
    let alice_jwt = token_for("clerk_p10_alice", "Alice");
    let bob_jwt = token_for("clerk_p10_bob", "Bob");

    let cfg = RoomConfig {
        presence_tick: Duration::from_millis(25),
        flush_interval: Duration::from_millis(40),
        idle_timeout: Duration::from_millis(80),
        ..RoomConfig::default()
    };

    let srv = PersistedServer::start(pool.clone(), &blob_dir.url(), cfg.clone()).await;
    let board_id = srv
        .create_board(&alice_jwt, "Presence Ephemeral Board")
        .await;
    srv.invite_editor(&alice_jwt, board_id, &bob_jwt).await;

    let mut ws_bob = srv.connect_ws(&bob_jwt, board_id).await;
    sync_with_server(&mut ws_bob, &Doc::new(), cfg.max_frame_bytes).await;

    let mut ws_alice = srv.connect_ws(&alice_jwt, board_id).await;
    sync_with_server(&mut ws_alice, &Doc::new(), cfg.max_frame_bytes).await;

    let local_frame = Frame::PresenceLocal(PresenceLocal {
        client_seq: 1,
        x: 123.5,
        y: 456.25,
        tool: 2,
        selection_hash: 0x1234_5678,
    })
    .encode(cfg.max_frame_bytes)
    .unwrap();
    ws_alice.send(WsMsg::Binary(local_frame)).await.unwrap();

    let mut alice_conn_id = None;
    let mut saw_cursor = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline && (alice_conn_id.is_none() || !saw_cursor) {
        if let Ok(Some(Ok(WsMsg::Binary(bytes)))) =
            tokio::time::timeout(Duration::from_millis(300), ws_bob.next()).await
            && let Ok(Frame::PresenceBatch(batch)) = Frame::decode(&bytes, cfg.max_frame_bytes)
        {
            for j in &batch.joins {
                if j.name == "Alice" {
                    assert!(PRESENCE_COLORS.contains(&j.color.as_str()));
                    alice_conn_id = Some(j.conn_id);
                }
            }
            for c in &batch.cursors {
                if Some(c.conn_id) == alice_conn_id || (c.x - 123.5).abs() < f32::EPSILON {
                    assert!((c.x - 123.5).abs() < f32::EPSILON);
                    assert!((c.y - 456.25).abs() < f32::EPSILON);
                    assert_eq!(c.tool, 2);
                    assert_eq!(c.selection_hash, 0x1234_5678);
                    saw_cursor = true;
                }
            }
        }
    }
    let alice_cid = alice_conn_id.expect("Bob observed Alice join");
    assert!(saw_cursor, "Bob observed Alice cursor");

    let _ = ws_alice.close(None).await;
    let mut saw_leave = false;
    let leave_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < leave_deadline && !saw_leave {
        if let Ok(Some(Ok(WsMsg::Binary(bytes)))) =
            tokio::time::timeout(Duration::from_millis(300), ws_bob.next()).await
            && let Ok(Frame::PresenceBatch(batch)) = Frame::decode(&bytes, cfg.max_frame_bytes)
            && batch.leaves.contains(&alice_cid)
        {
            saw_leave = true;
        }
    }
    assert!(saw_leave, "Bob observed Alice leave");

    let _ = ws_bob.close(None).await;
    srv.graceful_shutdown().await;

    let update_rows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM board_updates WHERE board_id = $1")
            .bind(board_id.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    let snapshot_key: Option<String> =
        sqlx::query_scalar("SELECT snapshot_key FROM boards WHERE id = $1")
            .bind(board_id.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        update_rows, 0,
        "presence must never persist board_updates rows"
    );
    assert!(
        snapshot_key.is_none(),
        "presence must never create board snapshots"
    );
}
