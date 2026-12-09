//! Phase 06 end-to-end WebSocket integration tests over real TCP + `tokio-tungstenite` (`P06-07`, `S-14`..`S-16`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use inkroom_core::ids::{BoardId, UserId};
use inkroom_realtime::{
    protocol::{
        ControlCode, DEFAULT_MAX_FRAME_BYTES, Frame, FrameType, LiveStrokeFlags, LiveStrokeFrame,
        LiveStrokeStyle, StrokeDelta, decode_yjs_state_vector, decode_yjs_update,
        encode_raw_yjs_frame,
    },
    room::{RoomConfig, RoomRegistry},
};
use inkroom_server::{
    http::{AppState, build_router_with_state},
    server::serve_routers_with_listeners,
    telemetry::{init_prometheus, metrics_router},
};
use inkroom_store::PgPool;
use metrics_exporter_prometheus::PrometheusHandle;
use proptest::prelude::*;
use proptest::strategy::ValueTree;
use serde_json::json;
use tokio::net::TcpListener;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message as WsMsg, client::IntoClientRequest, http::StatusCode as WsStatus},
};
use tokio_util::sync::CancellationToken;
use yrs::{
    Doc, Map, MapRef, Options, ReadTxn, StateVector, Transact, block::ClientID,
    updates::encoder::Encode,
};

use support::{KEY_1_ID, TEST_AZP, TestAuthHarness, TestJwtClaims, mint_rs256_token};

type WsConn =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

fn metrics_handle() -> PrometheusHandle {
    static HANDLE: OnceLock<PrometheusHandle> = OnceLock::new();
    HANDLE
        .get_or_init(|| init_prometheus().expect("prometheus recorder installs"))
        .clone()
}

fn token_for(clerk_sub: &str, display_name: &str) -> String {
    let mut claims = TestJwtClaims::valid(clerk_sub);
    claims.name = Some(display_name.to_owned());
    mint_rs256_token(Some(KEY_1_ID), &claims)
}

struct LiveServer {
    http_addr: SocketAddr,
    metrics_addr: SocketAddr,
    shutdown: CancellationToken,
    join_handle: tokio::task::JoinHandle<()>,
    _harness: TestAuthHarness,
    http_client: reqwest::Client,
}

impl LiveServer {
    async fn start(
        pool: PgPool,
        room_cfg: RoomConfig,
        ticket_ttl: Duration,
        max_per_ip: usize,
    ) -> Self {
        let harness = TestAuthHarness::start().await;
        let mut cfg = harness.config.clone();
        cfg.ws_max_message_bytes = room_cfg.max_frame_bytes;
        cfg.max_connections_per_room = room_cfg.max_connections_per_room;
        cfg.max_connections_per_ip = max_per_ip;

        let rooms = RoomRegistry::new(room_cfg);
        let state = AppState::with_pool_and_config(pool, &cfg)
            .with_auth(harness.validator())
            .with_rooms(Arc::clone(&rooms))
            .with_ws_ticket_ttl(ticket_ttl)
            .with_max_connections_per_ip(max_per_ip)
            .with_allowed_origins(vec![
                TEST_AZP.to_owned(),
                "http://127.0.0.1:5173".to_owned(),
            ]);

        let app = build_router_with_state(&cfg, state);
        let metrics_app = metrics_router(metrics_handle());

        let http_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let http_addr = http_listener.local_addr().unwrap();
        let metrics_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let metrics_addr = metrics_listener.local_addr().unwrap();

        let shutdown = CancellationToken::new();
        let server_shutdown = shutdown.clone();
        let rooms_shutdown = Arc::clone(&rooms);
        tokio::spawn(async move {
            server_shutdown.cancelled().await;
            rooms_shutdown.shutdown_all().await;
        });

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
            shutdown,
            join_handle,
            _harness: harness,
            http_client: reqwest::Client::new(),
        }
    }

    fn base_http(&self) -> String {
        format!("http://{}", self.http_addr)
    }

    async fn provision_user(&self, jwt: &str) -> UserId {
        let res = self
            .http_client
            .get(format!("{}/api/v1/me", self.base_http()))
            .bearer_auth(jwt)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), reqwest::StatusCode::OK);
        let body: serde_json::Value = res.json().await.unwrap();
        body["id"].as_str().unwrap().parse().unwrap()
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

    async fn add_member(&self, owner_jwt: &str, board_id: BoardId, user_id: UserId, role: &str) {
        let res = self
            .http_client
            .put(format!(
                "{}/api/v1/boards/{board_id}/members/{user_id}",
                self.base_http()
            ))
            .bearer_auth(owner_jwt)
            .json(&json!({ "role": role }))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), reqwest::StatusCode::OK);
    }

    async fn issue_ticket(&self, jwt: &str, board_id: BoardId, origin: Option<&str>) -> String {
        let mut req = self
            .http_client
            .post(format!(
                "{}/api/v1/boards/{board_id}/ws-ticket",
                self.base_http()
            ))
            .bearer_auth(jwt);
        if let Some(orig) = origin {
            req = req.header("Origin", orig);
        }
        let res = req.send().await.unwrap();
        assert_eq!(res.status(), reqwest::StatusCode::OK);
        let body: serde_json::Value = res.json().await.unwrap();
        body["ticket"].as_str().unwrap().to_owned()
    }

    async fn connect_ws(&self, board_id: BoardId, ticket: &str, origin: Option<&str>) -> WsConn {
        let url = format!(
            "ws://{}/ws/boards/{board_id}?ticket={ticket}",
            self.http_addr
        );
        let mut req = url.into_client_request().unwrap();
        if let Some(orig) = origin {
            req.headers_mut().insert("Origin", orig.parse().unwrap());
        }
        let (ws, _) = connect_async(req).await.expect("ws connect succeeds");
        ws
    }

    async fn expect_close_code(ws: &mut WsConn) -> u16 {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_secs(5), ws.next()).await {
                Ok(Some(Ok(WsMsg::Close(Some(frame))))) => return frame.code.into(),
                Ok(Some(Ok(_))) => {}
                other => panic!("expected close frame, got {other:?}"),
            }
        }
        panic!("timed out waiting for close frame");
    }

    async fn shutdown(self) {
        self.shutdown.cancel();
        let _ = tokio::time::timeout(Duration::from_secs(3), self.join_handle).await;
    }
}

