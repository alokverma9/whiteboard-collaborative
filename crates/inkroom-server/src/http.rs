//! HTTP router, operational/static endpoints, and security middleware layers.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, MatchedPath, Request, State},
    http::{HeaderName, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::Response,
    routing::{delete, get, post, put},
};
use governor::{Quota, RateLimiter};
use inkroom_core::{
    ids::UserId,
    plans::{PlanLimits, PlanTier, all_plans},
};
use inkroom_realtime::room::{RoomConfig, RoomRegistry};
use inkroom_store::{BlobStore, PgPool, UserRepo, check_health, connect_pool_lazy};
use secrecy::{ExposeSecret, SecretString};
use serde::Serialize;
use tower::ServiceBuilder;
use tower_http::{
    catch_panic::CatchPanicLayer,
    compression::CompressionLayer,
    cors::{AllowOrigin, CorsLayer},
    limit::RequestBodyLimitLayer,
    request_id::{PropagateRequestIdLayer, RequestId, SetRequestIdLayer},
    sensitive_headers::{SetSensitiveRequestHeadersLayer, SetSensitiveResponseHeadersLayer},
    set_header::SetResponseHeaderLayer,
    timeout::TimeoutLayer,
    trace::TraceLayer,
};

use crate::{
    account::{delete_me, handle_clerk_webhook},
    auth::{AuthUser, JwksClient, JwksConfig, JwtValidator},
    billing::{
        StripeRuntimeConfig, create_checkout_session, create_portal_session, handle_stripe_webhook,
    },
    boards::{create_board, delete_board, get_board, list_boards, patch_board},
    config::Config,
    error::{
        AppError, ErrorCode, fallback_404, fallback_405, handle_panic, normalize_problem_responses,
    },
    exports::export_board,
    members::{delete_member, list_members, put_member},
    persistence::ServerRoomPersistence,
    share_links::{
        RedeemRateLimiter, create_share_link, default_redeem_limiter, list_share_links,
        redeem_share_link, revoke_share_link,
    },
    telemetry::{SafeMakeRequestId, X_REQUEST_ID, redact_uri, sensitive_header_list},
    versions::{create_version, get_version_snapshot, list_versions, restore_version},
    workspaces::{
        create_workspace, delete_workspace_member, get_workspace, list_audit_log, list_workspaces,
        put_workspace_member,
    },
    ws_gateway::{IpConnectionTracker, ws_router},
    ws_tickets::{WsTicketService, issue_ws_ticket},
};

const DEFAULT_PUBLIC_APP_ORIGIN: &str = "http://localhost:5173";
const DEFAULT_EXPORT_CONCURRENCY: usize = 4;

/// Shared application state attached to HTTP route handlers.
#[derive(Clone)]
pub struct AppState {
    db_pool: Option<PgPool>,
    blob_store: Option<BlobStore>,
    health_check_timeout: Duration,
    auth: Option<JwtValidator>,
    public_app_origin: String,
    allowed_origins: Arc<Vec<String>>,
    redeem_limiter: Arc<RedeemRateLimiter>,
    ws_tickets: Arc<WsTicketService>,
    rooms: Arc<RoomRegistry>,
    ip_tracker: Arc<IpConnectionTracker>,
    export_semaphore: Arc<tokio::sync::Semaphore>,
    stripe: StripeRuntimeConfig,
    clerk_webhook_secret: Option<SecretString>,
}

impl AppState {
    /// Create application state backed by a live `PostgreSQL` pool.
    pub fn with_pool(db_pool: PgPool, health_check_timeout: Duration) -> Self {
        let blob_store = BlobStore::in_memory();
        let persistence = Arc::new(ServerRoomPersistence::new(
            db_pool.clone(),
            blob_store.clone(),
        ));
        Self {
            db_pool: Some(db_pool),
            blob_store: Some(blob_store),
            health_check_timeout,
            auth: None,
            public_app_origin: DEFAULT_PUBLIC_APP_ORIGIN.to_owned(),
            allowed_origins: Arc::new(vec![DEFAULT_PUBLIC_APP_ORIGIN.to_owned()]),
            redeem_limiter: default_redeem_limiter(),
            ws_tickets: Arc::new(WsTicketService::with_defaults()),
            rooms: RoomRegistry::with_persistence(RoomConfig::default(), persistence),
            ip_tracker: IpConnectionTracker::new(20),
            export_semaphore: Arc::new(tokio::sync::Semaphore::new(DEFAULT_EXPORT_CONCURRENCY)),
            stripe: StripeRuntimeConfig::default(),
            clerk_webhook_secret: None,
        }
    }

