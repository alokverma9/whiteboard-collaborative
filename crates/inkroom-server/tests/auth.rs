//! Auth, JWKS, `AuthUser`, `/api/v1/me`, and JWT negative test matrix (`P03-04`..`P03-06`, `S-08`/`S-09`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::time::Duration;

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use http_body_util::BodyExt;
use inkroom_core::board::BoardVisibility;
use inkroom_store::{BoardRepo, CreateBoard, PgPool, UserRepo};
use serde_json::json;
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use support::{
    KEY_1_ID, KEY_2_ID, TEST_ISSUER, TestAuthHarness, TestJwtClaims, jwk_json, mint_alg_none_token,
    mint_hs256_with_public_key, mint_rs256_token, now_unix,
};

async fn send_me(app: &axum::Router, auth_header: Option<&str>) -> axum::response::Response {
    let mut builder = Request::builder().uri("/api/v1/me");
    if let Some(value) = auth_header {
        builder = builder.header(header::AUTHORIZATION, value);
    }
    app.clone()
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn json_body(res: axum::response::Response) -> serde_json::Value {
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

fn assert_problem_json(res: &axum::response::Response, expected_status: StatusCode) {
    assert_eq!(res.status(), expected_status);
    assert_eq!(
        res.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/problem+json"
    );
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn me_requires_bearer_token_and_returns_rfc9457_errors(pool: PgPool) {
    let harness = TestAuthHarness::start().await;
    let app = harness.router_with_pool(pool);

    for bad_header in [
        None,
        Some("Basic dXNlcjpwYXNz"),
        Some("Bearer   "),
        Some(""),
    ] {
        let res = send_me(&app, bad_header).await;
        assert_problem_json(&res, StatusCode::UNAUTHORIZED);
        let body = json_body(res).await;
        assert_eq!(body["code"], "unauthenticated");
        assert_eq!(body["status"], 401);
        assert_eq!(body["type"], "https://inkroom.dev/errors/unauthenticated");
        assert!(body["requestId"].is_string());
    }
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn me_lazy_upserts_and_only_writes_when_profile_changes(pool: PgPool) {
    let harness = TestAuthHarness::start().await;
    let app = harness.router_with_pool(pool.clone());

    let mut claims = TestJwtClaims::valid("user_clerk_ada");
    let token_1 = mint_rs256_token(Some(KEY_1_ID), &claims);

    // 1. First request lazily creates the user row.
    let res1 = send_me(&app, Some(&format!("Bearer {token_1}"))).await;
    assert_eq!(res1.status(), StatusCode::OK);
    let body1 = json_body(res1).await;
    assert_eq!(body1["displayName"], "Ada Lovelace");
    assert_eq!(body1["avatarUrl"], "https://img.inkroom.test/ada.png");
    assert_eq!(body1["plan"], "free");
    assert_eq!(body1["boardCount"], 0);
    assert_eq!(body1["limits"]["maxBoards"], 3);
    assert_eq!(body1["limits"]["tier"], "free");

    let user_after_1 = UserRepo::find_by_clerk_id(&pool, "user_clerk_ada")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(body1["id"].as_str().unwrap(), user_after_1.id.to_string());

    // 2. Second request with identical profile claims must NOT rewrite `updated_at`.
    tokio::time::sleep(Duration::from_millis(20)).await;
    let res2 = send_me(&app, Some(&format!("Bearer {token_1}"))).await;
    assert_eq!(res2.status(), StatusCode::OK);
    let user_after_2 = UserRepo::find_by_clerk_id(&pool, "user_clerk_ada")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        user_after_2.updated_at, user_after_1.updated_at,
        "identical claims must not trigger an UPDATE on users"
    );

    // 3. Create a board for this user and update profile claims -> `boardCount` & profile update.
    BoardRepo::create(
        &pool,
        CreateBoard {
            owner_id: user_after_1.id,
            workspace_id: None,
            title: "My Board".to_owned(),
            visibility: BoardVisibility::Private,
        },
    )
    .await
    .unwrap();

    claims.name = Some("Ada King".to_owned());
    claims.avatar_url = Some("https://img.inkroom.test/ada-new.png".to_owned());
    let token_2 = mint_rs256_token(Some(KEY_1_ID), &claims);

    let res3 = send_me(&app, Some(&format!("Bearer {token_2}"))).await;
    assert_eq!(res3.status(), StatusCode::OK);
    let body3 = json_body(res3).await;
    assert_eq!(body3["displayName"], "Ada King");
    assert_eq!(body3["avatarUrl"], "https://img.inkroom.test/ada-new.png");
    assert_eq!(body3["boardCount"], 1);

    let user_after_3 = UserRepo::find_by_clerk_id(&pool, "user_clerk_ada")
        .await
        .unwrap()
        .unwrap();
    assert!(user_after_3.updated_at > user_after_2.updated_at);

    // 4. Soft-deleted users cannot authenticate or be resurrected.
    sqlx::query("UPDATE users SET deleted_at = now() WHERE id = $1")
        .bind(user_after_1.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let res_deleted = send_me(&app, Some(&format!("Bearer {token_2}"))).await;
    assert_problem_json(&res_deleted, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn jwt_negative_matrix_rejects_forged_expired_and_confused_tokens(pool: PgPool) {
    let harness = TestAuthHarness::start().await;
    let app = harness.router_with_pool(pool);
    let now = now_unix();

    // Baseline: token expired by 2s passes because leeway is 5s (S-08: <= 5s).
    let mut within_leeway = TestJwtClaims::valid("user_leeway_ok");
    within_leeway.exp = now - 2;
    let leeway_tok = mint_rs256_token(Some(KEY_1_ID), &within_leeway);
    assert_eq!(
        send_me(&app, Some(&format!("Bearer {leeway_tok}")))
            .await
            .status(),
        StatusCode::OK
    );

    // 1. Expired beyond 5s leeway (proves leeway is <= 5s, not default 60s).
    let mut expired = TestJwtClaims::valid("user_expired");
    expired.exp = now - 7;
    let expired_tok = mint_rs256_token(Some(KEY_1_ID), &expired);

    // 2. Not yet valid (`nbf` in the future beyond 5s leeway).
    let mut not_yet_valid = TestJwtClaims::valid("user_nbf");
    not_yet_valid.nbf = Some(now + 10);
    let nbf_tok = mint_rs256_token(Some(KEY_1_ID), &not_yet_valid);

    // 3. Wrong issuer.
    let mut wrong_iss = TestJwtClaims::valid("user_iss");
    wrong_iss.iss = format!("{TEST_ISSUER}-evil");
    let wrong_iss_tok = mint_rs256_token(Some(KEY_1_ID), &wrong_iss);

    // 4. Wrong `azp` and missing `azp`.
    let mut wrong_azp = TestJwtClaims::valid("user_azp");
    wrong_azp.azp = Some("https://evil.example".to_owned());
    let wrong_azp_tok = mint_rs256_token(Some(KEY_1_ID), &wrong_azp);

    let mut missing_azp = TestJwtClaims::valid("user_no_azp");
    missing_azp.azp = None;
    let missing_azp_tok = mint_rs256_token(Some(KEY_1_ID), &missing_azp);

    // 5. Tampered signature.
    let valid_tok = mint_rs256_token(Some(KEY_1_ID), &TestJwtClaims::valid("user_tampered"));
    let mut tampered_tok = valid_tok.clone();
    let replacement = if tampered_tok.ends_with('A') {
        'B'
    } else {
        'A'
    };
    tampered_tok.pop();
    tampered_tok.push(replacement);

    // 6. `alg: none`.
    let alg_none_tok = mint_alg_none_token(&TestJwtClaims::valid("user_none"));

    // 7. `HS256` with public key confusion.
    let hs256_tok = mint_hs256_with_public_key(&TestJwtClaims::valid("user_hs256"));

    // 8. Missing `kid`.
    let missing_kid_tok = mint_rs256_token(None, &TestJwtClaims::valid("user_no_kid"));

    // 9. Unknown `kid`.
    let unknown_kid_tok = mint_rs256_token(
        Some("unknown-kid-99"),
        &TestJwtClaims::valid("user_bad_kid"),
    );

    for (label, tok) in [
        ("expired", expired_tok),
        ("not_yet_valid", nbf_tok),
        ("wrong_issuer", wrong_iss_tok),
        ("wrong_azp", wrong_azp_tok),
        ("missing_azp", missing_azp_tok),
        ("tampered_sig", tampered_tok),
        ("alg_none", alg_none_tok),
        ("hs256_confusion", hs256_tok),
        ("missing_kid", missing_kid_tok),
        ("unknown_kid", unknown_kid_tok),
    ] {
        let res = send_me(&app, Some(&format!("Bearer {tok}"))).await;
        assert_problem_json(&res, StatusCode::UNAUTHORIZED);
        let body = json_body(res).await;
        assert_eq!(body["code"], "unauthenticated", "case: {label}");
    }
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn jwks_rotation_and_outage_handling(pool: PgPool) {
    let harness = TestAuthHarness::start().await;
    let app = harness.router_with_pool(pool);

    // Warm up key-1 in moka cache.
    let tok_k1 = mint_rs256_token(Some(KEY_1_ID), &TestJwtClaims::valid("user_rotate"));
    assert_eq!(
        send_me(&app, Some(&format!("Bearer {tok_k1}")))
            .await
            .status(),
        StatusCode::OK
    );

    // Rotate JWKS on the server to include `test-key-2`.
    harness.jwks_server.reset().await;
    Mock::given(method("GET"))
        .and(path("/.well-known/jwks.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "keys": [jwk_json(KEY_1_ID), jwk_json(KEY_2_ID)]
        })))
        .mount(&harness.jwks_server)
        .await;

    tokio::time::sleep(Duration::from_millis(75)).await;
    let tok_k2 = mint_rs256_token(Some(KEY_2_ID), &TestJwtClaims::valid("user_rotate"));
    assert_eq!(
        send_me(&app, Some(&format!("Bearer {tok_k2}")))
            .await
            .status(),
        StatusCode::OK
    );

    // Take JWKS server down (500): cached keys still authenticate cleanly,
    // while uncached keys fail safely with 503 busy without panicking.
    harness.jwks_server.reset().await;
    Mock::given(method("GET"))
        .and(path("/.well-known/jwks.json"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&harness.jwks_server)
        .await;

    tokio::time::sleep(Duration::from_millis(75)).await;
    assert_eq!(
        send_me(&app, Some(&format!("Bearer {tok_k1}")))
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        send_me(&app, Some(&format!("Bearer {tok_k2}")))
            .await
            .status(),
        StatusCode::OK
    );

    let tok_uncached = mint_rs256_token(Some("uncached-kid"), &TestJwtClaims::valid("user_down"));
    let res_down = send_me(&app, Some(&format!("Bearer {tok_uncached}"))).await;
    assert_problem_json(&res_down, StatusCode::SERVICE_UNAVAILABLE);
    let body = json_body(res_down).await;
    assert_eq!(body["code"], "busy");
}
