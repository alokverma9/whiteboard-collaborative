//! Integration tests for board export endpoint (`POST /api/v1/boards/{id}/exports`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::sync::Arc;

use axum::{
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use http_body_util::BodyExt;
use inkroom_core::ids::BoardId;
use inkroom_server::http::{AppState, build_router_with_state};
use inkroom_store::{BlobStore, BoardUpdatesRepo, PgPool};
use serde_json::json;
use tokio::sync::Semaphore;
use tower::ServiceExt;
use yrs::{Doc, Map, MapPrelim, ReadTxn, Transact, WriteTxn};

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
            .body(Body::from(json_val.to_string()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };
    app.clone().oneshot(req).await.unwrap()
}

async fn read_bytes(res: axum::response::Response) -> Vec<u8> {
    res.into_body().collect().await.unwrap().to_bytes().to_vec()
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn export_endpoint_enforces_auth_plan_gating_pixel_cap_and_semaphore(pool: PgPool) {
    let harness = TestAuthHarness::start().await;
    let mut cfg = harness.config.clone();
    cfg.blob_store_url = "memory://".to_owned();
    let state = AppState::with_pool_and_config(pool.clone(), &cfg);
    let blob_store: BlobStore = state.blob_store().unwrap().clone();
    let app = build_router_with_state(&cfg, state);

    let owner_tok = token_for("clerk_exp_owner", "Owner");
    let outsider_tok = token_for("clerk_exp_outsider", "Outsider");

    // Seed outsider via /me
    assert_eq!(
        send(&app, Method::GET, "/api/v1/me", Some(&outsider_tok), None)
            .await
            .status(),
        StatusCode::OK
    );

    // Create board as Free-plan owner
    let create_res = send(
        &app,
        Method::POST,
        "/api/v1/boards",
        Some(&owner_tok),
        Some(json!({ "title": "Export Board" })),
    )
    .await;
    assert_eq!(create_res.status(), StatusCode::CREATED);
    let board_json: serde_json::Value =
        serde_json::from_slice(&read_bytes(create_res).await).unwrap();
    let board_id_str = board_json["id"].as_str().unwrap();
    let board_id: BoardId = board_id_str.parse().unwrap();

    // Seed a rectangle + hostile text in persisted board snapshot
    let doc = Doc::new();
    {
        let mut txn = doc.transact_mut();
        let objects = txn.get_or_insert_map("objects");
        let rect = objects.insert(&mut txn, "r1", MapPrelim::default());
        rect.insert(&mut txn, "type", "rect");
        rect.insert(&mut txn, "x", 10.0);
        rect.insert(&mut txn, "y", 20.0);
        rect.insert(&mut txn, "w", 120.0);
        rect.insert(&mut txn, "h", 80.0);
        rect.insert(&mut txn, "z", "a0");
        rect.insert(&mut txn, "fill", "#eef2ff");
        rect.insert(&mut txn, "stroke", "#3e63dd");
        rect.insert(&mut txn, "strokeWidth", 2.0);
    }
    let v2_update = doc
        .transact()
        .encode_state_as_update_v2(&yrs::StateVector::default());
    BoardUpdatesRepo::append_update(&pool, board_id, &v2_update, 1)
        .await
        .unwrap();

    let export_uri = format!("/api/v1/boards/{board_id_str}/exports");

    // 1. Unauthenticated -> 401
    assert_eq!(
        send(
            &app,
            Method::POST,
            &export_uri,
            None,
            Some(json!({ "format": "svg" }))
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );

    // 2. Outsider on private board -> 404 (existence hiding)
    assert_eq!(
        send(
            &app,
            Method::POST,
            &export_uri,
            Some(&outsider_tok),
            Some(json!({ "format": "svg" }))
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );

    // 3. Free plan -> SVG & PNG succeed, PDF rejected with plan_limit_reached
    let svg_res = send(
        &app,
        Method::POST,
        &export_uri,
        Some(&owner_tok),
        Some(json!({ "format": "svg", "scope": "all", "background": "white" })),
    )
    .await;
    assert_eq!(svg_res.status(), StatusCode::OK);
    assert_eq!(
        svg_res.headers().get(header::CONTENT_TYPE).unwrap(),
        "image/svg+xml; charset=utf-8"
    );
    let svg_body = String::from_utf8(read_bytes(svg_res).await).unwrap();
    assert!(svg_body.contains("<svg"));
    assert!(svg_body.contains("#3e63dd"));

    let png_res = send(
        &app,
        Method::POST,
        &export_uri,
        Some(&owner_tok),
        Some(json!({ "format": "png", "scope": "all", "scale": 1 })),
    )
    .await;
    assert_eq!(png_res.status(), StatusCode::OK);
    assert_eq!(
        png_res.headers().get(header::CONTENT_TYPE).unwrap(),
        "image/png"
    );
    let png_bytes = read_bytes(png_res).await;
    assert!(png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

    let free_pdf = send(
        &app,
        Method::POST,
        &export_uri,
        Some(&owner_tok),
        Some(json!({ "format": "pdf" })),
    )
    .await;
    assert_eq!(free_pdf.status(), StatusCode::PAYMENT_REQUIRED);

    // 4. 40 MP pixel cap -> 422 validation_failed
    let huge_png = send(
        &app,
        Method::POST,
        &export_uri,
        Some(&owner_tok),
        Some(json!({
            "format": "png",
            "scope": "bounds",
            "bounds": { "x": 0, "y": 0, "w": 10000, "h": 5000 },
            "scale": 1
        })),
    )
    .await;
    assert_eq!(huge_png.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // 5. Upgrade owner to Pro -> PDF succeeds
    sqlx::query("UPDATE users SET plan = 'pro' WHERE clerk_user_id = 'clerk_exp_owner'")
        .execute(&pool)
        .await
        .unwrap();

    let pro_pdf = send(
        &app,
        Method::POST,
        &export_uri,
        Some(&owner_tok),
        Some(json!({ "format": "pdf" })),
    )
    .await;
    assert_eq!(pro_pdf.status(), StatusCode::OK);
    assert_eq!(
        pro_pdf.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/pdf"
    );
    let pdf_bytes = read_bytes(pro_pdf).await;
    assert!(pdf_bytes.starts_with(b"%PDF-"));

    // 6. Saturated export semaphore -> 503 busy + Retry-After
    let busy_state = AppState::with_pool_and_config(pool.clone(), &cfg)
        .with_blob_store(blob_store)
        .with_export_semaphore(Arc::new(Semaphore::new(0)));
    let busy_app = build_router_with_state(&cfg, busy_state);

    let busy_res = send(
        &busy_app,
        Method::POST,
        &export_uri,
        Some(&owner_tok),
        Some(json!({ "format": "svg" })),
    )
    .await;
    assert_eq!(busy_res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(busy_res.headers().contains_key(header::RETRY_AFTER));
}
