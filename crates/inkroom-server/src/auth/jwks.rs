//! Clerk JWKS client with bounded `moka` caching, cooldown, timeouts, and outage resilience.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use jsonwebtoken::DecodingKey;
use jsonwebtoken::jwk::{AlgorithmParameters, JwkSet, KeyAlgorithm, PublicKeyUse};
use moka::future::Cache;
use thiserror::Error;

const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_REFETCH_COOLDOWN: Duration = Duration::from_secs(30);
const DEFAULT_CACHE_TTL: Duration = Duration::from_secs(24 * 3600);
const DEFAULT_MAX_KEYS: u64 = 128;
const MAX_JWKS_RESPONSE_BYTES: usize = 256 * 1024;

/// Configuration for [`JwksClient`].
#[derive(Debug, Clone)]
pub struct JwksConfig {
    /// Full HTTPS/HTTP URL to the Clerk JWKS endpoint.
    pub jwks_url: String,
    /// TCP/TLS connection timeout when fetching JWKS.
    pub connect_timeout: Duration,
    /// Total HTTP request timeout when fetching JWKS.
    pub request_timeout: Duration,
    /// Minimum cooldown between JWKS refetches triggered by unknown `kid`s.
    pub refetch_cooldown: Duration,
    /// Safety TTL for cached keys in `moka`.
    pub cache_ttl: Duration,
    /// Maximum number of JWK entries held in memory (S-16).
    pub max_keys: u64,
}

impl JwksConfig {
    /// Construct a [`JwksConfig`] with production-safe defaults for `jwks_url`.
    pub fn new(jwks_url: impl Into<String>) -> Self {
        Self {
            jwks_url: jwks_url.into(),
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            refetch_cooldown: DEFAULT_REFETCH_COOLDOWN,
            cache_ttl: DEFAULT_CACHE_TTL,
            max_keys: DEFAULT_MAX_KEYS,
        }
    }
}

/// Errors returned by [`JwksClient`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum JwksError {
    /// The requested `kid` is not present in the JWKS (or refetch is in cooldown).
    #[error("unknown signing key id")]
    UnknownKid,
    /// The JWKS endpoint could not be reached or returned an invalid payload.
    #[error("jwks endpoint unavailable")]
    Unavailable,
    /// Client configuration (such as HTTP client setup or JWKS URL) is invalid.
    #[error("invalid jwks configuration: {0}")]
    InvalidConfig(String),
}

#[derive(Debug, Default)]
struct FetchState {
    last_attempt: Option<Instant>,
    last_failed: bool,
}

struct JwksInner {
    http: reqwest::Client,
    jwks_url: String,
    refetch_cooldown: Duration,
    cache: Cache<String, DecodingKey>,
    refresh_lock: tokio::sync::Mutex<()>,
    fetch_state: Mutex<FetchState>,
}

/// Caching Clerk JWKS client backed by `moka`.
///
/// Keys are cached up to `max_keys` with singleflight refetching on unknown `kid`
/// and a configurable cooldown. Upstream JWKS outages never purge cached keys.
#[derive(Clone)]
pub struct JwksClient {
    inner: Arc<JwksInner>,
}

impl std::fmt::Debug for JwksClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JwksClient")
            .field("jwks_url", &self.inner.jwks_url)
            .field("refetch_cooldown", &self.inner.refetch_cooldown)
            .finish_non_exhaustive()
    }
}

impl JwksClient {
    /// Build a new [`JwksClient`] from `config`.
    pub fn new(config: JwksConfig) -> Result<Self, JwksError> {
        let parsed = reqwest::Url::parse(&config.jwks_url)
            .map_err(|err| JwksError::InvalidConfig(format!("invalid jwks_url: {err}")))?;
        if parsed.scheme() != "https" && parsed.scheme() != "http" {
            return Err(JwksError::InvalidConfig(
                "jwks_url must use http or https".to_owned(),
            ));
        }

        let http = reqwest::Client::builder()
            .connect_timeout(config.connect_timeout)
            .timeout(config.request_timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|err| JwksError::InvalidConfig(format!("http client build failed: {err}")))?;

        let cache = Cache::builder()
            .max_capacity(config.max_keys)
            .time_to_live(config.cache_ttl)
            .build();

        Ok(Self {
            inner: Arc::new(JwksInner {
                http,
                jwks_url: config.jwks_url,
                refetch_cooldown: config.refetch_cooldown,
                cache,
                refresh_lock: tokio::sync::Mutex::new(()),
                fetch_state: Mutex::new(FetchState::default()),
            }),
        })
    }

