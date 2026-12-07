//! Clerk JWT authentication: JWKS caching, RS256 validation, and `AuthUser` extractor.

pub mod extractor;
pub mod jwks;
pub mod jwt;

pub use extractor::AuthUser;
pub use jwks::{JwksClient, JwksConfig, JwksError};
pub use jwt::{AuthError, JwtValidator, VerifiedClaims};
