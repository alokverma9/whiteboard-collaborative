//! Stripe test-mode billing and webhook handlers (`P17-03`, `P17-04`, `S-22`).

use std::time::{SystemTime, UNIX_EPOCH};

use axum::{Json, body::Bytes, extract::State, http::HeaderMap};
use inkroom_core::{
    billing::{BillingSubject, PaidPlan, SubjectType},
    ids::WorkspaceId,
    plans::PlanTier,
};
use inkroom_store::{AuditLogRepo, BillingRepo, WorkspaceRepo};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use time::OffsetDateTime;

use crate::{
    auth::AuthUser,
    error::{AppError, ErrorCode},
    http::AppState,
    validation::{ValidatedJson, map_store_error},
};

const DEFAULT_STRIPE_API_BASE: &str = "https://api.stripe.com/v1";
const WEBHOOK_TOLERANCE_SECS: i64 = 300;

/// Runtime Stripe configuration stored in [`AppState`].
#[derive(Clone)]
pub struct StripeRuntimeConfig {
    /// Stripe secret key (`sk_test_...`).
    pub secret_key: Option<SecretString>,
    /// Stripe webhook signing secret (`whsec_...`).
    pub webhook_secret: Option<SecretString>,
    /// Stripe Price ID for Pro.
    pub price_pro: Option<String>,
    /// Stripe Price ID for Team.
    pub price_team: Option<String>,
    /// Stripe API base URL (overridable in tests).
    pub api_base: String,
    /// Shared HTTP client for Stripe REST calls.
    pub http: reqwest::Client,
}

impl Default for StripeRuntimeConfig {
    fn default() -> Self {
        Self {
            secret_key: None,
            webhook_secret: None,
            price_pro: None,
            price_team: None,
            api_base: DEFAULT_STRIPE_API_BASE.to_owned(),
            http: reqwest::Client::new(),
        }
    }
}

/// Request payload for `POST /api/v1/billing/checkout-session`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CheckoutSessionRequest {
    /// Target paid plan (`pro` or `team`).
    pub plan: PaidPlan,
    /// Billing subject (`user` or `workspace`).
    pub subject: BillingSubject,
}

/// Request payload for `POST /api/v1/billing/portal-session`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortalSessionRequest {
    /// Optional billing subject (defaults to the authenticated user).
    #[serde(default)]
    pub subject: Option<BillingSubject>,
}

/// URL response returned by checkout and portal session endpoints.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BillingUrlResponse {
    /// Redirect URL hosted by Stripe.
    pub url: String,
}

/// Webhook acknowledgement response.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookAckResponse {
    /// Always `true`.
    pub received: bool,
    /// `true` if the event ID had already been processed.
    pub duplicate: bool,
}

#[derive(Debug, Deserialize)]
struct StripeCustomerResponse {
    id: String,
}

#[derive(Debug, Deserialize)]
struct StripeSessionResponse {
    url: String,
}

#[derive(Debug, Deserialize)]
struct StripeWebhookEvent {
    id: String,
    #[serde(rename = "type")]
    event_type: String,
    data: StripeWebhookData,
}

#[derive(Debug, Deserialize)]
struct StripeWebhookData {
    object: serde_json::Value,
}