    /// Look up a `DecodingKey` by JWT `kid`, refetching on cache miss subject to cooldown.
    pub async fn get_key(&self, kid: &str) -> Result<DecodingKey, JwksError> {
        let trimmed = kid.trim();
        if trimmed.is_empty() {
            return Err(JwksError::UnknownKid);
        }

        if let Some(key) = self.inner.cache.get(trimmed).await {
            return Ok(key);
        }

        let _guard = self.inner.refresh_lock.lock().await;
        if let Some(key) = self.inner.cache.get(trimmed).await {
            return Ok(key);
        }

        if let Some(cooldown_err) = self.check_cooldown() {
            return Err(cooldown_err);
        }

        self.fetch_and_store_locked().await?;

        self.inner
            .cache
            .get(trimmed)
            .await
            .ok_or(JwksError::UnknownKid)
    }

    /// Force a JWKS refresh (e.g. for startup warm-up or scheduled rotation checks).
    ///
    /// If the upstream JWKS endpoint fails or times out, existing cached keys are preserved.
    pub async fn refresh(&self) -> Result<usize, JwksError> {
        let _guard = self.inner.refresh_lock.lock().await;
        self.fetch_and_store_locked().await
    }

    fn check_cooldown(&self) -> Option<JwksError> {
        let state = self
            .inner
            .fetch_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match state.last_attempt {
            Some(at) if at.elapsed() < self.inner.refetch_cooldown => {
                if state.last_failed {
                    Some(JwksError::Unavailable)
                } else {
                    Some(JwksError::UnknownKid)
                }
            }
            _ => None,
        }
    }

    fn record_attempt(&self, failed: bool) {
        let mut state = self
            .inner
            .fetch_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.last_attempt = Some(Instant::now());
        state.last_failed = failed;
    }

    async fn fetch_and_store_locked(&self) -> Result<usize, JwksError> {
        // Record the attempt timestamp before awaiting so cancellations still honor cooldown.
        self.record_attempt(false);

        let response = match self.inner.http.get(&self.inner.jwks_url).send().await {
            Ok(resp) => resp,
            Err(err) => {
                tracing::warn!(error = %err, "jwks fetch failed; keeping cached keys");
                self.record_attempt(true);
                return Err(JwksError::Unavailable);
            }
        };

        if !response.status().is_success() {
            let status = response.status();
            tracing::warn!(%status, "jwks endpoint returned non-success status; keeping cached keys");
            self.record_attempt(true);
            return Err(JwksError::Unavailable);
        }

        let body = match response.bytes().await {
            Ok(bytes) => bytes,
            Err(err) => {
                tracing::warn!(error = %err, "failed to read jwks response body; keeping cached keys");
                self.record_attempt(true);
                return Err(JwksError::Unavailable);
            }
        };

        if body.len() > MAX_JWKS_RESPONSE_BYTES {
            tracing::warn!(
                bytes = body.len(),
                max_bytes = MAX_JWKS_RESPONSE_BYTES,
                "jwks response exceeded maximum allowed size"
            );
            self.record_attempt(true);
            return Err(JwksError::Unavailable);
        }

        let jwk_set: JwkSet = match serde_json::from_slice(&body) {
            Ok(set) => set,
            Err(err) => {
                tracing::warn!(error = %err, "invalid jwks json payload; keeping cached keys");
                self.record_attempt(true);
                return Err(JwksError::Unavailable);
            }
        };

        let mut loaded = 0usize;
        for jwk in &jwk_set.keys {
            let Some(kid) = jwk.common.key_id.as_deref().map(str::trim) else {
                continue;
            };
            if kid.is_empty() {
                continue;
            }
            if let Some(use_kind) = &jwk.common.public_key_use
                && *use_kind != PublicKeyUse::Signature
            {
                continue;
            }
            if let Some(alg) = jwk.common.key_algorithm
                && alg != KeyAlgorithm::RS256
            {
                continue;
            }
            if !matches!(jwk.algorithm, AlgorithmParameters::RSA(_)) {
                continue;
            }

            match DecodingKey::from_jwk(jwk) {
                Ok(key) => {
                    self.inner.cache.insert(kid.to_owned(), key).await;
                    loaded += 1;
                }
                Err(err) => {
                    tracing::warn!(kid = %kid, error = %err, "skipping unusable rsa jwk");
                }
            }
        }

        if loaded == 0 {
            tracing::warn!("jwks contained zero usable RS256 keys; keeping existing cache");
            self.record_attempt(true);
            return Err(JwksError::Unavailable);
        }

        self.record_attempt(false);
        Ok(loaded)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use std::time::Duration;

    use serde_json::json;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    fn sample_jwk(kid: &str, n: &str) -> serde_json::Value {
        // Test-only RSA-2048 public key components (no private material).
        json!({
            "kty": "RSA",
            "use": "sig",
            "alg": "RS256",
            "kid": kid,
            "n": n,
            "e": "AQAB"
        })
    }

    const TEST_KEY1_N: &str = "nUJhlsXPoIflvYvHjhCfAMFoM5EH1pQV7_eSzCZWqIsj8750ojg00WNrMGUPVBo0CJFjQhnxJzjAG4QvfF4IFrTuCkFGf-nZ4COMxICYtn4vyA0tQJ9nRFhR5E5wi-dGnwMsx75srNX-9KDO6sNEXZVv4gECF01xryfBZUhBUN9wor4qMB6q7xAq-ngzeG8cxocAe2clkfsmxvhcnYv8NKnnYj2N1A-51OC4Tm6osiqYji8Ho8SUQtS46VH8rVDStBIAjXgjkkNUtGYmQPUWY5cb7Wxbdh-0t6732T8bSnUXJ-QudkfhnVkzO9q5u2qFmGgJUkLfXVT_S6yEZ0KiUQ";
    const TEST_KEY2_N: &str = "pkbklmBChMXP5rdsShZurCkXR5mf2_kongLvNb30sldYOp26mtNhyNq9ZUHZKNA1bLVYmtQHpoTiEhA7z8sMvnNCS1yfVEPT4naEoQgat3yLFdhjFxX6es8O6lzoqoo0Bbo8xIeLiP5h58Uy-B5BNG_c6xX9t4bF1qyRF0G3Jrk_FPtKsLZWx9nABKdKHYzMT4WMwypHZf1um6D_bwEcKhgzrG4MlgCNOZfeRhNpGLnGp45CjL_B-M7zFODopHDopTBfPr-UdosNlGHX72BaJZFPtaINrd7R4xgfB_gdYoK2thB2zrpUmdZd40BkVpjNnYwpFIOwegB3skWBbwkQrQ";

    #[tokio::test]
    async fn caches_keys_and_refetches_on_unknown_kid_with_cooldown() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/jwks.json"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "keys": [sample_jwk("kid-1", TEST_KEY1_N)] })),
            )
            .up_to_n_times(1)
            .expect(1)
            .mount(&server)
            .await;