async fn sync_client_step(ws: &mut WsConn, doc: &Doc, max_frame_bytes: usize) {
    // Send our SYNC_STEP1 state vector.
    let sv = doc.transact().state_vector().encode_v1();
    ws.send(WsMsg::Binary(encode_raw_yjs_frame(
        FrameType::SyncStep1,
        &sv,
    )))
    .await
    .unwrap();

    // Wait for server's SYNC_STEP1 and reply with SYNC_STEP2, and apply any SYNC_STEP2 from server.
    let mut saw_step1 = false;
    let mut saw_step2 = false;
    while !saw_step1 || !saw_step2 {
        let msg = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let WsMsg::Binary(raw) = msg {
            match Frame::decode(&raw, max_frame_bytes).unwrap() {
                Frame::SyncStep1(server_sv_bytes) => {
                    let server_sv = decode_yjs_state_vector(&server_sv_bytes).unwrap();
                    let diff = doc.transact().encode_state_as_update_v1(&server_sv);
                    ws.send(WsMsg::Binary(encode_raw_yjs_frame(
                        FrameType::SyncStep2,
                        &diff,
                    )))
                    .await
                    .unwrap();
                    saw_step1 = true;
                }
                Frame::SyncStep2(server_diff) => {
                    let update = decode_yjs_update(&server_diff).unwrap();
                    doc.transact_mut().apply_update(update).unwrap();
                    saw_step2 = true;
                }
                Frame::Update(update_bytes) => {
                    let update = decode_yjs_update(&update_bytes).unwrap();
                    doc.transact_mut().apply_update(update).unwrap();
                }
                _ => {}
            }
        }
    }
}

