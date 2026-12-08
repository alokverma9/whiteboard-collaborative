//! Database-backed `/readyz` integration test (`P02-05`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use inkroom_server::{
    config::Config,
    http::{AppState, build_router_with_pool, build_router_with_state},
};
use inkroom_store::{BlobStore, PgPool};
use tower::ServiceExt;

fn test_config() -> Config {
    let env = HashMap::from([
        (
            "DATABASE_URL",
            "postgres://inkroom:supersecretpassword@127.0.0.1:5432/inkroom",
        ),
        ("HTTP_BIND", "127.0.0.1:0"),
        ("METRICS_BIND", "127.0.0.1:0"),
        ("ALLOWED_ORIGINS", "http://localhost:5173"),
    ]);
    Config::from_env_with(|k| env.get(k).map(|v| (*v).to_owned())).unwrap()
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn readyz_returns_200_ok_when_database_is_reachable(pool: PgPool) {
    let cfg = test_config();
    let app = build_router_with_pool(&cfg, pool);

    let res = app
        .oneshot(
            Request::builder()
                .uri("/readyz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(res.status(), StatusCode::OK);
    assert!(res.headers().contains_key("x-request-id"));
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["status"], "ok");
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn readyz_returns_503_when_blob_store_directory_is_unavailable(pool: PgPool) {
    let cfg = test_config();
    let unique = format!("inkroom-readyz-blob-{}", std::process::id());
    let temp_dir = std::env::temp_dir().join(unique);
    let blob_store = BlobStore::from_local_dir(&temp_dir).unwrap();
    std::fs::remove_dir_all(&temp_dir).unwrap();

    let state = AppState::with_pool_and_config(pool, &cfg).with_blob_store(blob_store);
    let app = build_router_with_state(&cfg, state);

    let res = app
        .oneshot(
            Request::builder()
                .uri("/readyz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
}
