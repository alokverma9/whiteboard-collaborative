//! Integration tests for version history REST API, plan gating, ACL, restore, and retention sweeper (`P14-05`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use axum::{
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use http_body_util::BodyExt;
use inkroom_core::ids::{BoardId, VersionId};
use inkroom_server::{
    http::{AppState, build_router_with_state},
    versions::sweep_expired_versions,
};
use inkroom_store::{BlobStore, BoardUpdatesRepo, BoardVersionRepo, PgPool, StoreError};
use serde_json::json;
use time::{Duration as TimeDuration, OffsetDateTime};
use tower::ServiceExt;
use yrs::{
    Doc, Map, MapPrelim, ReadTxn, StateVector, Transact, Update, WriteTxn, updates::decoder::Decode,
};

use support::{KEY_1_ID, TestAuthHarness, TestJwtClaims, mint_rs256_token};

fn token_for(clerk_sub: &str, display_name: &str) -> String {
    let mut claims = TestJwtClaims::valid(clerk_sub);
    claims.name = Some(display_name.to_owned());
    mint_rs256_token(Some(KEY_1_ID), &claims)
}

async fn send(
    app: &axum::Router,
    method: Method,
    uri: &str,
    bearer: Option<&str>,
    body: Option<serde_json::Value>,
) -> axum::response::Response {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(tok) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
    }
    let req = if let Some(json_val) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json_val).unwrap()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };
    app.clone().oneshot(req).await.unwrap()
}

