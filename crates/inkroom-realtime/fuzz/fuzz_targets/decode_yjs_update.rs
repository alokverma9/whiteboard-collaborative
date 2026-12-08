#![no_main]

use inkroom_realtime::protocol::{decode_yjs_state_vector, decode_yjs_update};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = decode_yjs_update(data);
    let _ = decode_yjs_state_vector(data);
});
