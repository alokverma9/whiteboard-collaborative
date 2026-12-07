//! Phase 04 integration tests: Boards CRUD, pagination, ACL (`authorize()` + 404-over-403),
//! member management, share links (`S-12`), IDOR matrix, input validation (`S-13`), and redeem rate limits.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::num::NonZeroU32;

use axum::{
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use governor::Quota;
use http_body_util::BodyExt;
use inkroom_core::ids::UserId;
use inkroom_store::PgPool;
use serde_json::json;
use tower::ServiceExt;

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

async fn assert_problem(
    res: axum::response::Response,
    expected_status: StatusCode,
    expected_code: &str,
) -> serde_json::Value {
    assert_eq!(res.status(), expected_status);
    assert_eq!(
        res.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/problem+json"
    );
    let body = read_json(res).await;
    assert_eq!(body["status"], expected_status.as_u16());
    assert_eq!(body["code"], expected_code);
    assert_eq!(
        body["type"],
        format!("https://inkroom.dev/errors/{expected_code}")
    );
    assert!(body["requestId"].is_string());
    body
}

async fn provision_user(app: &axum::Router, bearer: &str) -> UserId {
    let res = send(app, Method::GET, "/api/v1/me", Some(bearer), None).await;
    assert_eq!(res.status(), StatusCode::OK);
    let body = read_json(res).await;
    body["id"].as_str().unwrap().parse().unwrap()
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn boards_crud_pagination_soft_delete_and_free_limit(pool: PgPool) {
    let harness = TestAuthHarness::start().await;
    let app = harness.router_with_pool(pool);
    let alice = token_for("clerk_alice_crud", "Alice");

    // Create 3 boards (Free limit = 3). Check NFC normalization on title.
    let res1 = send(
        &app,
        Method::POST,
        "/api/v1/boards",
        Some(&alice),
        Some(json!({ "title": "  Design\u{0065}\u{0301} Board 1  " })),
    )
    .await;
    assert_eq!(res1.status(), StatusCode::CREATED);
    let b1 = read_json(res1).await;
    assert_eq!(b1["title"], "Design\u{00e9} Board 1");
    assert_eq!(b1["myRole"], "owner");
    assert_eq!(b1["visibility"], "private");
    assert_eq!(b1["objectCount"], 0);
    assert!(b1["createdAt"].is_string());
    assert!(b1["updatedAt"].is_string());

    let res2 = send(
        &app,
        Method::POST,
        "/api/v1/boards",
        Some(&alice),
        Some(json!({ "title": "Board 2" })),
    )
    .await;
    assert_eq!(res2.status(), StatusCode::CREATED);

    let res3 = send(
        &app,
        Method::POST,
        "/api/v1/boards",
        Some(&alice),
        Some(json!({ "title": "Board 3" })),
    )
    .await;
    assert_eq!(res3.status(), StatusCode::CREATED);
    let b3 = read_json(res3).await;
    let b3_id = b3["id"].as_str().unwrap();

    // 4th board hits Free limit -> 402 plan_limit_reached.
    let res4 = send(
        &app,
        Method::POST,
        "/api/v1/boards",
        Some(&alice),
        Some(json!({ "title": "Board 4" })),
    )
    .await;
    assert_problem(res4, StatusCode::PAYMENT_REQUIRED, "plan_limit_reached").await;

    // Cursor pagination (limit=2 -> 2 items + cursor -> 1 item + null).
    let page1_res = send(
        &app,
        Method::GET,
        "/api/v1/boards?scope=owned&limit=2",
        Some(&alice),
        None,
    )
    .await;
    assert_eq!(page1_res.status(), StatusCode::OK);
    let page1 = read_json(page1_res).await;
    assert_eq!(page1["items"].as_array().unwrap().len(), 2);
    let cursor = page1["nextCursor"].as_str().unwrap();

    let page2_res = send(
        &app,
        Method::GET,
        &format!("/api/v1/boards?scope=owned&limit=2&cursor={cursor}"),
        Some(&alice),
        None,
    )
    .await;
    assert_eq!(page2_res.status(), StatusCode::OK);
    let page2 = read_json(page2_res).await;
    assert_eq!(page2["items"].as_array().unwrap().len(), 1);
    assert!(page2["nextCursor"].is_null());

    // GET & PATCH /boards/{id}
    let get_res = send(
        &app,
        Method::GET,
        &format!("/api/v1/boards/{b3_id}"),
        Some(&alice),
        None,
    )
    .await;
    assert_eq!(get_res.status(), StatusCode::OK);

    let patch_res = send(
        &app,
        Method::PATCH,
        &format!("/api/v1/boards/{b3_id}"),
        Some(&alice),
        Some(json!({ "title": "Board 3 Renamed", "visibility": "link_view" })),
    )
    .await;
    assert_eq!(patch_res.status(), StatusCode::OK);
    let patched = read_json(patch_res).await;
    assert_eq!(patched["title"], "Board 3 Renamed");
    assert_eq!(patched["visibility"], "link_view");

    // DELETE soft-deletes -> subsequent GET returns 404, and slot is freed for a new board.
    let del_res = send(
        &app,
        Method::DELETE,
        &format!("/api/v1/boards/{b3_id}"),
        Some(&alice),
        None,
    )
    .await;
    assert_eq!(del_res.status(), StatusCode::NO_CONTENT);

    let after_del = send(
        &app,
        Method::GET,
        &format!("/api/v1/boards/{b3_id}"),
        Some(&alice),
        None,
    )
    .await;
    assert_problem(after_del, StatusCode::NOT_FOUND, "not_found").await;

    let res_new = send(
        &app,
        Method::POST,
        "/api/v1/boards",
        Some(&alice),
        Some(json!({ "title": "Board 4 Allowed" })),
    )
    .await;
    assert_eq!(res_new.status(), StatusCode::CREATED);
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn members_limit_role_updates_and_self_leave(pool: PgPool) {
    let harness = TestAuthHarness::start().await;
    let app = harness.router_with_pool(pool);

    let alice = token_for("clerk_alice_mem", "Alice");
    let bob = token_for("clerk_bob_mem", "Bob");
    let carol = token_for("clerk_carol_mem", "Carol");
    let dave = token_for("clerk_dave_mem", "Dave");

    let alice_id = provision_user(&app, &alice).await;
    let bob_id = provision_user(&app, &bob).await;
    let carol_id = provision_user(&app, &carol).await;
    let dave_id = provision_user(&app, &dave).await;

    let create_res = send(
        &app,
        Method::POST,
        "/api/v1/boards",
        Some(&alice),
        Some(json!({ "title": "Team Board" })),
    )
    .await;
    let board_id = read_json(create_res).await["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Add Bob (viewer) and Carol (editor) -> total 3 members (Free collaborator limit = 3).
    let put_bob = send(
        &app,
        Method::PUT,
        &format!("/api/v1/boards/{board_id}/members/{bob_id}"),
        Some(&alice),
        Some(json!({ "role": "viewer" })),
    )
    .await;
    assert_eq!(put_bob.status(), StatusCode::OK);
    assert_eq!(read_json(put_bob).await["role"], "viewer");

    let put_carol = send(
        &app,
        Method::PUT,
        &format!("/api/v1/boards/{board_id}/members/{carol_id}"),
        Some(&alice),
        Some(json!({ "role": "editor" })),
    )
    .await;
    assert_eq!(put_carol.status(), StatusCode::OK);

    // Updating Bob's role when board is already at cap succeeds (does not add a new seat).
    let upgrade_bob = send(
        &app,
        Method::PUT,
        &format!("/api/v1/boards/{board_id}/members/{bob_id}"),
        Some(&alice),
        Some(json!({ "role": "editor" })),
    )
    .await;
    assert_eq!(upgrade_bob.status(), StatusCode::OK);
    assert_eq!(read_json(upgrade_bob).await["role"], "editor");

    // Adding Dave as 4th member hits Free collaborator limit -> 402 plan_limit_reached.
    let put_dave = send(
        &app,
        Method::PUT,
        &format!("/api/v1/boards/{board_id}/members/{dave_id}"),
        Some(&alice),
        Some(json!({ "role": "viewer" })),
    )
    .await;
    assert_problem(put_dave, StatusCode::PAYMENT_REQUIRED, "plan_limit_reached").await;

    // Owner cannot be demoted or self-leave.
    let demote_owner = send(
        &app,
        Method::PUT,
        &format!("/api/v1/boards/{board_id}/members/{alice_id}"),
        Some(&alice),
        Some(json!({ "role": "editor" })),
    )
    .await;
    assert_problem(demote_owner, StatusCode::CONFLICT, "conflict").await;

    let owner_leave = send(
        &app,
        Method::DELETE,
        &format!("/api/v1/boards/{board_id}/members/{alice_id}"),
        Some(&alice),
        None,
    )
    .await;
    assert_problem(owner_leave, StatusCode::CONFLICT, "conflict").await;

    // List members returns 3 entries with camelCase profile fields.
    let list_res = send(
        &app,
        Method::GET,
        &format!("/api/v1/boards/{board_id}/members"),
        Some(&bob),
        None,
    )
    .await;
    assert_eq!(list_res.status(), StatusCode::OK);
    let members = read_json(list_res).await;
    assert_eq!(members.as_array().unwrap().len(), 3);

    // Carol can self-leave; afterward she gets 404 on the board.
    let self_leave = send(
        &app,
        Method::DELETE,
        &format!("/api/v1/boards/{board_id}/members/{carol_id}"),
        Some(&carol),
        None,
    )
    .await;
    assert_eq!(self_leave.status(), StatusCode::NO_CONTENT);

    let carol_after = send(
        &app,
        Method::GET,
        &format!("/api/v1/boards/{board_id}"),
        Some(&carol),
        None,
    )
    .await;
    assert_problem(carol_after, StatusCode::NOT_FOUND, "not_found").await;
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn share_links_hashing_uniform_failures_and_redeem_rate_limit(pool: PgPool) {
    let harness = TestAuthHarness::start().await;
    let app = harness.router_with_pool_and_redeem_quota(
        pool.clone(),
        Quota::per_minute(NonZeroU32::new(6).unwrap()),
    );

    let alice = token_for("clerk_alice_sl", "Alice");
    let bob = token_for("clerk_bob_sl", "Bob");
    let carol = token_for("clerk_carol_sl", "Carol");
    let dave = token_for("clerk_dave_sl", "Dave");
    let _ = provision_user(&app, &bob).await;
    let _ = provision_user(&app, &carol).await;
    let _ = provision_user(&app, &dave).await;

    let board_res = send(
        &app,
        Method::POST,
        "/api/v1/boards",
        Some(&alice),
        Some(json!({ "title": "Shared Canvas" })),
    )
    .await;
    let board_id = read_json(board_res).await["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Create share link (maxUses = 1, editor).
    let link_res = send(
        &app,
        Method::POST,
        &format!("/api/v1/boards/{board_id}/share-links"),
        Some(&alice),
        Some(json!({ "role": "editor", "expiresInSeconds": 3600, "maxUses": 1 })),
    )
    .await;
    assert_eq!(link_res.status(), StatusCode::CREATED);
    let link_json = read_json(link_res).await;
    let link_id = link_json["id"].as_str().unwrap().to_owned();
    let token = link_json["token"].as_str().unwrap().to_owned();
    assert_eq!(token.len(), 43); // 256-bit base64url without padding
    assert_eq!(link_json["url"], format!("http://localhost:5173/s/{token}"));

    // Database never stores plaintext token.
    let stored_hash_len: i32 =
        sqlx::query_scalar("SELECT octet_length(token_hash) FROM share_links WHERE id = $1::uuid")
            .bind(&link_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored_hash_len, 32);

    // GET /share-links returns metadata only (no token or tokenHash).
    let list_res = send(
        &app,
        Method::GET,
        &format!("/api/v1/boards/{board_id}/share-links"),
        Some(&alice),
        None,
    )
    .await;
    assert_eq!(list_res.status(), StatusCode::OK);
    let list_json = read_json(list_res).await;
    let first = &list_json.as_array().unwrap()[0];
    assert!(first.get("token").is_none());
    assert!(first.get("tokenHash").is_none());
    assert_eq!(first["role"], "editor");

    // Bob redeems successfully.
    let bob_redeem = send(
        &app,
        Method::POST,
        "/api/v1/share-links/redeem",
        Some(&bob),
        Some(json!({ "token": token })),
    )
    .await;
    assert_eq!(bob_redeem.status(), StatusCode::OK);
    let bob_board = read_json(bob_redeem).await;
    assert_eq!(bob_board["id"], board_id);
    assert_eq!(bob_board["myRole"], "editor");

    // Exhausted link, nonexistent link, and revoked link must return identical 404 body (S-12).
    let exhausted_err = assert_problem(
        send(
            &app,
            Method::POST,
            "/api/v1/share-links/redeem",
            Some(&carol),
            Some(json!({ "token": token })),
        )
        .await,
        StatusCode::NOT_FOUND,
        "not_found",
    )
    .await;

    let bogus_err = assert_problem(
        send(
            &app,
            Method::POST,
            "/api/v1/share-links/redeem",
            Some(&carol),
            Some(json!({ "token": "totally-nonexistent-token-value-12345" })),
        )
        .await,
        StatusCode::NOT_FOUND,
        "not_found",
    )
    .await;

    // Create a second link, revoke it, and check redeem yields identical 404.
    let link2_res = send(
        &app,
        Method::POST,
        &format!("/api/v1/boards/{board_id}/share-links"),
        Some(&alice),
        Some(json!({ "role": "viewer" })),
    )
    .await;
    let link2 = read_json(link2_res).await;
    let revoke_res = send(
        &app,
        Method::DELETE,
        &format!(
            "/api/v1/boards/{board_id}/share-links/{}",
            link2["id"].as_str().unwrap()
        ),
        Some(&alice),
        None,
    )
    .await;
    assert_eq!(revoke_res.status(), StatusCode::NO_CONTENT);

    let revoked_err = assert_problem(
        send(
            &app,
            Method::POST,
            "/api/v1/share-links/redeem",
            Some(&carol),
            Some(json!({ "token": link2["token"].as_str().unwrap() })),
        )
        .await,
        StatusCode::NOT_FOUND,
        "not_found",
    )
    .await;

    // Uniform error shape & detail (ignoring requestId).
    for (field, expected) in [
        ("type", &exhausted_err["type"]),
        ("title", &exhausted_err["title"]),
        ("status", &exhausted_err["status"]),
        ("code", &exhausted_err["code"]),
        ("detail", &exhausted_err["detail"]),
    ] {
        assert_eq!(&bogus_err[field], expected, "mismatch on {field}");
        assert_eq!(&revoked_err[field], expected, "mismatch on {field}");
    }

    // Expired link and soft-deleted board link also return the identical 404.
    let link3_res = send(
        &app,
        Method::POST,
        &format!("/api/v1/boards/{board_id}/share-links"),
        Some(&alice),
        Some(json!({ "role": "viewer", "expiresInSeconds": 3600 })),
    )
    .await;
    let link3 = read_json(link3_res).await;
    sqlx::query(
        "UPDATE share_links SET expires_at = now() - interval '1 minute' WHERE id = $1::uuid",
    )
    .bind(link3["id"].as_str().unwrap())
    .execute(&pool)
    .await
    .unwrap();
    let expired_err = assert_problem(
        send(
            &app,
            Method::POST,
            "/api/v1/share-links/redeem",
            Some(&dave),
            Some(json!({ "token": link3["token"].as_str().unwrap() })),
        )
        .await,
        StatusCode::NOT_FOUND,
        "not_found",
    )
    .await;
    assert_eq!(expired_err["detail"], exhausted_err["detail"]);

    let link4_res = send(
        &app,
        Method::POST,
        &format!("/api/v1/boards/{board_id}/share-links"),
        Some(&alice),
        Some(json!({ "role": "viewer" })),
    )
    .await;
    let link4 = read_json(link4_res).await;
    assert_eq!(
        send(
            &app,
            Method::DELETE,
            &format!("/api/v1/boards/{board_id}"),
            Some(&alice),
            None,
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let deleted_board_err = assert_problem(
        send(
            &app,
            Method::POST,
            "/api/v1/share-links/redeem",
            Some(&dave),
            Some(json!({ "token": link4["token"].as_str().unwrap() })),
        )
        .await,
        StatusCode::NOT_FOUND,
        "not_found",
    )
    .await;
    assert_eq!(deleted_board_err["detail"], exhausted_err["detail"]);

    // Per-user rate limit on /share-links/redeem (quota = 6/min; Carol used 3 so far -> 4,5,6 pass, 7th hits 429).
    for _ in 0..3 {
        let r = send(
            &app,
            Method::POST,
            "/api/v1/share-links/redeem",
            Some(&carol),
            Some(json!({ "token": "another-missing-token" })),
        )
        .await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
    }

    let rate_limited = send(
        &app,
        Method::POST,
        "/api/v1/share-links/redeem",
        Some(&carol),
        Some(json!({ "token": "another-missing-token" })),
    )
    .await;
    assert!(rate_limited.headers().contains_key(header::RETRY_AFTER));
    let retry_after: u64 = rate_limited
        .headers()
        .get(header::RETRY_AFTER)
        .unwrap()
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(retry_after >= 1);
    assert_problem(rate_limited, StatusCode::TOO_MANY_REQUESTS, "rate_limited").await;

    // Dave has his own per-user rate-limit bucket and is unaffected.
    let dave_res = send(
        &app,
        Method::POST,
        "/api/v1/share-links/redeem",
        Some(&dave),
        Some(json!({ "token": "another-missing-token" })),
    )
    .await;
    assert_eq!(dave_res.status(), StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn idor_404_over_403_and_role_forbidden_on_every_endpoint(pool: PgPool) {
    let harness = TestAuthHarness::start().await;
    let app = harness.router_with_pool(pool);

    let owner = token_for("clerk_owner_idor", "Owner");
    let editor = token_for("clerk_editor_idor", "Editor");
    let viewer = token_for("clerk_viewer_idor", "Viewer");
    let outsider = token_for("clerk_outsider_idor", "Outsider");

    let editor_id = provision_user(&app, &editor).await;
    let viewer_id = provision_user(&app, &viewer).await;
    let outsider_id = provision_user(&app, &outsider).await;

    let board_a_res = send(
        &app,
        Method::POST,
        "/api/v1/boards",
        Some(&owner),
        Some(json!({ "title": "Owner Private Board" })),
    )
    .await;
    let board_a_id = read_json(board_a_res).await["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let board_b_res = send(
        &app,
        Method::POST,
        "/api/v1/boards",
        Some(&outsider),
        Some(json!({ "title": "Outsider Board" })),
    )
    .await;
    let board_b_id = read_json(board_b_res).await["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Add editor and viewer to Board A, and create a share link on Board A + Board B.
    send(
        &app,
        Method::PUT,
        &format!("/api/v1/boards/{board_a_id}/members/{editor_id}"),
        Some(&owner),
        Some(json!({ "role": "editor" })),
    )
    .await;
    send(
        &app,
        Method::PUT,
        &format!("/api/v1/boards/{board_a_id}/members/{viewer_id}"),
        Some(&owner),
        Some(json!({ "role": "viewer" })),
    )
    .await;

    let link_a = read_json(
        send(
            &app,
            Method::POST,
            &format!("/api/v1/boards/{board_a_id}/share-links"),
            Some(&owner),
            Some(json!({ "role": "viewer" })),
        )
        .await,
    )
    .await;
    let link_a_id = link_a["id"].as_str().unwrap();

    // 1. Unauthenticated requests -> 401 unauthenticated across all Phase 04 routes.
    for (method, path, body) in [
        (Method::GET, "/api/v1/boards".to_owned(), None),
        (
            Method::POST,
            "/api/v1/boards".to_owned(),
            Some(json!({ "title": "X" })),
        ),
        (Method::GET, format!("/api/v1/boards/{board_a_id}"), None),
        (
            Method::PATCH,
            format!("/api/v1/boards/{board_a_id}"),
            Some(json!({ "title": "X" })),
        ),
        (Method::DELETE, format!("/api/v1/boards/{board_a_id}"), None),
        (
            Method::GET,
            format!("/api/v1/boards/{board_a_id}/members"),
            None,
        ),
        (
            Method::PUT,
            format!("/api/v1/boards/{board_a_id}/members/{outsider_id}"),
            Some(json!({ "role": "viewer" })),
        ),
        (
            Method::DELETE,
            format!("/api/v1/boards/{board_a_id}/members/{viewer_id}"),
            None,
        ),
        (
            Method::POST,
            format!("/api/v1/boards/{board_a_id}/share-links"),
            Some(json!({ "role": "viewer" })),
        ),
        (
            Method::GET,
            format!("/api/v1/boards/{board_a_id}/share-links"),
            None,
        ),
        (
            Method::DELETE,
            format!("/api/v1/boards/{board_a_id}/share-links/{link_a_id}"),
            None,
        ),
        (
            Method::POST,
            "/api/v1/share-links/redeem".to_owned(),
            Some(json!({ "token": "abc" })),
        ),
    ] {
        let res = send(&app, method, &path, None, body).await;
        assert_problem(res, StatusCode::UNAUTHORIZED, "unauthenticated").await;
    }

    // 2. Outsider (non-member) -> 404 not_found on EVERY board/member/share-link endpoint (404-over-403).
    for (method, path, body) in [
        (Method::GET, format!("/api/v1/boards/{board_a_id}"), None),
        (
            Method::PATCH,
            format!("/api/v1/boards/{board_a_id}"),
            Some(json!({ "title": "Hacked" })),
        ),
        (Method::DELETE, format!("/api/v1/boards/{board_a_id}"), None),
        (
            Method::GET,
            format!("/api/v1/boards/{board_a_id}/members"),
            None,
        ),
        (
            Method::PUT,
            format!("/api/v1/boards/{board_a_id}/members/{outsider_id}"),
            Some(json!({ "role": "editor" })),
        ),
        (
            Method::DELETE,
            format!("/api/v1/boards/{board_a_id}/members/{viewer_id}"),
            None,
        ),
        (
            Method::DELETE,
            format!("/api/v1/boards/{board_a_id}/members/{outsider_id}"),
            None,
        ),
        (
            Method::POST,
            format!("/api/v1/boards/{board_a_id}/share-links"),
            Some(json!({ "role": "editor" })),
        ),
        (
            Method::GET,
            format!("/api/v1/boards/{board_a_id}/share-links"),
            None,
        ),
        (
            Method::DELETE,
            format!("/api/v1/boards/{board_a_id}/share-links/{link_a_id}"),
            None,
        ),
        // Cross-board link IDOR: Outsider owns Board B, tries to revoke Board A's link via Board B.
        (
            Method::DELETE,
            format!("/api/v1/boards/{board_b_id}/share-links/{link_a_id}"),
            None,
        ),
    ] {
        let res = send(&app, method, &path, Some(&outsider), body).await;
        assert_problem(res, StatusCode::NOT_FOUND, "not_found").await;
    }

    // 3. Existing Viewer & Editor -> 403 forbidden on owner-only endpoints.
    for caller in [&viewer, &editor] {
        for (method, path, body) in [
            (
                Method::PATCH,
                format!("/api/v1/boards/{board_a_id}"),
                Some(json!({ "title": "Nope" })),
            ),
            (Method::DELETE, format!("/api/v1/boards/{board_a_id}"), None),
            (
                Method::PUT,
                format!("/api/v1/boards/{board_a_id}/members/{outsider_id}"),
                Some(json!({ "role": "viewer" })),
            ),
            (
                Method::POST,
                format!("/api/v1/boards/{board_a_id}/share-links"),
                Some(json!({ "role": "viewer" })),
            ),
            (
                Method::GET,
                format!("/api/v1/boards/{board_a_id}/share-links"),
                None,
            ),
            (
                Method::DELETE,
                format!("/api/v1/boards/{board_a_id}/share-links/{link_a_id}"),
                None,
            ),
        ] {
            let res = send(&app, method, &path, Some(caller), body).await;
            assert_problem(res, StatusCode::FORBIDDEN, "forbidden").await;
        }
    }

    // Viewer cannot remove Editor; Editor cannot remove Viewer.
    let v_del_e = send(
        &app,
        Method::DELETE,
        &format!("/api/v1/boards/{board_a_id}/members/{editor_id}"),
        Some(&viewer),
        None,
    )
    .await;
    assert_problem(v_del_e, StatusCode::FORBIDDEN, "forbidden").await;

    let e_del_v = send(
        &app,
        Method::DELETE,
        &format!("/api/v1/boards/{board_a_id}/members/{viewer_id}"),
        Some(&editor),
        None,
    )
    .await;
    assert_problem(e_del_v, StatusCode::FORBIDDEN, "forbidden").await;
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn validation_rejects_unknown_fields_bad_lengths_and_invalid_ids(pool: PgPool) {
    let harness = TestAuthHarness::start().await;
    let app = harness.router_with_pool(pool);
    let alice = token_for("clerk_alice_val", "Alice");
    let alice_id = provision_user(&app, &alice).await;

    let board_res = send(
        &app,
        Method::POST,
        "/api/v1/boards",
        Some(&alice),
        Some(json!({ "title": "Valid Board" })),
    )
    .await;
    let board_id = read_json(board_res).await["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Unknown JSON fields rejected (`deny_unknown_fields`) -> 422 validation_failed.
    for (method, path, body) in [
        (
            Method::POST,
            "/api/v1/boards".to_owned(),
            json!({ "title": "Ok", "extra": 1 }),
        ),
        (
            Method::PATCH,
            format!("/api/v1/boards/{board_id}"),
            json!({ "title": "Ok", "ownerId": alice_id }),
        ),
        (
            Method::PUT,
            format!("/api/v1/boards/{board_id}/members/{alice_id}"),
            json!({ "role": "viewer", "extra": true }),
        ),
        (
            Method::POST,
            format!("/api/v1/boards/{board_id}/share-links"),
            json!({ "role": "viewer", "unexpected": "x" }),
        ),
        (
            Method::POST,
            "/api/v1/share-links/redeem".to_owned(),
            json!({ "token": "abc", "role": "owner" }),
        ),
    ] {
        let res = send(&app, method, &path, Some(&alice), Some(body)).await;
        assert_problem(res, StatusCode::UNPROCESSABLE_ENTITY, "validation_failed").await;
    }

    // Title lengths, control characters, empty patch, invalid roles, invalid bounds -> 422.
    let too_long = "a".repeat(121);
    for bad_title in ["", "   ", "\t\n", "bad\ntitle", too_long.as_str()] {
        let res = send(
            &app,
            Method::POST,
            "/api/v1/boards",
            Some(&alice),
            Some(json!({ "title": bad_title })),
        )
        .await;
        assert_problem(res, StatusCode::UNPROCESSABLE_ENTITY, "validation_failed").await;
    }

    let empty_patch = send(
        &app,
        Method::PATCH,
        &format!("/api/v1/boards/{board_id}"),
        Some(&alice),
        Some(json!({})),
    )
    .await;
    assert_problem(
        empty_patch,
        StatusCode::UNPROCESSABLE_ENTITY,
        "validation_failed",
    )
    .await;

    let owner_role_link = send(
        &app,
        Method::POST,
        &format!("/api/v1/boards/{board_id}/share-links"),
        Some(&alice),
        Some(json!({ "role": "owner" })),
    )
    .await;
    assert_problem(
        owner_role_link,
        StatusCode::UNPROCESSABLE_ENTITY,
        "validation_failed",
    )
    .await;

    let bad_expiry = send(
        &app,
        Method::POST,
        &format!("/api/v1/boards/{board_id}/share-links"),
        Some(&alice),
        Some(json!({ "role": "viewer", "expiresInSeconds": 0 })),
    )
    .await;
    assert_problem(
        bad_expiry,
        StatusCode::UNPROCESSABLE_ENTITY,
        "validation_failed",
    )
    .await;

    let bad_max_uses = send(
        &app,
        Method::POST,
        &format!("/api/v1/boards/{board_id}/share-links"),
        Some(&alice),
        Some(json!({ "role": "viewer", "maxUses": 0 })),
    )
    .await;
    assert_problem(
        bad_max_uses,
        StatusCode::UNPROCESSABLE_ENTITY,
        "validation_failed",
    )
    .await;

    // Invalid UUIDs in path and invalid query params -> 422 validation_failed.
    for (method, path, body) in [
        (Method::GET, "/api/v1/boards/not-a-uuid".to_owned(), None),
        (
            Method::GET,
            "/api/v1/boards/not-a-uuid/members".to_owned(),
            None,
        ),
        (
            Method::PUT,
            format!("/api/v1/boards/{board_id}/members/not-a-uuid"),
            Some(json!({ "role": "viewer" })),
        ),
        (
            Method::DELETE,
            format!("/api/v1/boards/{board_id}/members/not-a-uuid"),
            None,
        ),
        (
            Method::DELETE,
            format!("/api/v1/boards/{board_id}/share-links/not-a-uuid"),
            None,
        ),
    ] {
        let res = send(&app, method, &path, Some(&alice), body).await;
        assert_problem(res, StatusCode::UNPROCESSABLE_ENTITY, "validation_failed").await;
    }

    for bad_query in [
        "/api/v1/boards?scope=invalid",
        "/api/v1/boards?limit=0",
        "/api/v1/boards?limit=101",
        "/api/v1/boards?cursor=not_valid",
        "/api/v1/boards?extra=1",
    ] {
        let res = send(&app, Method::GET, bad_query, Some(&alice), None).await;
        assert_problem(res, StatusCode::UNPROCESSABLE_ENTITY, "validation_failed").await;
    }
}