/// `POST /api/v1/billing/checkout-session`
pub async fn create_checkout_session(
    State(state): State<AppState>,
    auth_user: AuthUser,
    ValidatedJson(body): ValidatedJson<CheckoutSessionRequest>,
) -> Result<Json<BillingUrlResponse>, AppError> {
    let pool = state.require_pool()?;
    let stripe = state.stripe();
    let secret_key = stripe
        .secret_key
        .as_ref()
        .ok_or_else(|| AppError::new(ErrorCode::Busy, "Billing is not configured."))?
        .expose_secret();

    let price_id = match body.plan {
        PaidPlan::Pro => stripe.price_pro.as_deref(),
        PaidPlan::Team => stripe.price_team.as_deref(),
    }
    .ok_or_else(|| AppError::new(ErrorCode::Busy, "Stripe price ID is not configured."))?;

    let quantity = authorize_billing_subject(pool, &auth_user, body.subject).await?;

    let existing_customer = BillingRepo::find_by_subject(pool, body.subject.kind, body.subject.id)
        .await
        .map_err(map_store_error)?;

    let customer_id = if let Some(account) = existing_customer {
        account.stripe_customer_id
    } else {
        let created_id = create_stripe_customer(stripe, secret_key, body.subject).await?;
        BillingRepo::upsert_customer(pool, body.subject.kind, body.subject.id, &created_id)
            .await
            .map_err(map_store_error)?;
        created_id
    };

    let origin = state.public_app_origin();
    let success_url = format!("{origin}/boards?checkout=success");
    let cancel_url = format!("{origin}/pricing?checkout=canceled");
    let subject_type_str = body.subject.kind.as_str();
    let subject_id_str = body.subject.id.to_string();
    let plan_str = body.plan.as_str();
    let qty_str = quantity.to_string();

    let form = [
        ("mode", "subscription"),
        ("customer", customer_id.as_str()),
        ("line_items[0][price]", price_id),
        ("line_items[0][quantity]", qty_str.as_str()),
        ("success_url", success_url.as_str()),
        ("cancel_url", cancel_url.as_str()),
        ("metadata[subject_type]", subject_type_str),
        ("metadata[subject_id]", subject_id_str.as_str()),
        ("metadata[plan]", plan_str),
        (
            "subscription_data[metadata][subject_type]",
            subject_type_str,
        ),
        (
            "subscription_data[metadata][subject_id]",
            subject_id_str.as_str(),
        ),
        ("subscription_data[metadata][plan]", plan_str),
    ];

    let resp = stripe
        .http
        .post(format!("{}/checkout/sessions", stripe.api_base))
        .bearer_auth(secret_key)
        .form(&form)
        .send()
        .await
        .map_err(|err| AppError::Internal(err.into()))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        tracing::error!(%status, body = %text, "stripe checkout session creation failed");
        return Err(AppError::new(
            ErrorCode::Busy,
            "Unable to start checkout session right now.",
        ));
    }

    let session: StripeSessionResponse = resp
        .json()
        .await
        .map_err(|err| AppError::Internal(err.into()))?;

    Ok(Json(BillingUrlResponse { url: session.url }))
}

/// `POST /api/v1/billing/portal-session`
pub async fn create_portal_session(
    State(state): State<AppState>,
    auth_user: AuthUser,
    body: Bytes,
) -> Result<Json<BillingUrlResponse>, AppError> {
    let pool = state.require_pool()?;
    let stripe = state.stripe();
    let secret_key = stripe
        .secret_key
        .as_ref()
        .ok_or_else(|| AppError::new(ErrorCode::Busy, "Billing is not configured."))?
        .expose_secret();

    let parsed: PortalSessionRequest = if body.is_empty() {
        PortalSessionRequest::default()
    } else {
        serde_json::from_slice(&body).map_err(|_| {
            AppError::new(
                ErrorCode::ValidationFailed,
                "Invalid portal session payload.",
            )
        })?
    };

    let subject = parsed.subject.unwrap_or(BillingSubject {
        kind: SubjectType::User,
        id: auth_user.user.id.as_uuid(),
    });

    authorize_billing_subject(pool, &auth_user, subject).await?;

    let account = BillingRepo::find_by_subject(pool, subject.kind, subject.id)
        .await
        .map_err(map_store_error)?
        .ok_or_else(|| AppError::not_found("No billing account found for this subject."))?;

    let return_url = format!("{}/boards", state.public_app_origin());
    let form = [
        ("customer", account.stripe_customer_id.as_str()),
        ("return_url", return_url.as_str()),
    ];

    let resp = stripe
        .http
        .post(format!("{}/billing_portal/sessions", stripe.api_base))
        .bearer_auth(secret_key)
        .form(&form)
        .send()
        .await
        .map_err(|err| AppError::Internal(err.into()))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        tracing::error!(%status, body = %text, "stripe portal session creation failed");
        return Err(AppError::new(
            ErrorCode::Busy,
            "Unable to open billing portal right now.",
        ));
    }

    let session: StripeSessionResponse = resp
        .json()
        .await
        .map_err(|err| AppError::Internal(err.into()))?;

    Ok(Json(BillingUrlResponse { url: session.url }))
}