    /// Create application state backed by a live `PostgreSQL` pool and [`Config`].
    pub fn with_pool_and_config(db_pool: PgPool, config: &Config) -> Self {
        let blob_store = match BlobStore::from_url(&config.blob_store_url) {
            Ok(store) => Some(store),
            Err(err) => {
                tracing::error!(error = %err, "failed to initialize blob store");
                None
            }
        };
        let room_config = room_config_from_server_config(config);
        let rooms = match &blob_store {
            Some(store) => RoomRegistry::with_persistence(
                room_config,
                Arc::new(ServerRoomPersistence::new(db_pool.clone(), store.clone())),
            ),
            None => RoomRegistry::new(room_config),
        };
        Self {
            db_pool: Some(db_pool),
            blob_store,
            health_check_timeout: config.db_pool.health_check_timeout,
            auth: build_validator_from_config(config),
            public_app_origin: resolve_public_app_origin(config),
            allowed_origins: Arc::new(extract_allowed_origins(config)),
            redeem_limiter: default_redeem_limiter(),
            ws_tickets: Arc::new(WsTicketService::with_defaults()),
            rooms,
            ip_tracker: IpConnectionTracker::new(config.max_connections_per_ip),
            export_semaphore: Arc::new(tokio::sync::Semaphore::new(DEFAULT_EXPORT_CONCURRENCY)),
            stripe: stripe_runtime_from_config(config),
            clerk_webhook_secret: config.clerk_webhook_secret.clone(),
        }
    }

    /// Attach a custom [`JwtValidator`] (used in integration tests with mock JWKS).
    #[must_use]
    pub fn with_auth(mut self, auth: JwtValidator) -> Self {
        self.auth = Some(auth);
        self
    }

    /// Override the share-link redeem rate-limit quota (used in integration tests).
    #[must_use]
    pub fn with_redeem_quota(mut self, quota: Quota) -> Self {
        self.redeem_limiter = Arc::new(RateLimiter::keyed(quota));
        self
    }

    /// Override the WebSocket ticket TTL (used in integration tests).
    #[must_use]
    pub fn with_ws_ticket_ttl(mut self, ttl: Duration) -> Self {
        self.ws_tickets = Arc::new(WsTicketService::new(
            ttl,
            crate::ws_tickets::DEFAULT_MAX_WS_TICKETS,
        ));
        self
    }

    /// Override the allowed Origin list (used in integration tests).
    #[must_use]
    pub fn with_allowed_origins(mut self, origins: Vec<String>) -> Self {
        self.allowed_origins = Arc::new(origins);
        self
    }

    /// Override the realtime [`RoomRegistry`] (used in integration tests with custom limits).
    #[must_use]
    pub fn with_rooms(mut self, rooms: Arc<RoomRegistry>) -> Self {
        self.rooms = rooms;
        self
    }

    /// Override the per-IP WebSocket connection cap (used in integration tests).
    #[must_use]
    pub fn with_max_connections_per_ip(mut self, max_per_ip: usize) -> Self {
        self.ip_tracker = IpConnectionTracker::new(max_per_ip);
        self
    }

    /// Override the object storage adapter (used in integration tests).
    #[must_use]
    pub fn with_blob_store(mut self, blob_store: BlobStore) -> Self {
        self.blob_store = Some(blob_store);
        self
    }

    /// Override the export concurrency semaphore (used in integration tests).
    #[must_use]
    pub fn with_export_semaphore(mut self, semaphore: Arc<tokio::sync::Semaphore>) -> Self {
        self.export_semaphore = semaphore;
        self
    }

