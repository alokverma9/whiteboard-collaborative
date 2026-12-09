//! Pure domain types, permissions, plan limits, and CRDT schema helpers for Inkroom.
//!
//! This crate intentionally performs no async execution and no I/O.

#![forbid(unsafe_code)]

pub mod base64url;
pub mod billing;
pub mod board;
pub mod ids;
pub mod plans;
pub mod workspace;

/// Returns the crate version string for smoke checks.
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::crate_version;

    #[test]
    fn crate_version_is_non_empty() {
        assert_ne!(crate_version(), "");
    }
}
