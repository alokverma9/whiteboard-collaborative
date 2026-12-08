//! Realtime WebSocket protocol codec, room actor, presence, and backpressure for Inkroom.
//!
//! `inkroom-realtime` never touches the database (`docs/ARCHITECTURE.md` §2).

#![forbid(unsafe_code)]

pub mod connection;
pub mod metrics;
pub mod persistence;
pub mod presence;
pub mod protocol;
pub mod queues;
pub mod room;
mod yjs_guard;

/// Returns the core domain version wired into the realtime crate.
pub fn core_version() -> &'static str {
    inkroom_core::crate_version()
}

#[cfg(test)]
mod tests {
    use super::core_version;

    #[test]
    fn links_inkroom_core() {
        assert_ne!(core_version(), "");
    }
}