    /// Override the Stripe runtime configuration (used in integration tests with `wiremock`).
    #[must_use]
    pub fn with_stripe_config(mut self, stripe: StripeRuntimeConfig) -> Self {
        self.stripe = stripe;
        self
    }

    /// Override the Clerk webhook signing secret (used in integration tests).
    #[must_use]
    pub fn with_clerk_webhook_secret(mut self, secret: SecretString) -> Self {
        self.clerk_webhook_secret = Some(secret);
        self
    }

    /// Return the configured Clerk webhook signing secret, if any.
    pub fn clerk_webhook_secret(&self) -> Option<&SecretString> {
        self.clerk_webhook_secret.as_ref()
    }

    /// Return the Stripe runtime configuration.
    pub fn stripe(&self) -> &StripeRuntimeConfig {
        &self.stripe
    }

    /// Return the export concurrency semaphore.
    pub fn export_semaphore(&self) -> &Arc<tokio::sync::Semaphore> {
        &self.export_semaphore
    }

    /// Return the configured [`BlobStore`], if initialized.
    pub fn blob_store(&self) -> Option<&BlobStore> {
        self.blob_store.as_ref()
    }

    /// Return the configured [`PgPool`], if initialized.
    pub fn db_pool(&self) -> Option<&PgPool> {
        self.db_pool.as_ref()
    }

    /// Return the configured [`PgPool`] or a `503 busy` error if uninitialized.
    pub fn require_pool(&self) -> Result<&PgPool, AppError> {
        self.db_pool()
            .ok_or_else(|| AppError::new(ErrorCode::Busy, "Database pool is not initialized."))
    }

    /// Return the configured [`JwtValidator`], if Clerk auth is configured.
    pub fn auth(&self) -> Option<&JwtValidator> {
        self.auth.as_ref()
    }

    /// Return the public frontend origin (without trailing slash) used to build share URLs.
    pub fn public_app_origin(&self) -> &str {
        &self.public_app_origin
    }

    /// Return the allowed CORS/WebSocket origins.
    pub fn allowed_origins(&self) -> &[String] {
        &self.allowed_origins
    }

    /// Return the per-user rate limiter for share-link redemptions.
    pub fn redeem_limiter(&self) -> &RedeemRateLimiter {
        &self.redeem_limiter
    }

    /// Return the single-use WebSocket ticket service.
    pub fn ws_tickets(&self) -> &WsTicketService {
        &self.ws_tickets
    }

    /// Return the active room registry.
    pub fn rooms(&self) -> &Arc<RoomRegistry> {
        &self.rooms
    }

    /// Return the per-IP WebSocket connection tracker.
    pub fn ip_tracker(&self) -> &Arc<IpConnectionTracker> {
        &self.ip_tracker
    }

    fn from_config_lazy(config: &Config) -> Self {
        let db_pool = match connect_pool_lazy(config.database_url.expose_secret(), &config.db_pool)
        {
            Ok(pool) => Some(pool),
            Err(err) => {
                tracing::warn!(error = %err, "failed to construct lazy database pool");
                None
            }
        };
        let blob_store = match BlobStore::from_url(&config.blob_store_url) {
            Ok(store) => Some(store),
            Err(err) => {
                tracing::warn!(error = %err, "failed to initialize blob store");
                None
            }
        };
        let room_config = room_config_from_server_config(config);
        let rooms = match (&db_pool, &blob_store) {
            (Some(pool), Some(store)) => RoomRegistry::with_persistence(
                room_config,
                Arc::new(ServerRoomPersistence::new(pool.clone(), store.clone())),
            ),
            _ => RoomRegistry::new(room_config),
        };
        Self {
            db_pool,
            blob_store,
            health_check_timeout: config.db_pool.health_check_timeout,
            auth: build_validator_from_config(config),
            public_app_origin: resolve_public_app_origin(config),
            allowed_origins: Arc::new(extract_allowed_origins(config)),
            redeem_limiter: default_redeem_limiter(),
            ws_tickets: Arc::new(WsTicketService::with_defaults()),
            rooms,
            ip_tracker: IpConnectionTracker::new(config.max_connections_per_ip),
            export_semaphore: Arc::new(tokio::sync::Semaphore::new(DEFAULT_EXPORT_CONCURRENCY)),
            stripe: stripe_runtime_from_config(config),
            clerk_webhook_secret: config.clerk_webhook_secret.clone(),
        }
    }
}

