//! Axum [`AuthUser`] extractor with lazy user upsert.

use axum::{
    extract::FromRequestParts,
    http::{header, request::Parts},
};
use inkroom_store::{StoreError, UpsertUser, User, UserRepo};

use crate::{
    auth::jwt::AuthError,
    error::{AppError, ErrorCode},
    http::AppState,
};

/// Authenticated Inkroom user resolved from a verified Clerk session JWT.
///
/// Performs a read-first lookup by `clerk_user_id` and only upserts when the
/// user does not exist yet or when `display_name` / `avatar_url` changed.
#[derive(Debug, Clone)]
pub struct AuthUser {
    /// Active database user record.
    pub user: User,
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let auth_header = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| AppError::from(AuthError::Unauthenticated))?;

        let token = extract_bearer_token(auth_header)
            .ok_or_else(|| AppError::from(AuthError::Unauthenticated))?;

        let validator = state.auth().ok_or_else(|| {
            tracing::error!("protected endpoint called without configured JWT validator");
            AppError::from(AuthError::ServiceUnavailable)
        })?;

        let claims = validator.verify(token).await.map_err(AppError::from)?;

        let pool = state
            .db_pool()
            .ok_or_else(|| AppError::new(ErrorCode::Busy, "Database pool is not initialized."))?;

        if let Some(existing) = UserRepo::find_by_clerk_id(pool, &claims.clerk_user_id)
            .await
            .map_err(|err| AppError::Internal(err.into()))?
            && existing.display_name == claims.display_name
            && existing.avatar_url == claims.avatar_url
        {
            return Ok(Self { user: existing });
        }

        let user = UserRepo::upsert_by_clerk_id(
            pool,
            UpsertUser {
                clerk_user_id: &claims.clerk_user_id,
                display_name: &claims.display_name,
                avatar_url: claims.avatar_url.as_deref(),
            },
        )
        .await
        .map_err(|err| match err {
            StoreError::NotFound => AppError::from(AuthError::Unauthenticated),
            other => AppError::Internal(other.into()),
        })?;

        Ok(Self { user })
    }
}

fn extract_bearer_token(header_val: &str) -> Option<&str> {
    let (scheme, rest) = header_val.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = rest.trim();
    if token.is_empty() { None } else { Some(token) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_bearer_token_validates_scheme_and_non_empty_token() {
        assert_eq!(
            extract_bearer_token("Bearer abc.def.ghi"),
            Some("abc.def.ghi")
        );
        assert_eq!(extract_bearer_token("bearer   tok123 "), Some("tok123"));
        assert_eq!(extract_bearer_token("Basic abc=="), None);
        assert_eq!(extract_bearer_token("Bearer "), None);
        assert_eq!(extract_bearer_token("Bearer"), None);
    }
}
