//! WebSocket load and soak test generator for Inkroom.

#![forbid(unsafe_code)]

fn main() {
    let _ = inkroom_core::crate_version();
}

#[cfg(test)]
mod tests {
    #[test]
    fn loadtest_links_core() {
        assert!(!inkroom_core::crate_version().is_empty());
    }
}