async fn drain_updates_until_settled(
    ws: &mut WsConn,
    doc: &Doc,
    expected_entries: usize,
    max_frame_bytes: usize,
) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let count = {
            let objects = doc.get_or_insert_map("objects");
            let txn = doc.transact();
            objects.len(&txn) as usize
        };
        if count >= expected_entries {
            // Drain any remaining updates that arrived concurrently for shared keys.
            while let Ok(Some(Ok(msg))) =
                tokio::time::timeout(Duration::from_millis(60), ws.next()).await
            {
                if let WsMsg::Binary(raw) = msg
                    && let Ok(Frame::Update(bytes) | Frame::SyncStep2(bytes)) =
                        Frame::decode(&raw, max_frame_bytes)
                {
                    let update = decode_yjs_update(&bytes).unwrap();
                    doc.transact_mut().apply_update(update).unwrap();
                }
            }
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {expected_entries} objects (got {count})"
        );
        if let Ok(Some(Ok(WsMsg::Binary(raw)))) =
            tokio::time::timeout(Duration::from_millis(250), ws.next()).await
            && let Ok(Frame::Update(bytes) | Frame::SyncStep2(bytes)) =
                Frame::decode(&raw, max_frame_bytes)
        {
            let update = decode_yjs_update(&bytes).unwrap();
            doc.transact_mut().apply_update(update).unwrap();
        }
    }
}

