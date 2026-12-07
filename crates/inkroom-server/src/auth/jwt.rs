//! Clerk RS256 session JWT validation (`S-08`).

use jsonwebtoken::{Algorithm, Validation, decode, decode_header};
use serde::Deserialize;
use thiserror::Error;

use crate::{
    auth::jwks::{JwksClient, JwksError},
    error::{AppError, ErrorCode},
};

const MAX_JWT_BYTES: usize = 16 * 1024;
const MAX_CLOCK_LEEWAY_SECS: u64 = 5;

/// Validated identity claims extracted from a Clerk session JWT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedClaims {
    /// Clerk `sub` user identifier.
    pub clerk_user_id: String,
    /// Display name (falls back to `"Anonymous"` if absent or blank; never email).
    pub display_name: String,
    /// Optional HTTP(S) avatar URL.
    pub avatar_url: Option<String>,
}

/// Errors produced during JWT validation.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AuthError {
    /// Token was missing, malformed, expired, untrusted, or failed claims checks (`401`).
    #[error("unauthenticated")]
    Unauthenticated,
    /// Upstream JWKS dependency is unavailable and no cached key matched (`503`).
    #[error("authentication service unavailable")]
    ServiceUnavailable,
}

impl From<AuthError> for AppError {
    fn from(err: AuthError) -> Self {
        match err {
            AuthError::Unauthenticated => {
                Self::new(ErrorCode::Unauthenticated, "Authentication required.")
            }
            AuthError::ServiceUnavailable => Self::new(
                ErrorCode::Busy,
                "Authentication verification service is temporarily unavailable.",
            ),
        }
    }
}

#[derive(Debug, Deserialize)]
struct RawClerkClaims {
    sub: String,
    azp: Option<String>,
    name: Option<String>,
    full_name: Option<String>,
    #[serde(rename = "fullName")]
    full_name_camel: Option<String>,
    username: Option<String>,
    first_name: Option<String>,
    #[serde(rename = "firstName")]
    first_name_camel: Option<String>,
    last_name: Option<String>,
    #[serde(rename = "lastName")]
    last_name_camel: Option<String>,
    avatar_url: Option<String>,
    #[serde(rename = "avatarUrl")]
    avatar_url_camel: Option<String>,
    image_url: Option<String>,
    #[serde(rename = "imageUrl")]
    image_url_camel: Option<String>,
    picture: Option<String>,
}

/// Validates Clerk session JWTs against a [`JwksClient`] with strict `RS256` pinning.
#[derive(Clone, Debug)]
pub struct JwtValidator {
    jwks: JwksClient,
    issuer: String,
    authorized_parties: Vec<String>,
}

impl JwtValidator {
    /// Create a [`JwtValidator`] pinned to `issuer` and the `authorized_parties` (`azp`) allowlist.
    pub fn new(
        jwks: JwksClient,
        issuer: impl Into<String>,
        authorized_parties: Vec<String>,
    ) -> Self {
        let issuer = issuer.into().trim().trim_end_matches('/').to_owned();
        let authorized_parties = authorized_parties
            .into_iter()
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty())
            .collect();
        Self {
            jwks,
            issuer,
            authorized_parties,
        }
    }

    /// Verify a raw Clerk session JWT (`RS256` only, `kid` required, `iss`/`azp`/`exp`/`nbf`).
    pub async fn verify(&self, token: &str) -> Result<VerifiedClaims, AuthError> {
        let token = token.trim();
        if token.is_empty() || token.len() > MAX_JWT_BYTES || self.issuer.is_empty() {
            return Err(AuthError::Unauthenticated);
        }

        // Fail closed when no authorized party (`azp`) allowlist is configured.
        if self.authorized_parties.is_empty() {
            return Err(AuthError::Unauthenticated);
        }

        let header = decode_header(token).map_err(|_| AuthError::Unauthenticated)?;
        if header.alg != Algorithm::RS256 {
            return Err(AuthError::Unauthenticated);
        }

        let kid = header
            .kid
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .ok_or(AuthError::Unauthenticated)?;

        let key = self.jwks.get_key(kid).await.map_err(|err| match err {
            JwksError::UnknownKid => AuthError::Unauthenticated,
            JwksError::Unavailable | JwksError::InvalidConfig(_) => AuthError::ServiceUnavailable,
        })?;

        let mut validation = Validation::new(Algorithm::RS256);
        validation.algorithms = vec![Algorithm::RS256];
        validation.leeway = MAX_CLOCK_LEEWAY_SECS;
        validation.validate_exp = true;
        validation.validate_nbf = true;
        validation.validate_aud = false;
        validation.set_issuer(&[&self.issuer]);
        validation.set_required_spec_claims(&["exp", "iss", "sub"]);

        let token_data = decode::<RawClerkClaims>(token, &key, &validation)
            .map_err(|_| AuthError::Unauthenticated)?;
        let claims = token_data.claims;

        let clerk_user_id = claims.sub.trim();
        if clerk_user_id.is_empty() {
            return Err(AuthError::Unauthenticated);
        }

        let azp = claims
            .azp
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .ok_or(AuthError::Unauthenticated)?;
        if !self.authorized_parties.iter().any(|allowed| allowed == azp) {
            return Err(AuthError::Unauthenticated);
        }

        let display_name = resolve_display_name(&claims);
        let avatar_url = resolve_avatar_url(&claims);

        Ok(VerifiedClaims {
            clerk_user_id: clerk_user_id.to_owned(),
            display_name,
            avatar_url,
        })
    }
}

