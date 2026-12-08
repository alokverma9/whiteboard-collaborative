#![no_main]

use bytes::Bytes;
use inkroom_realtime::protocol::{DEFAULT_MAX_FRAME_BYTES, Frame};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let raw = Bytes::copy_from_slice(data);
    if let Ok(frame) = Frame::decode(&raw, DEFAULT_MAX_FRAME_BYTES) {
        let _ = frame.encode(DEFAULT_MAX_FRAME_BYTES);
    }
});