fn snapshot_objects_json(doc: &Doc) -> serde_json::Value {
    use yrs::Any;
    let objects: MapRef = doc.get_or_insert_map("objects");
    let txn = doc.transact();
    let mut map = serde_json::Map::new();
    for (k, v) in objects.iter(&txn) {
        let json_val = match v {
            yrs::Out::YMap(inner) => {
                let mut sorted = std::collections::BTreeMap::new();
                for (ik, iv) in inner.iter(&txn) {
                    sorted.insert(ik.to_owned(), iv.to_string(&txn));
                }
                serde_json::to_value(sorted).unwrap()
            }
            yrs::Out::Any(Any::String(s)) => serde_json::Value::String(s.to_string()),
            other => serde_json::Value::String(other.to_string(&txn)),
        };
        map.insert(k.to_owned(), json_val);
    }
    serde_json::Value::Object(map)
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn three_clients_converge_with_proptest_shuffled_order(pool: PgPool) {
    let server = LiveServer::start(pool, RoomConfig::default(), Duration::from_secs(30), 50).await;
    let alice = token_for("clerk_conv_alice", "Alice");
    let bob = token_for("clerk_conv_bob", "Bob");
    let carol = token_for("clerk_conv_carol", "Carol");

    let bob_id = server.provision_user(&bob).await;
    let carol_id = server.provision_user(&carol).await;

    // Generate 8 shuffled delivery schedules using proptest's deterministic strategy runner.
    let mut runner = proptest::test_runner::TestRunner::default();
    let schedule_strategy = Just(vec![0_usize, 1, 2, 0, 1, 2, 0, 1, 2]).prop_shuffle();

    for trial in 0..8_usize {
        let board_id = server.create_board(&alice, &format!("Conv {trial}")).await;
        server.add_member(&alice, board_id, bob_id, "editor").await;
        server
            .add_member(&alice, board_id, carol_id, "editor")
            .await;

        let t_a = server.issue_ticket(&alice, board_id, Some(TEST_AZP)).await;
        let t_b = server.issue_ticket(&bob, board_id, Some(TEST_AZP)).await;
        let t_c = server.issue_ticket(&carol, board_id, Some(TEST_AZP)).await;

        let mut ws_a = server.connect_ws(board_id, &t_a, Some(TEST_AZP)).await;
        let mut ws_b = server.connect_ws(board_id, &t_b, Some(TEST_AZP)).await;
        let mut ws_c = server.connect_ws(board_id, &t_c, Some(TEST_AZP)).await;

        let doc_a = Doc::with_options(Options {
            client_id: ClientID::new(101 + trial as u64 * 10),
            ..Options::default()
        });
        let doc_b = Doc::with_options(Options {
            client_id: ClientID::new(102 + trial as u64 * 10),
            ..Options::default()
        });
        let doc_c = Doc::with_options(Options {
            client_id: ClientID::new(103 + trial as u64 * 10),
            ..Options::default()
        });

        sync_client_step(&mut ws_a, &doc_a, DEFAULT_MAX_FRAME_BYTES).await;
        sync_client_step(&mut ws_b, &doc_b, DEFAULT_MAX_FRAME_BYTES).await;
        sync_client_step(&mut ws_c, &doc_c, DEFAULT_MAX_FRAME_BYTES).await;

        // Shuffle send order across the 3 clients.
        let tree = schedule_strategy.new_tree(&mut runner).unwrap();
        let order = tree.current();
        let mut seqs = [0_usize; 3];
        let mut total_keys = 0_usize;

        for &client_idx in &order {
            let step = seqs[client_idx];
            seqs[client_idx] += 1;
            let key = format!("obj-c{client_idx}-s{step}");
            total_keys += 1;

            let (doc, ws) = match client_idx {
                0 => (&doc_a, &mut ws_a),
                1 => (&doc_b, &mut ws_b),
                _ => (&doc_c, &mut ws_c),
            };
            let prev_sv = doc.transact().state_vector();
            {
                let objects = doc.get_or_insert_map("objects");
                let mut txn = doc.transact_mut();
                let obj = objects.insert(&mut txn, key, yrs::MapPrelim::default());
                obj.insert(&mut txn, "x", i64::try_from(step * 10).unwrap());
                obj.insert(&mut txn, "author", i64::try_from(client_idx).unwrap());
            }
            let diff = doc.transact().encode_diff_v1(&prev_sv);
            ws.send(WsMsg::Binary(encode_raw_yjs_frame(
                FrameType::Update,
                &diff,
            )))
            .await
            .unwrap();
        }

        drain_updates_until_settled(&mut ws_a, &doc_a, total_keys, DEFAULT_MAX_FRAME_BYTES).await;
        drain_updates_until_settled(&mut ws_b, &doc_b, total_keys, DEFAULT_MAX_FRAME_BYTES).await;
        drain_updates_until_settled(&mut ws_c, &doc_c, total_keys, DEFAULT_MAX_FRAME_BYTES).await;

        let snap_a = snapshot_objects_json(&doc_a);
        let snap_b = snapshot_objects_json(&doc_b);
        let snap_c = snapshot_objects_json(&doc_c);
        assert_eq!(snap_a, snap_b);
        assert_eq!(snap_b, snap_c);

        let _ = ws_a.close(None).await;
        let _ = ws_b.close(None).await;
        let _ = ws_c.close(None).await;

        let del = server
            .http_client
            .delete(format!("{}/api/v1/boards/{board_id}", server.base_http()))
            .bearer_auth(&alice)
            .send()
            .await
            .unwrap();
        assert_eq!(del.status(), reqwest::StatusCode::NO_CONTENT);
    }

    server.shutdown().await;
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn forged_viewer_write_is_ignored_and_receives_read_only(pool: PgPool) {
    let server = LiveServer::start(pool, RoomConfig::default(), Duration::from_secs(30), 20).await;
    let alice = token_for("clerk_view_alice", "Alice");
    let bob = token_for("clerk_view_bob", "Bob");
    let bob_id = server.provision_user(&bob).await;
    let board_id = server.create_board(&alice, "Viewer Guard").await;
    server.add_member(&alice, board_id, bob_id, "viewer").await;

    let t_a = server.issue_ticket(&alice, board_id, Some(TEST_AZP)).await;
    let t_b = server.issue_ticket(&bob, board_id, Some(TEST_AZP)).await;

    let mut ws_a = server.connect_ws(board_id, &t_a, Some(TEST_AZP)).await;
    let mut ws_b = server.connect_ws(board_id, &t_b, Some(TEST_AZP)).await;

    let doc_a = Doc::new();
    let doc_b = Doc::with_options(Options {
        client_id: ClientID::new(777),
        ..Options::default()
    });
    sync_client_step(&mut ws_a, &doc_a, DEFAULT_MAX_FRAME_BYTES).await;
    sync_client_step(&mut ws_b, &doc_b, DEFAULT_MAX_FRAME_BYTES).await;

    // Viewer Bob forges an UPDATE and a LIVE_STROKE.
    {
        let objects = doc_b.get_or_insert_map("objects");
        let mut txn = doc_b.transact_mut();
        objects.insert(&mut txn, "forged", "bad");
    }
    let forged = doc_b
        .transact()
        .encode_state_as_update_v1(&StateVector::default());
    ws_b.send(WsMsg::Binary(encode_raw_yjs_frame(
        FrameType::Update,
        &forged,
    )))
    .await
    .unwrap();

    let live_stroke = Frame::LiveStroke(LiveStrokeFrame {
        stroke_id: 1,
        flags: LiveStrokeFlags::from_bits(LiveStrokeFlags::START).unwrap(),
        points: vec![StrokeDelta { dx: 1, dy: 2 }],
        style: Some(LiveStrokeStyle {
            origin_x: 0.0,
            origin_y: 0.0,
            width: 2.0,
            color: "#000000".to_owned(),
        }),
    })
    .encode(DEFAULT_MAX_FRAME_BYTES)
    .unwrap();
    ws_b.send(WsMsg::Binary(live_stroke)).await.unwrap();

    // Viewer Bob must receive CONTROL read_only.
    let mut read_only_count = 0_usize;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while read_only_count < 2 && tokio::time::Instant::now() < deadline {
        if let Ok(Some(Ok(WsMsg::Binary(raw)))) =
            tokio::time::timeout(Duration::from_millis(300), ws_b.next()).await
            && let Ok(Frame::Control(ctrl)) = Frame::decode(&raw, DEFAULT_MAX_FRAME_BYTES)
            && ctrl.code == ControlCode::ReadOnly
        {
            read_only_count += 1;
        }
    }
    assert_eq!(read_only_count, 2);

    // Owner Alice receives neither UPDATE nor LIVE_STROKE.
    let mut saw_forged = false;
    while let Ok(Some(Ok(WsMsg::Binary(raw)))) =
        tokio::time::timeout(Duration::from_millis(120), ws_a.next()).await
    {
        if matches!(
            Frame::decode(&raw, DEFAULT_MAX_FRAME_BYTES).unwrap(),
            Frame::Update(_) | Frame::LiveStroke(_)
        ) {
            saw_forged = true;
        }
    }
    assert!(!saw_forged);

    // A fresh joiner sees an empty server doc.
    let t_a2 = server.issue_ticket(&alice, board_id, Some(TEST_AZP)).await;
    let mut ws_a2 = server.connect_ws(board_id, &t_a2, Some(TEST_AZP)).await;
    let doc_a2 = Doc::new();
    sync_client_step(&mut ws_a2, &doc_a2, DEFAULT_MAX_FRAME_BYTES).await;
    assert_eq!(
        doc_a2.get_or_insert_map("objects").len(&doc_a2.transact()),
        0
    );

    server.shutdown().await;
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn slow_client_gets_dropped_without_stalling_others(pool: PgPool) {
    let cfg = RoomConfig {
        reliable_queue_cap: 2,
        max_frame_bytes: 128 * 1024,
        update_rate_per_sec: 5000,
        update_burst: 5000,
        ..RoomConfig::default()
    };
    let server = LiveServer::start(pool, cfg, Duration::from_secs(30), 20).await;
    let alice = token_for("clerk_slow_alice", "Alice");
    let bob = token_for("clerk_slow_bob", "Bob");
    let carol = token_for("clerk_slow_carol", "Carol");

    let bob_id = server.provision_user(&bob).await;
    let carol_id = server.provision_user(&carol).await;
    let board_id = server.create_board(&alice, "Slow Consumer").await;
    server.add_member(&alice, board_id, bob_id, "editor").await;
    server
        .add_member(&alice, board_id, carol_id, "viewer")
        .await;

    let t_a = server.issue_ticket(&alice, board_id, Some(TEST_AZP)).await;
    let t_b = server.issue_ticket(&bob, board_id, Some(TEST_AZP)).await;
    let t_c = server.issue_ticket(&carol, board_id, Some(TEST_AZP)).await;

    let mut ws_a = server.connect_ws(board_id, &t_a, Some(TEST_AZP)).await;
    let mut ws_b = server.connect_ws(board_id, &t_b, Some(TEST_AZP)).await;
    // Slow consumer Carol connects, completes handshake, and then stops reading TCP!
    let mut ws_c = server.connect_ws(board_id, &t_c, Some(TEST_AZP)).await;

    let doc_a = Doc::with_options(Options {
        client_id: ClientID::new(1),
        ..Options::default()
    });
    let doc_b = Doc::with_options(Options {
        client_id: ClientID::new(2),
        ..Options::default()
    });
    let doc_c = Doc::with_options(Options {
        client_id: ClientID::new(3),
        ..Options::default()
    });
    sync_client_step(&mut ws_a, &doc_a, 128 * 1024).await;
    sync_client_step(&mut ws_b, &doc_b, 128 * 1024).await;
    sync_client_step(&mut ws_c, &doc_c, 128 * 1024).await;

    // Fast consumer Bob drains concurrently while Alice sends 60 large (~48 KiB) updates,
    // whereas slow consumer Carol stops reading TCP so Carol's queue overflows and disconnects.
    let bob_reader = tokio::spawn(async move {
        drain_updates_until_settled(&mut ws_b, &doc_b, 60, 128 * 1024).await;
        doc_b
    });

    let filler = "x".repeat(48 * 1024);
    for idx in 0..60_usize {
        let prev = doc_a.transact().state_vector();
        {
            let objects = doc_a.get_or_insert_map("objects");
            let mut txn = doc_a.transact_mut();
            objects.insert(&mut txn, format!("big-{idx}"), filler.clone());
        }
        let diff = doc_a.transact().encode_diff_v1(&prev);
        ws_a.send(WsMsg::Binary(encode_raw_yjs_frame(
            FrameType::Update,
            &diff,
        )))
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(2)).await;
    }

    // Fast consumer Bob must receive all 60 updates without stalling!
    let doc_b = bob_reader.await.unwrap();
    assert_eq!(
        doc_b.get_or_insert_map("objects").len(&doc_b.transact()),
        60
    );

    // Check Prometheus metrics for backpressure disconnect (>= 1).
    let metrics_body = reqwest::get(format!("http://{}/metrics", server.metrics_addr))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let bp_count = metrics_body
        .lines()
        .find(|line| line.starts_with("ws_backpressure_disconnects_total "))
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|val| val.parse::<u64>().ok())
        .unwrap_or(0);
    assert!(
        bp_count >= 1,
        "expected ws_backpressure_disconnects_total >= 1, got {bp_count}:\n{metrics_body}"
    );
    // Drop Carol after verifying server isolated the slow peer.
    drop(ws_c);

    server.shutdown().await;
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn ticket_origin_frame_limits_and_metrics_are_enforced(pool: PgPool) {
    let cfg = RoomConfig {
        max_frame_bytes: 2048,
        max_strikes: 5,
        ..RoomConfig::default()
    };
    let server = LiveServer::start(pool, cfg.clone(), Duration::from_millis(80), 2).await;
    let alice = token_for("clerk_sec_alice", "Alice");
    let _ = server.provision_user(&alice).await;
    let board_a = server.create_board(&alice, "Security A").await;
    let board_b = server.create_board(&alice, "Security B").await;

    // 1. Bad Origin rejected before WS upgrade (403)
    let t1 = server.issue_ticket(&alice, board_a, Some(TEST_AZP)).await;
    let mut bad_origin_req = format!("ws://{}/ws/boards/{board_a}?ticket={t1}", server.http_addr)
        .into_client_request()
        .unwrap();
    bad_origin_req
        .headers_mut()
        .insert("Origin", "https://evil.example".parse().unwrap());
    let err = connect_async(bad_origin_req).await.unwrap_err();
    match err {
        tokio_tungstenite::tungstenite::Error::Http(resp) => {
            assert_eq!(resp.status(), WsStatus::FORBIDDEN);
        }
        other => panic!("expected HTTP 403 error, got {other:?}"),
    }

    // Missing Origin rejected before WS upgrade (403)
    let no_origin_req = format!("ws://{}/ws/boards/{board_a}?ticket={t1}", server.http_addr)
        .into_client_request()
        .unwrap();
    let err = connect_async(no_origin_req).await.unwrap_err();
    match err {
        tokio_tungstenite::tungstenite::Error::Http(resp) => {
            assert_eq!(resp.status(), WsStatus::FORBIDDEN);
        }
        other => panic!("expected HTTP 403 error, got {other:?}"),
    }

    // 2. Origin mismatch on bound ticket (ticket issued for localhost:5173, WS uses 127.0.0.1:5173)
    let mut mismatch_ws = server
        .connect_ws(board_a, &t1, Some("http://127.0.0.1:5173"))
        .await;
    assert_eq!(LiveServer::expect_close_code(&mut mismatch_ws).await, 4403);

    // Reusing the same ticket after failed attempt is rejected (4408, single-use!)
    let mut reuse_ws = server.connect_ws(board_a, &t1, Some(TEST_AZP)).await;
    assert_eq!(LiveServer::expect_close_code(&mut reuse_ws).await, 4408);

    // 3. Expired ticket rejected (4408)
    let t_exp = server.issue_ticket(&alice, board_a, Some(TEST_AZP)).await;
    tokio::time::sleep(Duration::from_millis(120)).await;
    let mut exp_ws = server.connect_ws(board_a, &t_exp, Some(TEST_AZP)).await;
    assert_eq!(LiveServer::expect_close_code(&mut exp_ws).await, 4408);

    // 4. Wrong-board ticket rejected (4403)
    let t_wrong_board = server.issue_ticket(&alice, board_a, Some(TEST_AZP)).await;
    let mut wrong_board_ws = server
        .connect_ws(board_b, &t_wrong_board, Some(TEST_AZP))
        .await;
    assert_eq!(
        LiveServer::expect_close_code(&mut wrong_board_ws).await,
        4403
    );

    // 5. Text frame rejected (1003)
    let t_txt = server.issue_ticket(&alice, board_a, Some(TEST_AZP)).await;
    let mut txt_ws = server.connect_ws(board_a, &t_txt, Some(TEST_AZP)).await;
    txt_ws.send(WsMsg::Text("hello".into())).await.unwrap();
    assert_eq!(LiveServer::expect_close_code(&mut txt_ws).await, 1003);

    // 6. Oversized frame closes 4413
    let t_big = server.issue_ticket(&alice, board_a, Some(TEST_AZP)).await;
    let mut big_ws = server.connect_ws(board_a, &t_big, Some(TEST_AZP)).await;
    big_ws
        .send(WsMsg::Binary(Bytes::from(vec![0x02; 2049])))
        .await
        .unwrap();
    assert_eq!(LiveServer::expect_close_code(&mut big_ws).await, 4413);

    // 7. 5 malformed frames close with 1002
    let t_bad = server.issue_ticket(&alice, board_a, Some(TEST_AZP)).await;
    let mut bad_ws = server.connect_ws(board_a, &t_bad, Some(TEST_AZP)).await;
    for _ in 0..5 {
        let _ = bad_ws
            .send(WsMsg::Binary(Bytes::from_static(&[0x99, 0x01])))
            .await;
    }
    assert_eq!(LiveServer::expect_close_code(&mut bad_ws).await, 1002);

    // 8. Per-IP cap (max_per_ip = 2) rejects 3rd simultaneous socket with 4429
    let t_ip1 = server.issue_ticket(&alice, board_a, Some(TEST_AZP)).await;
    let mut ws1 = server.connect_ws(board_a, &t_ip1, Some(TEST_AZP)).await;
    sync_client_step(&mut ws1, &Doc::new(), cfg.max_frame_bytes).await;

    let t_ip2 = server.issue_ticket(&alice, board_a, Some(TEST_AZP)).await;
    let mut ws2 = server.connect_ws(board_a, &t_ip2, Some(TEST_AZP)).await;
    sync_client_step(&mut ws2, &Doc::new(), cfg.max_frame_bytes).await;

    let t_ip3 = server.issue_ticket(&alice, board_a, Some(TEST_AZP)).await;
    let mut ws3 = server.connect_ws(board_a, &t_ip3, Some(TEST_AZP)).await;
    assert_eq!(LiveServer::expect_close_code(&mut ws3).await, 4429);

    // 9. Verify realtime Prometheus metrics are visible on internal metrics endpoint
    let metrics_text = reqwest::get(format!("http://{}/metrics", server.metrics_addr))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    for expected in [
        "rooms_active",
        "connections_active",
        "ws_frames_out_total",
        "ws_disconnects_total",
        "ws_dropped_lossy_total",
        "ws_backpressure_disconnects_total",
        "ws_viewer_writes_dropped_total",
    ] {
        assert!(
            metrics_text.contains(expected),
            "expected metric '{expected}' in /metrics output:\n{metrics_text}"
        );
    }

    server.shutdown().await;
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn live_membership_downgrade_and_revocation_propagate_to_connected_ws(pool: PgPool) {
    let server = LiveServer::start(pool, RoomConfig::default(), Duration::from_secs(30), 20).await;
    let alice = token_for("clerk_acl_alice", "Alice");
    let bob = token_for("clerk_acl_bob", "Bob");
    let bob_id = server.provision_user(&bob).await;
    let board_id = server.create_board(&alice, "Live ACL").await;
    server.add_member(&alice, board_id, bob_id, "editor").await;

    let t_a = server.issue_ticket(&alice, board_id, Some(TEST_AZP)).await;
    let t_b = server.issue_ticket(&bob, board_id, Some(TEST_AZP)).await;
    let mut ws_a = server.connect_ws(board_id, &t_a, Some(TEST_AZP)).await;
    let mut ws_b = server.connect_ws(board_id, &t_b, Some(TEST_AZP)).await;

    let doc_a = Doc::new();
    let doc_b = Doc::with_options(Options {
        client_id: ClientID::new(901),
        ..Options::default()
    });
    sync_client_step(&mut ws_a, &doc_a, DEFAULT_MAX_FRAME_BYTES).await;
    sync_client_step(&mut ws_b, &doc_b, DEFAULT_MAX_FRAME_BYTES).await;

    // 1. Downgrade Bob editor -> viewer via REST PUT /members/{userId}.
    server.add_member(&alice, board_id, bob_id, "viewer").await;

    let mut saw_role_changed = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while !saw_role_changed && tokio::time::Instant::now() < deadline {
        if let Ok(Some(Ok(WsMsg::Binary(raw)))) =
            tokio::time::timeout(Duration::from_millis(200), ws_b.next()).await
            && let Ok(Frame::Control(ctrl)) = Frame::decode(&raw, DEFAULT_MAX_FRAME_BYTES)
            && ctrl.code == ControlCode::RoleChanged
        {
            saw_role_changed = true;
        }
    }
    assert!(
        saw_role_changed,
        "expected CONTROL role_changed on downgrade"
    );

    // Forged write after live downgrade must be dropped and answered with CONTROL read_only.
    {
        let objects = doc_b.get_or_insert_map("objects");
        let mut txn = doc_b.transact_mut();
        objects.insert(&mut txn, "after_downgrade", "forbidden");
    }
    let forged = doc_b
        .transact()
        .encode_state_as_update_v1(&StateVector::default());
    ws_b.send(WsMsg::Binary(encode_raw_yjs_frame(
        FrameType::Update,
        &forged,
    )))
    .await
    .unwrap();

    let mut saw_read_only = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while !saw_read_only && tokio::time::Instant::now() < deadline {
        if let Ok(Some(Ok(WsMsg::Binary(raw)))) =
            tokio::time::timeout(Duration::from_millis(200), ws_b.next()).await
            && let Ok(Frame::Control(ctrl)) = Frame::decode(&raw, DEFAULT_MAX_FRAME_BYTES)
            && ctrl.code == ControlCode::ReadOnly
        {
            saw_read_only = true;
        }
    }
    assert!(
        saw_read_only,
        "expected CONTROL read_only for downgraded viewer"
    );

    // Owner Alice must not receive the forged update.
    while let Ok(Some(Ok(WsMsg::Binary(raw)))) =
        tokio::time::timeout(Duration::from_millis(120), ws_a.next()).await
    {
        if let Ok(Frame::Update(_)) = Frame::decode(&raw, DEFAULT_MAX_FRAME_BYTES) {
            panic!("downgraded viewer update leaked to owner");
        }
    }

    // 2. Revoke Bob via REST DELETE /members/{userId} -> closes with 4403 within 2 s.
    let del_res = server
        .http_client
        .delete(format!(
            "{}/api/v1/boards/{board_id}/members/{bob_id}",
            server.base_http()
        ))
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap();
    assert_eq!(del_res.status(), reqwest::StatusCode::NO_CONTENT);

    let close_code = tokio::time::timeout(Duration::from_secs(2), async {
        LiveServer::expect_close_code(&mut ws_b).await
    })
    .await
    .expect("revoked socket closes within 2 s");
    assert_eq!(close_code, 4403);

    // Stale ticket issued before revocation cannot bypass upgraded check either.
    let carol = token_for("clerk_acl_carol", "Carol");
    let carol_id = server.provision_user(&carol).await;
    server
        .add_member(&alice, board_id, carol_id, "viewer")
        .await;
    let carol_ticket = server.issue_ticket(&carol, board_id, Some(TEST_AZP)).await;
    let del_carol = server
        .http_client
        .delete(format!(
            "{}/api/v1/boards/{board_id}/members/{carol_id}",
            server.base_http()
        ))
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap();
    assert_eq!(del_carol.status(), reqwest::StatusCode::NO_CONTENT);

    let mut ws_carol = server
        .connect_ws(board_id, &carol_ticket, Some(TEST_AZP))
        .await;
    assert_eq!(LiveServer::expect_close_code(&mut ws_carol).await, 4403);

    server.shutdown().await;
}
