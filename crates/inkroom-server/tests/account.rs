//! Account deletion (`DELETE /api/v1/me`) and Clerk `user.deleted` webhook tests (`P19-06`, `S-27`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::time::{SystemTime, UNIX_EPOCH};

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use http_body_util::BodyExt;
use inkroom_core::board::{BoardVisibility, Role};
use inkroom_server::http::{AppState, build_router_with_state};
use inkroom_store::{BoardRepo, CreateBoard, MemberRepo, PgPool, UserRepo};
use secrecy::SecretString;
use serde_json::json;
use sha2::{Digest, Sha256};
use tower::ServiceExt;

use support::{KEY_1_ID, TestAuthHarness, TestJwtClaims, mint_rs256_token};

fn sign_svix(secret_b64: &str, svix_id: &str, ts: &str, body: &[u8]) -> String {
    let key = decode_b64(secret_b64);
    let body_str = std::str::from_utf8(body).unwrap();
    let msg = format!("{svix_id}.{ts}.{body_str}");
    let mac = hmac_sha256(&key, msg.as_bytes());
    format!("v1,{}", encode_b64(&mac))
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut k_block = [0u8; BLOCK_SIZE];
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
    inner.update(message);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(o_pad);
    outer.update(inner_hash);
    outer.finalize().into()
}

