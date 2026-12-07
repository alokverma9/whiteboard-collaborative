//! HTTP/WebSocket server binary for Inkroom.

#![forbid(unsafe_code)]

fn main() {
    let _ = (
        inkroom_core::crate_version(),
        inkroom_realtime::core_version(),
        inkroom_store::core_version(),
        inkroom_export::core_version(),
    );
}

#[cfg(test)]
mod tests {
    #[test]
    fn server_wires_all_crates() {
        assert_eq!(
            inkroom_core::crate_version(),
            inkroom_realtime::core_version()
        );
    }
}
