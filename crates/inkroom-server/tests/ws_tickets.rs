//! Phase 06 integration tests for `POST /api/v1/boards/{id}/ws-ticket` (`P06-02`, `S-14`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use axum::{
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use http_body_util::BodyExt;
use inkroom_core::ids::UserId;
use inkroom_store::PgPool;
use serde_json::json;
use tower::ServiceExt;

use support::{KEY_1_ID, TEST_AZP, TestAuthHarness, TestJwtClaims, mint_rs256_token};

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
    origin: Option<&str>,
    body: Option<serde_json::Value>,
) -> axum::response::Response {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(tok) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
    }
    if let Some(orig) = origin {
        builder = builder.header(header::ORIGIN, orig);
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
async fn ws_ticket_endpoint_enforces_auth_authz_validation_and_origin(pool: PgPool) {
    let harness = TestAuthHarness::start().await;
    let app = harness.router_with_pool(pool);

    let alice = token_for("clerk_alice_tkt", "Alice");
    let bob = token_for("clerk_bob_tkt", "Bob");
    let charlie = token_for("clerk_charlie_tkt", "Charlie");

    // Provision Bob and Charlie
    let bob_res = send(&app, Method::GET, "/api/v1/me", Some(&bob), None, None).await;
    let bob_id: UserId = read_json(bob_res).await["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let _ = send(&app, Method::GET, "/api/v1/me", Some(&charlie), None, None).await;

    // Alice creates a board
    let created = send(
        &app,
        Method::POST,
        "/api/v1/boards",
        Some(&alice),
        None,
        Some(json!({ "title": "Ticket Board" })),
    )
    .await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let board_id = read_json(created).await["id"].as_str().unwrap().to_owned();

    // Add Bob as viewer
    let added = send(
        &app,
        Method::PUT,
        &format!("/api/v1/boards/{board_id}/members/{bob_id}"),
        Some(&alice),
        None,
        Some(json!({ "role": "viewer" })),
    )
    .await;
    assert_eq!(added.status(), StatusCode::OK);

    // 1. Unauthenticated -> 401
    let unauth = send(
        &app,
        Method::POST,
        &format!("/api/v1/boards/{board_id}/ws-ticket"),
        None,
        Some(TEST_AZP),
        None,
    )
    .await;
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // 2. Invalid board UUID -> 422
    let bad_id = send(
        &app,
        Method::POST,
        "/api/v1/boards/not-a-uuid/ws-ticket",
        Some(&alice),
        Some(TEST_AZP),
        None,
    )
    .await;
    assert_eq!(bad_id.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // 3. Non-member Charlie -> 404 (404-over-403)
    let non_member = send(
        &app,
        Method::POST,
        &format!("/api/v1/boards/{board_id}/ws-ticket"),
        Some(&charlie),
        Some(TEST_AZP),
        None,
    )
    .await;
    assert_eq!(non_member.status(), StatusCode::NOT_FOUND);

    // 4. Disallowed Origin -> 403
    let bad_origin = send(
        &app,
        Method::POST,
        &format!("/api/v1/boards/{board_id}/ws-ticket"),
        Some(&alice),
        Some("https://evil.example"),
        None,
    )
    .await;
    assert_eq!(bad_origin.status(), StatusCode::FORBIDDEN);

    // 5. Viewer Bob with allowed Origin -> 200
    let ok = send(
        &app,
        Method::POST,
        &format!("/api/v1/boards/{board_id}/ws-ticket"),
        Some(&bob),
        Some(TEST_AZP),
        None,
    )
    .await;
    assert_eq!(ok.status(), StatusCode::OK);
    let body = read_json(ok).await;
    let ticket = body["ticket"].as_str().unwrap();
    assert_eq!(ticket.len(), 43);
    assert!(body["expiresAt"].as_str().is_some());
    assert_eq!(
        body["wsUrl"].as_str().unwrap(),
        format!("/ws/boards/{board_id}?ticket={ticket}")
    );
}