fn stripe_runtime_from_config(config: &Config) -> StripeRuntimeConfig {
    StripeRuntimeConfig {
        secret_key: config.stripe_secret_key.clone(),
        webhook_secret: config.stripe_webhook_secret.clone(),
        price_pro: config.stripe_price_pro.clone(),
        price_team: config.stripe_price_team.clone(),
        ..StripeRuntimeConfig::default()
    }
}

fn room_config_from_server_config(config: &Config) -> RoomConfig {
    RoomConfig {
        idle_timeout: Duration::from_secs(config.room_idle_secs),
        max_connections_per_room: config.max_connections_per_room,
        max_frame_bytes: config.ws_max_message_bytes,
        ..RoomConfig::default()
    }
}

fn extract_allowed_origins(config: &Config) -> Vec<String> {
    config
        .allowed_origins
        .iter()
        .filter_map(|v| v.to_str().ok())
        .map(ToOwned::to_owned)
        .collect()
}

fn resolve_public_app_origin(config: &Config) -> String {
    config
        .allowed_origins
        .first()
        .and_then(|v| v.to_str().ok())
        .map_or_else(
            || DEFAULT_PUBLIC_APP_ORIGIN.to_owned(),
            |s| s.trim_end_matches('/').to_owned(),
        )
}

fn build_validator_from_config(config: &Config) -> Option<JwtValidator> {
    let (Some(issuer), Some(jwks_url)) = (&config.clerk_issuer, &config.clerk_jwks_url) else {
        return None;
    };
    match JwksClient::new(JwksConfig::new(jwks_url)) {
        Ok(jwks) => Some(JwtValidator::new(
            jwks,
            issuer,
            config.clerk_authorized_parties.clone(),
        )),
        Err(err) => {
            tracing::error!(error = %err, "failed to initialize Clerk JWKS client");
            None
        }
    }
}

/// Response body for `/healthz` and `/readyz`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusResponse {
    /// Service status string (`"ok"`).
    pub status: &'static str,
}

/// Response body for `GET /api/v1/plans`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlansResponse {
    /// Static plan definitions from `inkroom-core`.
    pub plans: Vec<PlanLimits>,
}

/// Response body for `GET /api/v1/me`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeResponse {
    /// Internal Inkroom `UUIDv7` user identifier.
    pub id: UserId,
    /// User display name.
    pub display_name: String,
    /// Optional avatar URL.
    pub avatar_url: Option<String>,
    /// Effective subscription plan tier.
    pub plan: PlanTier,
    /// Number of active boards owned by this user.
    pub board_count: i64,
    /// Plan limits for the user's effective plan.
    pub limits: PlanLimits,
}

/// Build the main HTTP application router with a lazy database pool from `config`.
pub fn build_router(config: &Config) -> Router {
    build_router_with_pool_and_extra(config, AppState::from_config_lazy(config), None, None)
}

/// Build the main HTTP application router backed by an established `PostgreSQL` pool.
pub fn build_router_with_pool(config: &Config, db_pool: PgPool) -> Router {
    let state = AppState::with_pool_and_config(db_pool, config);
    build_router_with_pool_and_extra(config, state, None, None)
}

/// Build the main HTTP application router backed by an explicit [`AppState`].
pub fn build_router_with_state(config: &Config, state: AppState) -> Router {
    build_router_with_pool_and_extra(config, state, None, None)
}

/// Build the HTTP router with optional extra HTTP/WS routes (for integration tests).
#[doc(hidden)]
pub fn build_router_with_extra(
    config: &Config,
    extra_http: Option<Router>,
    extra_ws: Option<Router>,
) -> Router {
    build_router_with_pool_and_extra(
        config,
        AppState::from_config_lazy(config),
        extra_http,
        extra_ws,
    )
}