async fn read_json(res: axum::response::Response) -> serde_json::Value {
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn versions_api_plan_gating_acl_restore_and_retention(pool: PgPool) {
    let harness = TestAuthHarness::start().await;
    let mut cfg = harness.config.clone();
    cfg.blob_store_url = "memory://".to_owned();
    let state = AppState::with_pool_and_config(pool.clone(), &cfg);
    let blob_store: BlobStore = state.blob_store().unwrap().clone();
    let app = build_router_with_state(&cfg, state);

    let alice_tok = token_for("clerk_ver_alice", "Alice");
    let bob_tok = token_for("clerk_ver_bob", "Bob");
    let carol_tok = token_for("clerk_ver_carol", "Carol");
    let outsider_tok = token_for("clerk_ver_outsider", "Outsider");

    // Seed Bob, Carol, and Outsider via /me.
    assert_eq!(
        send(&app, Method::GET, "/api/v1/me", Some(&bob_tok), None)
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        send(&app, Method::GET, "/api/v1/me", Some(&carol_tok), None)
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        send(&app, Method::GET, "/api/v1/me", Some(&outsider_tok), None)
            .await
            .status(),
        StatusCode::OK
    );

    // Alice (currently Free plan) creates a board.
    let create_res = send(
        &app,
        Method::POST,
        "/api/v1/boards",
        Some(&alice_tok),
        Some(json!({ "title": "Versioned Board" })),
    )
    .await;
    assert_eq!(create_res.status(), StatusCode::CREATED);
    let board_json = read_json(create_res).await;
    let board_id_str = board_json["id"].as_str().unwrap();
    let board_id: BoardId = board_id_str.parse().unwrap();

    // Plan gating: Free plan cannot list or create versions (402 plan_limit_reached).
    let free_list = send(
        &app,
        Method::GET,
        &format!("/api/v1/boards/{board_id_str}/versions"),
        Some(&alice_tok),
        None,
    )
    .await;
    assert_eq!(free_list.status(), StatusCode::PAYMENT_REQUIRED);
    assert_eq!(read_json(free_list).await["code"], "plan_limit_reached");

    let free_create = send(
        &app,
        Method::POST,
        &format!("/api/v1/boards/{board_id_str}/versions"),
        Some(&alice_tok),
        Some(json!({ "label": "Blocked" })),
    )
    .await;
    assert_eq!(free_create.status(), StatusCode::PAYMENT_REQUIRED);

    // Upgrade Alice to Team plan.
    sqlx::query("UPDATE users SET plan = 'team' WHERE clerk_user_id = 'clerk_ver_alice'")
        .execute(&pool)
        .await
        .unwrap();

    // Add Bob as editor and Carol as viewer.
    let bob_me = read_json(send(&app, Method::GET, "/api/v1/me", Some(&bob_tok), None).await).await;
    let carol_me =
        read_json(send(&app, Method::GET, "/api/v1/me", Some(&carol_tok), None).await).await;
    let bob_id = bob_me["id"].as_str().unwrap();
    let carol_id = carol_me["id"].as_str().unwrap();

    assert_eq!(
        send(
            &app,
            Method::PUT,
            &format!("/api/v1/boards/{board_id_str}/members/{bob_id}"),
            Some(&alice_tok),
            Some(json!({ "role": "editor" })),
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        send(
            &app,
            Method::PUT,
            &format!("/api/v1/boards/{board_id_str}/members/{carol_id}"),
            Some(&alice_tok),
            Some(json!({ "role": "viewer" })),
        )
        .await
        .status(),
        StatusCode::OK
    );

    // Persist initial board state with 1 object ("rect-1").
    let doc1 = Doc::with_client_id(1);
    {
        let mut txn = doc1.transact_mut();
        let objects = txn.get_or_insert_map("objects");
        let rect = objects.insert(&mut txn, "rect-1", MapPrelim::default());
        rect.insert(&mut txn, "type", "rect");
    }
    let u1_v2 = doc1
        .transact()
        .encode_state_as_update_v2(&StateVector::default());
    BoardUpdatesRepo::append_update(&pool, board_id, &u1_v2, 1)
        .await
        .unwrap();

    // Viewer (Carol) cannot create a version (403 forbidden).
    let viewer_create = send(
        &app,
        Method::POST,
        &format!("/api/v1/boards/{board_id_str}/versions"),
        Some(&carol_tok),
        Some(json!({ "label": "Viewer attempt" })),
    )
    .await;
    assert_eq!(viewer_create.status(), StatusCode::FORBIDDEN);

    // Outsider gets 404 (404-over-403).
    let outsider_list = send(
        &app,
        Method::GET,
        &format!("/api/v1/boards/{board_id_str}/versions"),
        Some(&outsider_tok),
        None,
    )
    .await;
    assert_eq!(outsider_list.status(), StatusCode::NOT_FOUND);

    // Editor (Bob) creates a named version "Checkpoint One".
    let bob_create = send(
        &app,
        Method::POST,
        &format!("/api/v1/boards/{board_id_str}/versions"),
        Some(&bob_tok),
        Some(json!({ "label": "Checkpoint One" })),
    )
    .await;
    assert_eq!(bob_create.status(), StatusCode::CREATED);
    let cp_json = read_json(bob_create).await;
    let cp_id_str = cp_json["id"].as_str().unwrap();
    let cp_id: VersionId = cp_id_str.parse().unwrap();
    assert_eq!(cp_json["kind"], "manual");
    assert_eq!(cp_json["label"], "Checkpoint One");
    assert_eq!(cp_json["objectCount"], 1);

    // Snapshot endpoint returns valid Yjs V1 update containing "rect-1".
    let snap_res = send(
        &app,
        Method::GET,
        &format!("/api/v1/boards/{board_id_str}/versions/{cp_id_str}/snapshot"),
        Some(&carol_tok),
        None,
    )
    .await;
    assert_eq!(snap_res.status(), StatusCode::OK);
    let snap_bytes = snap_res.into_body().collect().await.unwrap().to_bytes();
    let preview_doc = Doc::new();
    {
        let mut txn = preview_doc.transact_mut();
        txn.apply_update(Update::decode_v1(&snap_bytes).unwrap())
            .unwrap();
    }
    assert!(
        preview_doc
            .transact()
            .get_map("objects")
            .unwrap()
            .contains_key(&preview_doc.transact(), "rect-1")
    );

    // Mutate board after checkpoint: add "rect-2".
    let sv_after = doc1.transact().state_vector();
    {
        let mut txn = doc1.transact_mut();
        let objects = txn.get_or_insert_map("objects");
        let rect2 = objects.insert(&mut txn, "rect-2", MapPrelim::default());
        rect2.insert(&mut txn, "type", "rect");
    }
    let u2_v2 = doc1.transact().encode_state_as_update_v2(&sv_after);
    BoardUpdatesRepo::append_update(&pool, board_id, &u2_v2, 2)
        .await
        .unwrap();

    // Editor (Bob) cannot restore (403 forbidden).
    let bob_restore = send(
        &app,
        Method::POST,
        &format!("/api/v1/boards/{board_id_str}/versions/{cp_id_str}/restore"),
        Some(&bob_tok),
        None,
    )
    .await;
    assert_eq!(bob_restore.status(), StatusCode::FORBIDDEN);

    // Owner (Alice) restores "Checkpoint One" -> 202 Accepted + creates pre_restore checkpoint.
    let alice_restore = send(
        &app,
        Method::POST,
        &format!("/api/v1/boards/{board_id_str}/versions/{cp_id_str}/restore"),
        Some(&alice_tok),
        None,
    )
    .await;
    assert_eq!(alice_restore.status(), StatusCode::ACCEPTED);
    let restore_json = read_json(alice_restore).await;
    let pre_restore_id: VersionId = restore_json["preRestoreVersionId"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(restore_json["restoredVersionId"], cp_id_str);

    // Verify pre_restore checkpoint has 2 objects and persisted board now has 1 object.
    let pre_row = BoardVersionRepo::find_by_id(&pool, board_id, pre_restore_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pre_row.object_count, 2);

    let (state_after_restore, _) = BoardUpdatesRepo::load_persistence_state(&pool, board_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(state_after_restore.object_count, 1);

    // Retention sweeper: backdate cp_id beyond 30 days, sweep, and verify both blob + row are removed
    // while pre_restore_id remains.
    let cp_row = BoardVersionRepo::find_by_id(&pool, board_id, cp_id)
        .await
        .unwrap()
        .unwrap();
    let old_ts = OffsetDateTime::now_utc() - TimeDuration::days(31);
    sqlx::query("UPDATE board_versions SET created_at = $1 WHERE id = $2")
        .bind(old_ts)
        .bind(cp_id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

    let swept = sweep_expired_versions(&pool, &blob_store, 30)
        .await
        .unwrap();
    assert_eq!(swept, 1);
    assert!(
        BoardVersionRepo::find_by_id(&pool, board_id, cp_id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        blob_store.get_snapshot(&cp_row.blob_key).await,
        Err(StoreError::NotFound)
    ));
    assert!(
        BoardVersionRepo::find_by_id(&pool, board_id, pre_restore_id)
            .await
            .unwrap()
            .is_some()
    );
}
