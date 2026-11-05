#![no_main]

use libfuzzer_sys::fuzz_target;
use arbitrary::{Arbitrary, Unstructured};
// P0-2: fuzz the canonical core_crypto ratchet (legacy module deleted).
use core_crypto::ratchet::DoubleRatchet;

#[derive(Debug, Arbitrary)]
struct RatchetFuzzInput {
    pub is_alice: bool,
    pub seq: u32,
    pub prev_len: u32,
    pub remote_pub: Vec<u8>,
    pub encrypted_payload: Vec<u8>,
    pub associated_data: Vec<u8>,
}

fuzz_target!(|raw_bytes: &[u8]| {
    let mut unstructured = Unstructured::new(raw_bytes);
    if let Ok(input) = RatchetFuzzInput::arbitrary(&mut unstructured) {
        let remote_arr: Option<[u8; 32]> = input
            .remote_pub
            .get(..32)
            .and_then(|s| <[u8; 32]>::try_from(s).ok());
        let mut session = match DoubleRatchet::new([0u8; 32], input.is_alice, remote_arr) {
            Ok(s) => s,
            Err(_) => return, // Fuzz targets must not panic; return early on setup failure.
        };
        // Bounded indices keep fuzz fast; implementation rejects gap > MAX_SKIP.
        let n = input.seq % 256;
        let pn = input.prev_len % 256;
        if let Some(remote) = remote_arr {
            let _ = session.decrypt(&input.encrypted_payload, &remote, n, pn, &input.associated_data);
        } else {
            // No remote: only the encrypt path is reachable.
            let _ = session.encrypt(&input.encrypted_payload, &input.associated_data);
        }
    }
});