fn encode_b64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn decode_b64(input: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for chunk in input.as_bytes().as_chunks::<4>().0 {
        let val = |b: u8| -> u8 {
            match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => 0,
            }
        };
        let a = val(chunk[0]);
        let b = val(chunk[1]);
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = val(chunk[2]);
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = val(chunk[3]);
                out.push((c << 6) | d);
            }
        }
    }
    out
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn delete_me_requires_auth_and_soft_deletes_user_boards_and_memberships(pool: PgPool) {
    let harness = TestAuthHarness::start().await;
    let app = harness.router_with_pool(pool.clone());

    // Unauthenticated DELETE /api/v1/me -> 401 problem+json
    let unauth_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/me")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth_res.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        unauth_res.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/problem+json"
    );

    // Create two users via /me
    let token_a = mint_rs256_token(Some(KEY_1_ID), &TestJwtClaims::valid("user_delete_a"));
    let token_b = mint_rs256_token(Some(KEY_1_ID), &TestJwtClaims::valid("user_delete_b"));

    let res_a = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/me")
                .header(header::AUTHORIZATION, format!("Bearer {token_a}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_a.status(), StatusCode::OK);

    let res_b = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/me")
                .header(header::AUTHORIZATION, format!("Bearer {token_b}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_b.status(), StatusCode::OK);

    let user_a = UserRepo::find_by_clerk_id(&pool, "user_delete_a")
        .await
        .unwrap()
        .unwrap();
    let user_b = UserRepo::find_by_clerk_id(&pool, "user_delete_b")
        .await
        .unwrap()
        .unwrap();

    let board_a = BoardRepo::create(
        &pool,
        CreateBoard {
            owner_id: user_a.id,
            workspace_id: None,
            title: "User A Board".to_owned(),
            visibility: BoardVisibility::Private,
        },
    )
    .await
    .unwrap();

    let board_b = BoardRepo::create(
        &pool,
        CreateBoard {
            owner_id: user_b.id,
            workspace_id: None,
            title: "User B Board".to_owned(),
            visibility: BoardVisibility::Private,
        },
    )
    .await
    .unwrap();

    MemberRepo::upsert(&pool, board_b.id, user_a.id, Role::Editor, Some(user_b.id))
        .await
        .unwrap();

    // User A deletes their own account -> 204
    let del_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/me")
                .header(header::AUTHORIZATION, format!("Bearer {token_a}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(del_res.status(), StatusCode::NO_CONTENT);

    // Subsequent GET /me with same JWT -> 401 (never resurrected)
    let after_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/me")
                .header(header::AUTHORIZATION, format!("Bearer {token_a}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(after_res.status(), StatusCode::UNAUTHORIZED);

    // Verify PII scrubbed and board soft-deleted
    let row = sqlx::query!(
        r#"SELECT display_name, avatar_url, deleted_at FROM users WHERE id = $1"#,
        user_a.id.as_uuid()
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row.display_name, "Deleted User");
    assert!(row.avatar_url.is_none());
    assert!(row.deleted_at.is_some());

    let board_a_row = sqlx::query!(
        r#"SELECT deleted_at FROM boards WHERE id = $1"#,
        board_a.id.as_uuid()
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(board_a_row.deleted_at.is_some());

    let member_count: i64 = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "count!" FROM board_members WHERE board_id = $1 AND user_id = $2"#,
        board_b.id.as_uuid(),
        user_a.id.as_uuid()
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(member_count, 0);
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn clerk_webhook_verifies_svix_signature_and_handles_user_deleted_idempotently(pool: PgPool) {
    let harness = TestAuthHarness::start().await;
    let secret_b64 = encode_b64(b"inkroom-test-clerk-webhook-key-32b");
    let secret_full = format!("whsec_{secret_b64}");

    let state = AppState::with_pool_and_config(pool.clone(), &harness.config)
        .with_auth(harness.validator())
        .with_clerk_webhook_secret(SecretString::from(secret_full));
    let app = build_router_with_state(&harness.config, state);

    // Provision user via /me
    let token = mint_rs256_token(Some(KEY_1_ID), &TestJwtClaims::valid("user_clerk_hook"));
    let me_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/me")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(me_res.status(), StatusCode::OK);

    let payload = serde_json::to_vec(&json!({
        "type": "user.deleted",
        "data": { "id": "user_clerk_hook", "deleted": true }
    }))
    .unwrap();

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let ts_now = now_secs.to_string();
    let svix_id = "msg_test_clerk_1";

    // 1. Missing headers -> 401
    let missing_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/webhooks/clerk")
                .body(Body::from(payload.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_res.status(), StatusCode::UNAUTHORIZED);

    // 2. Expired timestamp -> 401
    let ts_old = (now_secs - 600).to_string();
    let sig_old = sign_svix(&secret_b64, svix_id, &ts_old, &payload);
    let old_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/webhooks/clerk")
                .header("svix-id", svix_id)
                .header("svix-timestamp", &ts_old)
                .header("svix-signature", &sig_old)
                .body(Body::from(payload.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(old_res.status(), StatusCode::UNAUTHORIZED);

    // 3. Bad signature -> 401
    let bad_sig_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/webhooks/clerk")
                .header("svix-id", svix_id)
                .header("svix-timestamp", &ts_now)
                .header(
                    "svix-signature",
                    "v1,AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
                )
                .body(Body::from(payload.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_sig_res.status(), StatusCode::UNAUTHORIZED);

    // 4. Valid signature -> 200 { received: true, duplicate: false }
    let valid_sig = sign_svix(&secret_b64, svix_id, &ts_now, &payload);
    let ok_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/webhooks/clerk")
                .header("svix-id", svix_id)
                .header("svix-timestamp", &ts_now)
                .header("svix-signature", &valid_sig)
                .body(Body::from(payload.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ok_res.status(), StatusCode::OK);
    let ok_bytes = ok_res.into_body().collect().await.unwrap().to_bytes();
    let ok_json: serde_json::Value = serde_json::from_slice(&ok_bytes).unwrap();
    assert_eq!(ok_json, json!({ "received": true, "duplicate": false }));

    // User is now soft-deleted -> /me returns 401
    let me_after = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/me")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(me_after.status(), StatusCode::UNAUTHORIZED);

    // 5. Replay same svix-id -> 200 { received: true, duplicate: true }
    let replay_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/webhooks/clerk")
                .header("svix-id", svix_id)
                .header("svix-timestamp", &ts_now)
                .header("svix-signature", &valid_sig)
                .body(Body::from(payload))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(replay_res.status(), StatusCode::OK);
    let replay_bytes = replay_res.into_body().collect().await.unwrap().to_bytes();
    let replay_json: serde_json::Value = serde_json::from_slice(&replay_bytes).unwrap();
    assert_eq!(replay_json, json!({ "received": true, "duplicate": true }));
}
