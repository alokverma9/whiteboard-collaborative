//! Account deletion (`DELETE /api/v1/me`) and Clerk `user.deleted` webhook (`P19-06`, `S-27`).

use std::time::{SystemTime, UNIX_EPOCH};

use axum::{
    Json,
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use inkroom_core::ids::UserId;
use inkroom_realtime::queues::CloseReason;
use inkroom_store::{BillingRepo, PgPool, UserRepo};
use secrecy::ExposeSecret;
use serde::Deserialize;
use subtle::ConstantTimeEq;

use crate::{
    auth::AuthUser,
    billing::{WebhookAckResponse, hmac_sha256},
    error::{AppError, ErrorCode},
    http::AppState,
    validation::map_store_error,
};

const WEBHOOK_TOLERANCE_SECS: i64 = 300;

#[derive(Debug, Deserialize)]
struct ClerkWebhookEvent {
    #[serde(rename = "type")]
    event_type: String,
    data: ClerkWebhookData,
}

#[derive(Debug, Deserialize)]
struct ClerkWebhookData {
    id: Option<String>,
}

/// `DELETE /api/v1/me` — soft-delete the authenticated user, scrub PII, and close owned rooms.
pub async fn delete_me(
    State(state): State<AppState>,
    auth_user: AuthUser,
) -> Result<StatusCode, AppError> {
    let pool = state.require_pool()?;
    soft_delete_and_close_rooms(&state, pool, auth_user.user.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/v1/webhooks/clerk` — public Svix-signed webhook handler for `user.deleted`.
pub async fn handle_clerk_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<WebhookAckResponse>, AppError> {
    let pool = state.require_pool()?;
    let webhook_secret = state
        .clerk_webhook_secret()
        .ok_or_else(|| AppError::new(ErrorCode::Busy, "Clerk webhook is not configured."))?
        .expose_secret();

    let svix_id = header_str(&headers, "svix-id")?;
    let svix_timestamp = header_str(&headers, "svix-timestamp")?;
    let svix_signature = header_str(&headers, "svix-signature")?;

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| AppError::Internal(err.into()))?
        .as_secs()
        .try_into()
        .unwrap_or(i64::MAX);

    verify_svix_signature(
        webhook_secret,
        svix_id,
        svix_timestamp,
        svix_signature,
        &body,
        now_secs,
    )?;

    let event: ClerkWebhookEvent = serde_json::from_slice(&body).map_err(|_| {
        AppError::new(
            ErrorCode::ValidationFailed,
            "Invalid Clerk webhook payload.",
        )
    })?;

    let event_key = format!("clerk:{svix_id}");
    let is_new = BillingRepo::record_webhook_event_if_new(pool, &event_key, &event.event_type)
        .await
        .map_err(map_store_error)?;
    if !is_new {
        return Ok(Json(WebhookAckResponse {
            received: true,
            duplicate: true,
        }));
    }

    if event.event_type == "user.deleted"
        && let Some(clerk_user_id) = event
            .data
            .id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        && let Some(user) = UserRepo::find_by_clerk_id(pool, clerk_user_id)
            .await
            .map_err(map_store_error)?
    {
        soft_delete_and_close_rooms(&state, pool, user.id).await?;
    }

    Ok(Json(WebhookAckResponse {
        received: true,
        duplicate: false,
    }))
}

async fn soft_delete_and_close_rooms(
    state: &AppState,
    pool: &PgPool,
    user_id: UserId,
) -> Result<(), AppError> {
    let deleted_boards = UserRepo::soft_delete_account(pool, user_id)
        .await
        .map_err(map_store_error)?;

    if let Some(board_ids) = deleted_boards {
        for board_id in board_ids {
            state
                .rooms()
                .close_room(board_id, CloseReason::BoardNotFoundOrDeleted)
                .await;
        }
    }

    Ok(())
}

fn header_str<'a>(headers: &'a HeaderMap, name: &'static str) -> Result<&'a str, AppError> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            AppError::new(
                ErrorCode::Unauthenticated,
                format!("Missing {name} header."),
            )
        })
}

fn verify_svix_signature(
    secret: &str,
    svix_id: &str,
    svix_timestamp: &str,
    svix_signature: &str,
    payload: &[u8],
    now_secs: i64,
) -> Result<(), AppError> {
    let ts: i64 = svix_timestamp
        .parse()
        .map_err(|_| AppError::new(ErrorCode::Unauthenticated, "Invalid svix-timestamp header."))?;
    if (now_secs - ts).abs() > WEBHOOK_TOLERANCE_SECS {
        return Err(AppError::new(
            ErrorCode::Unauthenticated,
            "Clerk webhook timestamp outside tolerance.",
        ));
    }

    let raw_secret = secret.strip_prefix("whsec_").unwrap_or(secret);
    let key = decode_base64(raw_secret).ok_or_else(|| {
        AppError::new(
            ErrorCode::Unauthenticated,
            "Invalid Clerk webhook signing secret.",
        )
    })?;

    let payload_str = std::str::from_utf8(payload).map_err(|_| {
        AppError::new(
            ErrorCode::ValidationFailed,
            "Webhook payload must be UTF-8.",
        )
    })?;
    let signed_content = format!("{svix_id}.{svix_timestamp}.{payload_str}");
    let expected = hmac_sha256(&key, signed_content.as_bytes());

    for entry in svix_signature.split_whitespace() {
        if let Some(sig_b64) = entry.strip_prefix("v1,")
            && let Some(decoded) = decode_base64(sig_b64)
            && decoded.len() == 32
            && bool::from(expected.ct_eq(decoded.as_slice()))
        {
            return Ok(());
        }
    }

    Err(AppError::new(
        ErrorCode::Unauthenticated,
        "Invalid svix-signature digest.",
    ))
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return None;
    }

    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    for chunk in bytes.as_chunks::<4>().0 {
        let a = b64_val(chunk[0])?;
        let b = b64_val(chunk[1])?;
        out.push((a << 2) | (b >> 4));

        if chunk[2] != b'=' {
            let c = b64_val(chunk[2])?;
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = b64_val(chunk[3])?;
                out.push((c << 6) | d);
            }
        } else if chunk[3] != b'=' {
            return None;
        }
    }
    Some(out)
}

const fn b64_val(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}
