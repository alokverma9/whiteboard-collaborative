//! Integration tests for workspaces, audit log, and Stripe billing (`P17-01`..`P17-06`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::time::{SystemTime, UNIX_EPOCH};

use axum::{
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use http_body_util::BodyExt;
use inkroom_server::{
    billing::StripeRuntimeConfig,
    http::{AppState, build_router_with_state},
};
use inkroom_store::PgPool;
use secrecy::SecretString;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tower::ServiceExt;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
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
    body: Option<Value>,
) -> axum::response::Response {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(tok) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
    }
    let req = if let Some(json_val) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json_val.to_string()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };
    app.clone().oneshot(req).await.unwrap()
}

async fn read_json(res: axum::response::Response) -> Value {
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

fn sign_stripe(secret: &str, ts: i64, body: &[u8]) -> String {
    const BLOCK_SIZE: usize = 64;
    let mut k_block = [0u8; BLOCK_SIZE];
    let key = secret.as_bytes();
    if key.len() > BLOCK_SIZE {
        let hashed = Sha256::digest(key);
        k_block[..32].copy_from_slice(&hashed);
    } else {
        k_block[..key.len()].copy_from_slice(key);
    }
    let mut i_pad = [0x36u8; BLOCK_SIZE];
    let mut o_pad = [0x5cu8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        i_pad[i] ^= k_block[i];
        o_pad[i] ^= k_block[i];
    }
    let mut inner = Sha256::new();
    inner.update(i_pad);
    inner.update(format!("{ts}.").as_bytes());
    inner.update(body);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(o_pad);
    outer.update(inner_hash);
    let mac: [u8; 32] = outer.finalize().into();
    let mut hex = String::with_capacity(64);
    for b in mac {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    format!("t={ts},v1={hex}")
}

fn now_unix() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap()
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn workspace_acl_board_inheritance_and_audit_log(pool: PgPool) {
    let harness = TestAuthHarness::start().await;
    let cfg = harness.config.clone();
    let state = AppState::with_pool_and_config(pool.clone(), &cfg);
    let app = build_router_with_state(&cfg, state);

    let admin_tok = token_for("clerk_ws_admin", "Admin");
    let member_tok = token_for("clerk_ws_member", "Member");
    let outsider_tok = token_for("clerk_ws_outsider", "Outsider");

    // Bootstrap users via /api/v1/me.
    let admin_me =
        read_json(send(&app, Method::GET, "/api/v1/me", Some(&admin_tok), None).await).await;
    let member_me =
        read_json(send(&app, Method::GET, "/api/v1/me", Some(&member_tok), None).await).await;
    let _outsider_me =
        read_json(send(&app, Method::GET, "/api/v1/me", Some(&outsider_tok), None).await).await;
    let member_id = member_me["id"].as_str().unwrap();

    // Create workspace.
    let create_res = send(
        &app,
        Method::POST,
        "/api/v1/workspaces",
        Some(&admin_tok),
        Some(json!({ "name": "Acme Design", "slug": "acme-design" })),
    )
    .await;
    assert_eq!(create_res.status(), StatusCode::CREATED);
    let ws = read_json(create_res).await;
    let ws_id = ws["id"].as_str().unwrap();
    assert_eq!(ws["myRole"], "admin");

    // Outsider gets 404 (not 403) on workspace detail & audit log.
    assert_eq!(
        send(
            &app,
            Method::GET,
            &format!("/api/v1/workspaces/{ws_id}"),
            Some(&outsider_tok),
            None
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(
            &app,
            Method::GET,
            &format!("/api/v1/workspaces/{ws_id}/audit-log"),
            Some(&outsider_tok),
            None
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );

    // Admin adds member as `member`.
    let put_res = send(
        &app,
        Method::PUT,
        &format!("/api/v1/workspaces/{ws_id}/members/{member_id}"),
        Some(&admin_tok),
        Some(json!({ "role": "member" })),
    )
    .await;
    assert_eq!(put_res.status(), StatusCode::NO_CONTENT);

    // Member cannot read audit log (403).
    assert_eq!(
        send(
            &app,
            Method::GET,
            &format!("/api/v1/workspaces/{ws_id}/audit-log"),
            Some(&member_tok),
            None
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );

    // Member cannot add/remove other members (403).
    assert_eq!(
        send(
            &app,
            Method::PUT,
            &format!(
                "/api/v1/workspaces/{ws_id}/members/{}",
                admin_me["id"].as_str().unwrap()
            ),
            Some(&member_tok),
            Some(json!({ "role": "member" })),
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );

    // Admin creates a board inside the workspace.
    let board_res = send(
        &app,
        Method::POST,
        "/api/v1/boards",
        Some(&admin_tok),
        Some(json!({ "title": "Workspace Board", "workspaceId": ws_id })),
    )
    .await;
    assert_eq!(board_res.status(), StatusCode::CREATED);
    let board = read_json(board_res).await;
    let board_id = board["id"].as_str().unwrap();
    assert_eq!(board["workspaceId"], ws_id);

    // Workspace member automatically inherits `editor` on the workspace board!
    let member_board_res = send(
        &app,
        Method::GET,
        &format!("/api/v1/boards/{board_id}"),
        Some(&member_tok),
        None,
    )
    .await;
    assert_eq!(member_board_res.status(), StatusCode::OK);
    let member_board = read_json(member_board_res).await;
    assert_eq!(member_board["myRole"], "editor");

    // Member appears in GET /api/v1/boards with inherited role.
    let list_res =
        read_json(send(&app, Method::GET, "/api/v1/boards", Some(&member_tok), None).await).await;
    assert_eq!(list_res["items"].as_array().unwrap().len(), 1);

    // Admin deletes the board -> audit log records workspace.created, member.updated, board.created, board.deleted.
    assert_eq!(
        send(
            &app,
            Method::DELETE,
            &format!("/api/v1/boards/{board_id}"),
            Some(&admin_tok),
            None
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );

    let audit_res = send(
        &app,
        Method::GET,
        &format!("/api/v1/workspaces/{ws_id}/audit-log?limit=2"),
        Some(&admin_tok),
        None,
    )
    .await;
    assert_eq!(audit_res.status(), StatusCode::OK);
    let audit_page1 = read_json(audit_res).await;
    assert_eq!(audit_page1["items"].as_array().unwrap().len(), 2);
    assert_eq!(audit_page1["items"][0]["action"], "board.deleted");
    assert_eq!(audit_page1["items"][1]["action"], "board.created");
    let cursor = audit_page1["nextCursor"].as_str().unwrap();

    let audit_page2 = read_json(
        send(
            &app,
            Method::GET,
            &format!("/api/v1/workspaces/{ws_id}/audit-log?limit=10&cursor={cursor}"),
            Some(&admin_tok),
            None,
        )
        .await,
    )
    .await;
    let actions: Vec<&str> = audit_page2["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["action"].as_str().unwrap())
        .collect();
    assert_eq!(actions, vec!["member.updated", "workspace.created"]);
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn stripe_checkout_webhooks_replay_and_downgrade_readonly(pool: PgPool) {
    let harness = TestAuthHarness::start().await;
    let cfg = harness.config.clone();

    let stripe_mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/customers"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "cus_test_123" })))
        .mount(&stripe_mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/checkout/sessions"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "url": "https://checkout.stripe.test/session_1" })),
        )
        .mount(&stripe_mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/billing_portal/sessions"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "url": "https://billing.stripe.test/portal_1" })),
        )
        .mount(&stripe_mock)
        .await;

    let webhook_secret = "whsec_test_signing_secret";
    let stripe_cfg = StripeRuntimeConfig {
        secret_key: Some(SecretString::from("sk_test_mock_key".to_owned())),
        webhook_secret: Some(SecretString::from(webhook_secret.to_owned())),
        price_pro: Some("price_pro_test".to_owned()),
        price_team: Some("price_team_test".to_owned()),
        api_base: format!("{}/v1", stripe_mock.uri()),
        http: reqwest::Client::new(),
    };

    let state = AppState::with_pool_and_config(pool.clone(), &cfg).with_stripe_config(stripe_cfg);
    let app = build_router_with_state(&cfg, state);

    let user_tok = token_for("clerk_billing_user", "BillingUser");
    let me = read_json(send(&app, Method::GET, "/api/v1/me", Some(&user_tok), None).await).await;
    let user_id = me["id"].as_str().unwrap();
    assert_eq!(me["plan"], "free");

    // Start checkout session for Pro.
    let checkout_res = send(
        &app,
        Method::POST,
        "/api/v1/billing/checkout-session",
        Some(&user_tok),
        Some(json!({
            "plan": "pro",
            "subject": { "type": "user", "id": user_id }
        })),
    )
    .await;
    assert_eq!(checkout_res.status(), StatusCode::OK);
    let checkout_json = read_json(checkout_res).await;
    assert_eq!(
        checkout_json["url"],
        "https://checkout.stripe.test/session_1"
    );

    // Portal session works once customer exists.
    let portal_res = send(
        &app,
        Method::POST,
        "/api/v1/billing/portal-session",
        Some(&user_tok),
        Some(json!({})),
    )
    .await;
    assert_eq!(portal_res.status(), StatusCode::OK);
    assert_eq!(
        read_json(portal_res).await["url"],
        "https://billing.stripe.test/portal_1"
    );

    // Forged signature rejected.
    let upgrade_event = json!({
        "id": "evt_upgrade_1",
        "type": "customer.subscription.updated",
        "data": {
            "object": {
                "id": "sub_123",
                "customer": "cus_test_123",
                "status": "active",
                "items": { "data": [{ "price": { "id": "price_pro_test" } }] }
            }
        }
    });
    let upgrade_bytes = upgrade_event.to_string().into_bytes();
    let forged_req = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/webhooks/stripe")
        .header(
            "stripe-signature",
            format!("t={},v1={}", now_unix(), "0".repeat(64)),
        )
        .body(Body::from(upgrade_bytes.clone()))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(forged_req).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    // Expired timestamp rejected.
    let old_ts = now_unix() - 600;
    let expired_req = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/webhooks/stripe")
        .header(
            "stripe-signature",
            sign_stripe(webhook_secret, old_ts, &upgrade_bytes),
        )
        .body(Body::from(upgrade_bytes.clone()))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(expired_req).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    // Valid webhook upgrades user to Pro.
    let valid_sig = sign_stripe(webhook_secret, now_unix(), &upgrade_bytes);
    let valid_req = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/webhooks/stripe")
        .header("stripe-signature", valid_sig.clone())
        .body(Body::from(upgrade_bytes.clone()))
        .unwrap();
    let ok_res = app.clone().oneshot(valid_req).await.unwrap();
    assert_eq!(ok_res.status(), StatusCode::OK);
    assert_eq!(read_json(ok_res).await["duplicate"], false);

    // Replay of same event ID is idempotent.
    let replay_req = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/webhooks/stripe")
        .header("stripe-signature", valid_sig)
        .body(Body::from(upgrade_bytes))
        .unwrap();
    let replay_res = app.clone().oneshot(replay_req).await.unwrap();
    assert_eq!(replay_res.status(), StatusCode::OK);
    assert_eq!(read_json(replay_res).await["duplicate"], true);

    // User is now Pro and can create 4 boards (Free limit is 3).
    let me_pro =
        read_json(send(&app, Method::GET, "/api/v1/me", Some(&user_tok), None).await).await;
    assert_eq!(me_pro["plan"], "pro");

    let mut board_ids = Vec::new();
    for i in 1..=4 {
        let res = send(
            &app,
            Method::POST,
            "/api/v1/boards",
            Some(&user_tok),
            Some(json!({ "title": format!("Board {i}") })),
        )
        .await;
        assert_eq!(res.status(), StatusCode::CREATED);
        let b = read_json(res).await;
        board_ids.push(b["id"].as_str().unwrap().to_owned());
    }

    // Webhook downgrades subscription to canceled -> Free plan.
    let cancel_event = json!({
        "id": "evt_cancel_1",
        "type": "customer.subscription.deleted",
        "data": {
            "object": {
                "id": "sub_123",
                "customer": "cus_test_123",
                "status": "canceled"
            }
        }
    });
    let cancel_bytes = cancel_event.to_string().into_bytes();
    let cancel_req = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/webhooks/stripe")
        .header(
            "stripe-signature",
            sign_stripe(webhook_secret, now_unix(), &cancel_bytes),
        )
        .body(Body::from(cancel_bytes))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(cancel_req).await.unwrap().status(),
        StatusCode::OK
    );

    // All 4 boards still exist (never deleted), but the 4th is read-only (402 plan_limit_reached on PATCH)!
    let list_after =
        read_json(send(&app, Method::GET, "/api/v1/boards", Some(&user_tok), None).await).await;
    assert_eq!(list_after["items"].as_array().unwrap().len(), 4);

    let patch_fourth = send(
        &app,
        Method::PATCH,
        &format!("/api/v1/boards/{}", board_ids[3]),
        Some(&user_tok),
        Some(json!({ "title": "Renamed 4th" })),
    )
    .await;
    assert_eq!(patch_fourth.status(), StatusCode::PAYMENT_REQUIRED);

    // First board remains editable.
    let patch_first = send(
        &app,
        Method::PATCH,
        &format!("/api/v1/boards/{}", board_ids[0]),
        Some(&user_tok),
        Some(json!({ "title": "Renamed 1st" })),
    )
    .await;
    assert_eq!(patch_first.status(), StatusCode::OK);
}