fn build_api_router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .route("/api/v1/plans", get(get_plans))
        .route("/api/v1/me", get(get_me).delete(delete_me))
        .route("/api/v1/boards", get(list_boards).post(create_board))
        .route(
            "/api/v1/boards/{id}",
            get(get_board).patch(patch_board).delete(delete_board),
        )
        .route("/api/v1/boards/{id}/members", get(list_members))
        .route(
            "/api/v1/boards/{id}/members/{userId}",
            put(put_member).delete(delete_member),
        )
        .route(
            "/api/v1/boards/{id}/share-links",
            post(create_share_link).get(list_share_links),
        )
        .route(
            "/api/v1/boards/{id}/share-links/{linkId}",
            delete(revoke_share_link),
        )
        .route("/api/v1/share-links/redeem", post(redeem_share_link))
        .route("/api/v1/boards/{id}/ws-ticket", post(issue_ws_ticket))
        .route(
            "/api/v1/boards/{id}/versions",
            get(list_versions).post(create_version),
        )
        .route(
            "/api/v1/boards/{id}/versions/{versionId}/snapshot",
            get(get_version_snapshot),
        )
        .route(
            "/api/v1/boards/{id}/versions/{versionId}/restore",
            post(restore_version),
        )
        .route("/api/v1/boards/{id}/exports", post(export_board))
        .route(
            "/api/v1/workspaces",
            get(list_workspaces).post(create_workspace),
        )
        .route("/api/v1/workspaces/{id}", get(get_workspace))
        .route(
            "/api/v1/workspaces/{id}/members/{userId}",
            put(put_workspace_member).delete(delete_workspace_member),
        )
        .route("/api/v1/workspaces/{id}/audit-log", get(list_audit_log))
        .route(
            "/api/v1/billing/checkout-session",
            post(create_checkout_session),
        )
        .route(
            "/api/v1/billing/portal-session",
            post(create_portal_session),
        )
        .route("/api/v1/webhooks/stripe", post(handle_stripe_webhook))
        .route("/api/v1/webhooks/clerk", post(handle_clerk_webhook))
        .with_state(state)
}

fn build_router_with_pool_and_extra(
    config: &Config,
    state: AppState,
    extra_http: Option<Router>,
    extra_ws: Option<Router>,
) -> Router {
    let mut http_routes = build_api_router(state.clone());

    if let Some(extra_router) = extra_http {
        http_routes = http_routes.merge(extra_router);
    }

    // Compression applies only to standard HTTP routes; WebSocket routes are
    // merged outside this compressed router so compression is never enabled on WS.
    let compressed_http = http_routes.layer(CompressionLayer::new());

    let cors = build_cors_layer(config);
    let sensitive_headers = sensitive_header_list();

    let mut router = Router::new().merge(compressed_http).merge(ws_router(state));
    if let Some(ws_router) = extra_ws {
        router = router.merge(ws_router);
    }

    router
        .fallback(fallback_404)
        .method_not_allowed_fallback(fallback_405)
        .layer(
            ServiceBuilder::new()
                .layer(SetSensitiveRequestHeadersLayer::new(sensitive_headers.clone()))
                .layer(SetSensitiveResponseHeadersLayer::new(sensitive_headers))
                .layer(SetRequestIdLayer::new(
                    X_REQUEST_ID.clone(),
                    SafeMakeRequestId,
                ))
                .layer(PropagateRequestIdLayer::new(X_REQUEST_ID.clone()))
                // Security headers (S-02) applied to every HTTP response including errors.
                .layer(SetResponseHeaderLayer::overriding(
                    header::CONTENT_SECURITY_POLICY,
                    HeaderValue::from_static(
                        "default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
                    ),
                ))
                .layer(SetResponseHeaderLayer::overriding(
                    header::STRICT_TRANSPORT_SECURITY,
                    HeaderValue::from_static("max-age=63072000; includeSubDomains"),
                ))
                .layer(SetResponseHeaderLayer::overriding(
                    header::X_CONTENT_TYPE_OPTIONS,
                    HeaderValue::from_static("nosniff"),
                ))
                .layer(SetResponseHeaderLayer::overriding(
                    header::REFERRER_POLICY,
                    HeaderValue::from_static("no-referrer"),
                ))
                .layer(SetResponseHeaderLayer::overriding(
                    HeaderName::from_static("permissions-policy"),
                    HeaderValue::from_static(
                        "camera=(), microphone=(), geolocation=(), payment=()",
                    ),
                ))
                .layer(SetResponseHeaderLayer::overriding(
                    HeaderName::from_static("cross-origin-opener-policy"),
                    HeaderValue::from_static("same-origin"),
                ))
                .layer(SetResponseHeaderLayer::overriding(
                    header::X_FRAME_OPTIONS,
                    HeaderValue::from_static("DENY"),
                ))
                .layer(
                    TraceLayer::new_for_http().make_span_with(|req: &Request| {
                        let request_id = req
                            .extensions()
                            .get::<RequestId>()
                            .and_then(|id| id.header_value().to_str().ok())
                            .unwrap_or("unknown");
                        let uri = redact_uri(req.uri());
                        tracing::info_span!(
                            "http_request",
                            method = %req.method(),
                            uri = %uri,
                            request_id = %request_id,
                        )
                    }),
                )
                .layer(middleware::from_fn(http_metrics_middleware))
                .layer(cors)
                .layer(middleware::from_fn(normalize_problem_responses))
                .layer(TimeoutLayer::with_status_code(
                    StatusCode::REQUEST_TIMEOUT,
                    config.request_timeout,
                ))
                .layer(RequestBodyLimitLayer::new(config.max_body_bytes))
                .layer(DefaultBodyLimit::max(config.max_body_bytes))
                .layer(CatchPanicLayer::custom(handle_panic)),
        )
}