fn non_empty_trimmed(opt: Option<&str>) -> Option<&str> {
    opt.map(str::trim).filter(|s| !s.is_empty())
}

fn resolve_display_name(claims: &RawClerkClaims) -> String {
    if let Some(name) = non_empty_trimmed(claims.name.as_deref())
        .or_else(|| non_empty_trimmed(claims.full_name_camel.as_deref()))
        .or_else(|| non_empty_trimmed(claims.full_name.as_deref()))
        .or_else(|| non_empty_trimmed(claims.username.as_deref()))
    {
        return name.to_owned();
    }

    let first = non_empty_trimmed(claims.first_name_camel.as_deref())
        .or_else(|| non_empty_trimmed(claims.first_name.as_deref()));
    let last = non_empty_trimmed(claims.last_name_camel.as_deref())
        .or_else(|| non_empty_trimmed(claims.last_name.as_deref()));

    match (first, last) {
        (Some(f), Some(l)) => format!("{f} {l}"),
        (Some(f), None) => f.to_owned(),
        (None, Some(l)) => l.to_owned(),
        (None, None) => "Anonymous".to_owned(),
    }
}

fn resolve_avatar_url(claims: &RawClerkClaims) -> Option<String> {
    non_empty_trimmed(claims.avatar_url_camel.as_deref())
        .or_else(|| non_empty_trimmed(claims.avatar_url.as_deref()))
        .or_else(|| non_empty_trimmed(claims.image_url_camel.as_deref()))
        .or_else(|| non_empty_trimmed(claims.image_url.as_deref()))
        .or_else(|| non_empty_trimmed(claims.picture.as_deref()))
        .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_display_name_and_filters_unsafe_avatar_schemes() {
        let mut claims = RawClerkClaims {
            sub: "user_123".to_owned(),
            azp: Some("http://localhost:5173".to_owned()),
            name: None,
            full_name: None,
            full_name_camel: None,
            username: None,
            first_name: Some("Ada".to_owned()),
            first_name_camel: None,
            last_name: Some("Lovelace".to_owned()),
            last_name_camel: None,
            avatar_url: None,
            avatar_url_camel: Some("javascript:alert(1)".to_owned()),
            image_url: None,
            image_url_camel: None,
            picture: None,
        };
        assert_eq!(resolve_display_name(&claims), "Ada Lovelace");
        assert_eq!(resolve_avatar_url(&claims), None);

        claims.name = Some("  Grace Hopper ".to_owned());
        claims.avatar_url_camel = Some("https://img.clerk.com/avatar.png".to_owned());
        assert_eq!(resolve_display_name(&claims), "Grace Hopper");
        assert_eq!(
            resolve_avatar_url(&claims).as_deref(),
            Some("https://img.clerk.com/avatar.png")
        );

        claims.name = None;
        claims.first_name = None;
        claims.last_name = None;
        assert_eq!(resolve_display_name(&claims), "Anonymous");
    }
}
