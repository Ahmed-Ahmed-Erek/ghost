use ghost_sovereign_core::protocol::SealedWireEnvelope;

fn unix_timestamp_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock must be after the Unix epoch")
        .as_millis() as i64
}

fn envelope(expires_at_ms: i64) -> SealedWireEnvelope {
    SealedWireEnvelope {
        version: SealedWireEnvelope::VERSION,
        recipient_id: "recipient".to_string(),
        epoch_bucket: 1,
        ephemeral_x25519: [7; 32],
        expires_at_ms,
        nonce_id: *uuid::Uuid::new_v4().as_bytes(),
        delivery_token: vec![1; 64],
        aad: vec![2; 32],
        ciphertext: vec![3; 128],
    }
}

#[test]
fn sealed_v1_wire_envelope_round_trips_with_bounded_fields() {
    let expires_at = unix_timestamp_millis() + 60_000;
    let original = envelope(expires_at);
    let encoded = original.encode().expect("valid envelope should encode");
    let decoded = SealedWireEnvelope::decode(&encoded).expect("valid envelope should decode");

    assert_eq!(decoded, original);
    assert!(encoded.len() <= SealedWireEnvelope::MAX_CIPHERTEXT_BYTES);
}

#[test]
fn sealed_v1_wire_codec_rejects_expired_or_oversized_envelopes() {
    let expired = envelope(unix_timestamp_millis() - 1);
    assert!(expired.encode().is_err());

    let mut oversized = envelope(unix_timestamp_millis() + 60_000);
    oversized.delivery_token = vec![0; SealedWireEnvelope::MAX_TOKEN_BYTES + 1];
    assert!(oversized.encode().is_err());
}