/// `POST /api/v1/webhooks/stripe`
pub async fn handle_stripe_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<WebhookAckResponse>, AppError> {
    let pool = state.require_pool()?;
    let stripe = state.stripe();
    let webhook_secret = stripe
        .webhook_secret
        .as_ref()
        .ok_or_else(|| AppError::new(ErrorCode::Busy, "Stripe webhook secret is not configured."))?
        .expose_secret();

    let sig_header = headers
        .get("stripe-signature")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| {
            AppError::new(
                ErrorCode::Unauthenticated,
                "Missing Stripe-Signature header.",
            )
        })?;

    let now_secs = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    )
    .unwrap_or(i64::MAX);

    verify_stripe_signature(
        sig_header,
        &body,
        webhook_secret,
        now_secs,
        WEBHOOK_TOLERANCE_SECS,
    )?;

    let event: StripeWebhookEvent = serde_json::from_slice(&body).map_err(|_| {
        AppError::new(
            ErrorCode::ValidationFailed,
            "Invalid Stripe webhook payload.",
        )
    })?;

    let is_new = BillingRepo::record_webhook_event_if_new(pool, &event.id, &event.event_type)
        .await
        .map_err(map_store_error)?;

    if !is_new {
        return Ok(Json(WebhookAckResponse {
            received: true,
            duplicate: true,
        }));
    }

    process_stripe_event(pool, stripe, &event).await?;

    Ok(Json(WebhookAckResponse {
        received: true,
        duplicate: false,
    }))
}

async fn authorize_billing_subject(
    pool: &inkroom_store::PgPool,
    auth_user: &AuthUser,
    subject: BillingSubject,
) -> Result<i64, AppError> {
    match subject.kind {
        SubjectType::User => {
            if subject.id != auth_user.user.id.as_uuid() {
                return Err(AppError::new(
                    ErrorCode::Forbidden,
                    "You can only manage billing for your own account.",
                ));
            }
            Ok(1)
        }
        SubjectType::Workspace => {
            let ws_id = WorkspaceId::from_uuid(subject.id);
            let ws = WorkspaceRepo::find_for_user(pool, ws_id, auth_user.user.id)
                .await
                .map_err(map_store_error)?
                .ok_or_else(|| AppError::not_found("Workspace not found."))?;
            if !ws.role.is_admin() {
                return Err(AppError::new(
                    ErrorCode::Forbidden,
                    "Only workspace admins can manage workspace billing.",
                ));
            }
            Ok(ws.member_count.max(1))
        }
    }
}

async fn create_stripe_customer(
    stripe: &StripeRuntimeConfig,
    secret_key: &str,
    subject: BillingSubject,
) -> Result<String, AppError> {
    let subject_type = subject.kind.as_str();
    let subject_id = subject.id.to_string();
    let form = [
        ("metadata[subject_type]", subject_type),
        ("metadata[subject_id]", subject_id.as_str()),
    ];

    let resp = stripe
        .http
        .post(format!("{}/customers", stripe.api_base))
        .bearer_auth(secret_key)
        .form(&form)
        .send()
        .await
        .map_err(|err| AppError::Internal(err.into()))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        tracing::error!(%status, body = %text, "stripe customer creation failed");
        return Err(AppError::new(
            ErrorCode::Busy,
            "Unable to initialize billing customer right now.",
        ));
    }

    let customer: StripeCustomerResponse = resp
        .json()
        .await
        .map_err(|err| AppError::Internal(err.into()))?;
    Ok(customer.id)
}

