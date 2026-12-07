//! Postgres repositories, migrations runner, and object storage adapter for Inkroom.

#![forbid(unsafe_code)]

/// Returns the core domain version wired into the store crate.
pub fn core_version() -> &'static str {
    inkroom_core::crate_version()
}

#[cfg(test)]
mod tests {
    use super::core_version;

    #[test]
    fn links_inkroom_core() {
        assert!(!core_version().is_empty());
    }
}