        let mut cfg = JwksConfig::new(format!("{}/jwks.json", server.uri()));
        cfg.refetch_cooldown = Duration::from_millis(80);
        let client = JwksClient::new(cfg).unwrap();

        // First fetch populates cache; second hit uses cache with zero HTTP calls.
        client.get_key("kid-1").await.unwrap();
        client.get_key("kid-1").await.unwrap();

        // Mount rotated JWKS response with `kid-2`.
        Mock::given(method("GET"))
            .and(path("/jwks.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "keys": [
                    sample_jwk("kid-1", TEST_KEY1_N),
                    sample_jwk("kid-2", TEST_KEY2_N)
                ]
            })))
            .expect(1)
            .mount(&server)
            .await;

        // Wait past cooldown, then request `kid-2` -> triggers refetch.
        tokio::time::sleep(Duration::from_millis(90)).await;
        client.get_key("kid-2").await.unwrap();

        // Requesting an unknown `kid-3` immediately hits cooldown (no extra HTTP request).
        let err = client.get_key("kid-3").await.err().unwrap();
        assert_eq!(err, JwksError::UnknownKid);
    }

    #[tokio::test]
    async fn outage_preserves_cached_keys_and_times_out_cleanly() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/jwks.json"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "keys": [sample_jwk("kid-1", TEST_KEY1_N)] })),
            )
            .up_to_n_times(1)
            .mount(&server)
            .await;

        let mut cfg = JwksConfig::new(format!("{}/jwks.json", server.uri()));
        cfg.request_timeout = Duration::from_millis(80);
        cfg.refetch_cooldown = Duration::from_millis(50);
        let client = JwksClient::new(cfg).unwrap();

        client.get_key("kid-1").await.unwrap();

        // Simulate upstream outage (500 then slow timeout).
        Mock::given(method("GET"))
            .and(path("/jwks.json"))
            .respond_with(ResponseTemplate::new(500))
            .up_to_n_times(1)
            .mount(&server)
            .await;

        assert_eq!(client.refresh().await.unwrap_err(), JwksError::Unavailable);
        // Cached `kid-1` must still resolve despite the outage.
        client.get_key("kid-1").await.unwrap();

        // Slow response exceeds request_timeout cleanly without panic.
        Mock::given(method("GET"))
            .and(path("/jwks.json"))
            .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_millis(250)))
            .mount(&server)
            .await;
        assert_eq!(client.refresh().await.unwrap_err(), JwksError::Unavailable);
        assert_eq!(
            client.get_key("missing-kid").await.err().unwrap(),
            JwksError::Unavailable
        );
    }
}