async fn process_stripe_event(
    pool: &inkroom_store::PgPool,
    stripe: &StripeRuntimeConfig,
    event: &StripeWebhookEvent,
) -> Result<(), AppError> {
    let obj = &event.data.object;
    match event.event_type.as_str() {
        "checkout.session.completed" => {
            let Some(customer_id) = obj.get("customer").and_then(|v| v.as_str()) else {
                return Ok(());
            };
            let subscription_id = obj.get("subscription").and_then(|v| v.as_str());
            let plan = obj
                .get("metadata")
                .and_then(|m| m.get("plan"))
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<PlanTier>().ok())
                .unwrap_or(PlanTier::Pro);

            if let Some(updated) = BillingRepo::apply_subscription_state(
                pool,
                customer_id,
                subscription_id,
                "active",
                plan,
                None,
            )
            .await
            .map_err(map_store_error)?
            {
                record_workspace_plan_audit(pool, &updated, plan.as_str(), "active").await;
            }
        }
        "customer.subscription.created" | "customer.subscription.updated" => {
            let Some(customer_id) = obj.get("customer").and_then(|v| v.as_str()) else {
                return Ok(());
            };
            let subscription_id = obj.get("id").and_then(|v| v.as_str());
            let status = obj
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("active");
            let current_period_end = obj
                .get("current_period_end")
                .and_then(serde_json::Value::as_i64)
                .and_then(|ts| OffsetDateTime::from_unix_timestamp(ts).ok());

            let plan = resolve_subscription_plan(stripe, obj, status);

            if let Some(updated) = BillingRepo::apply_subscription_state(
                pool,
                customer_id,
                subscription_id,
                status,
                plan,
                current_period_end,
            )
            .await
            .map_err(map_store_error)?
            {
                record_workspace_plan_audit(pool, &updated, plan.as_str(), status).await;
            }
        }
        "customer.subscription.deleted" => {
            let Some(customer_id) = obj.get("customer").and_then(|v| v.as_str()) else {
                return Ok(());
            };
            let subscription_id = obj.get("id").and_then(|v| v.as_str());
            if let Some(updated) = BillingRepo::apply_subscription_state(
                pool,
                customer_id,
                subscription_id,
                "canceled",
                PlanTier::Free,
                None,
            )
            .await
            .map_err(map_store_error)?
            {
                record_workspace_plan_audit(pool, &updated, "free", "canceled").await;
            }
        }
        _ => {}
    }
    Ok(())
}

async fn record_workspace_plan_audit(
    pool: &inkroom_store::PgPool,
    updated: &inkroom_store::BillingAccount,
    plan: &str,
    status: &str,
) {
    if updated.subject_type == SubjectType::Workspace {
        let _ = AuditLogRepo::record(
            pool,
            None,
            Some(WorkspaceId::from_uuid(updated.subject_id)),
            None,
            "billing.plan_changed",
            json!({ "plan": plan, "status": status }),
        )
        .await;
    }
}

fn resolve_subscription_plan(
    stripe: &StripeRuntimeConfig,
    obj: &serde_json::Value,
    status: &str,
) -> PlanTier {
    if !matches!(status, "active" | "trialing" | "past_due") {
        return PlanTier::Free;
    }

    let price_id = obj
        .get("items")
        .and_then(|i| i.get("data"))
        .and_then(|d| d.as_array())
        .and_then(|arr| arr.first())
        .and_then(|item| item.get("price"))
        .and_then(|p| p.get("id"))
        .and_then(|id| id.as_str());

    if let Some(pid) = price_id {
        if stripe.price_pro.as_deref() == Some(pid) {
            return PlanTier::Pro;
        }
        if stripe.price_team.as_deref() == Some(pid) {
            return PlanTier::Team;
        }
    }

    obj.get("metadata")
        .and_then(|m| m.get("plan"))
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<PlanTier>().ok())
        .unwrap_or(PlanTier::Pro)
}