fn build_cors_layer(config: &Config) -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::list(config.allowed_origins.clone()))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            X_REQUEST_ID.clone(),
        ])
        .expose_headers([X_REQUEST_ID.clone(), header::RETRY_AFTER])
        .allow_credentials(true)
        .max_age(std::time::Duration::from_secs(3600))
}

async fn http_metrics_middleware(req: Request, next: Next) -> Response {
    let start = Instant::now();
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map_or_else(|| "unmatched".to_owned(), |p| p.as_str().to_owned());
    let response = next.run(req).await;
    let status = response.status().as_u16().to_string();
    let elapsed = start.elapsed().as_secs_f64();
    metrics::histogram!("http_request_seconds", "route" => route, "status" => status)
        .record(elapsed);
    response
}

async fn healthz() -> Json<StatusResponse> {
    Json(StatusResponse { status: "ok" })
}

async fn readyz(State(state): State<AppState>) -> Result<Json<StatusResponse>, AppError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(AppError::new(
            ErrorCode::Busy,
            "Database pool is not initialized.",
        ));
    };

    if let Err(err) = check_health(pool, state.health_check_timeout).await {
        tracing::warn!(error = %err, "database readiness probe failed");
        return Err(AppError::new(
            ErrorCode::Busy,
            "Service dependencies are not ready.",
        ));
    }

    let Some(blob_store) = state.blob_store.as_ref() else {
        return Err(AppError::new(
            ErrorCode::Busy,
            "Blob store is not initialized.",
        ));
    };

    if let Err(err) = blob_store.check_health(state.health_check_timeout).await {
        tracing::warn!(error = %err, "blob store readiness probe failed");
        return Err(AppError::new(
            ErrorCode::Busy,
            "Service dependencies are not ready.",
        ));
    }

    Ok(Json(StatusResponse { status: "ok" }))
}

async fn get_plans() -> Json<PlansResponse> {
    Json(PlansResponse { plans: all_plans() })
}

async fn get_me(
    State(state): State<AppState>,
    auth_user: AuthUser,
) -> Result<Json<MeResponse>, AppError> {
    let pool = state
        .db_pool()
        .ok_or_else(|| AppError::new(ErrorCode::Busy, "Database pool is not initialized."))?;

    let board_count = UserRepo::count_owned_active_boards(pool, auth_user.user.id)
        .await
        .map_err(|err| AppError::Internal(err.into()))?;
    let limits = auth_user.user.plan.limits();

    Ok(Json(MeResponse {
        id: auth_user.user.id,
        display_name: auth_user.user.display_name,
        avatar_url: auth_user.user.avatar_url,
        plan: auth_user.user.plan,
        board_count,
        limits,
    }))
}