/// Verify Stripe `Stripe-Signature` header (`t=<ts>,v1=<hex_sig>`) with 5-minute tolerance.
pub fn verify_stripe_signature(
    header: &str,
    payload: &[u8],
    secret: &str,
    now_unix_secs: i64,
    tolerance_secs: i64,
) -> Result<(), AppError> {
    let mut timestamp: Option<i64> = None;
    let mut signatures: Vec<&str> = Vec::new();

    for part in header.split(',') {
        let Some((k, v)) = part.trim().split_once('=') else {
            continue;
        };
        match k.trim() {
            "t" => {
                timestamp = v.trim().parse::<i64>().ok();
            }
            "v1" => {
                signatures.push(v.trim());
            }
            _ => {}
        }
    }

    let ts = timestamp.ok_or_else(|| {
        AppError::new(
            ErrorCode::Unauthenticated,
            "Invalid Stripe-Signature timestamp.",
        )
    })?;

    if (now_unix_secs - ts).abs() > tolerance_secs {
        return Err(AppError::new(
            ErrorCode::Unauthenticated,
            "Stripe-Signature timestamp outside tolerance window.",
        ));
    }

    if signatures.is_empty() {
        return Err(AppError::new(
            ErrorCode::Unauthenticated,
            "Missing Stripe-Signature v1 digest.",
        ));
    }

    let mut signed_payload = Vec::with_capacity(32 + payload.len());
    signed_payload.extend_from_slice(ts.to_string().as_bytes());
    signed_payload.push(b'.');
    signed_payload.extend_from_slice(payload);

    let expected = hmac_sha256(secret.as_bytes(), &signed_payload);

    for sig_hex in signatures {
        if let Some(decoded) = decode_hex_32(sig_hex)
            && bool::from(expected.ct_eq(&decoded))
        {
            return Ok(());
        }
    }

    Err(AppError::new(
        ErrorCode::Unauthenticated,
        "Invalid Stripe-Signature digest.",
    ))
}

pub(crate) fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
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

fn decode_hex_32(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let bytes = hex.as_bytes();
    let mut out = [0u8; 32];
    for i in 0..32 {
        let hi = hex_nibble(bytes[2 * i])?;
        let lo = hex_nibble(bytes[2 * i + 1])?;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sign_for_test(secret: &str, ts: i64, body: &[u8]) -> String {
        let mut msg = format!("{ts}.").into_bytes();
        msg.extend_from_slice(body);
        let mac = hmac_sha256(secret.as_bytes(), &msg);
        let mut hex = String::with_capacity(64);
        for b in mac {
            use std::fmt::Write as _;
            let _ = write!(hex, "{b:02x}");
        }
        format!("t={ts},v1={hex}")
    }

    #[test]
    fn valid_signature_passes() {
        let secret = "whsec_test_secret";
        let body = br#"{"id":"evt_1"}"#;
        let header = sign_for_test(secret, 1_700_000_000, body);
        assert!(verify_stripe_signature(&header, body, secret, 1_700_000_120, 300).is_ok());
    }

    #[test]
    fn expired_timestamp_is_rejected() {
        let secret = "whsec_test_secret";
        let body = br#"{"id":"evt_1"}"#;
        let header = sign_for_test(secret, 1_700_000_000, body);
        assert!(verify_stripe_signature(&header, body, secret, 1_700_000_301, 300).is_err());
    }

    #[test]
    fn forged_signature_is_rejected() {
        let header =
            "t=1700000000,v1=0000000000000000000000000000000000000000000000000000000000000000";
        assert!(verify_stripe_signature(header, b"{}", "whsec_test", 1_700_000_000, 300).is_err());
    }
}
