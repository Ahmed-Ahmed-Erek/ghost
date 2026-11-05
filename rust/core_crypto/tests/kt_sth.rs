//! STH sign/verify, monotonicity, freshness, and successor-chain tests.

use core_crypto::kt::sth::{
    check_monotonic, check_sth_freshness, sign_sth, sign_successor, validate_chain, verify_sth,
    SuccessorProof,
};
use core_crypto::kt::KtError;
use ed25519_dalek::{SigningKey, VerifyingKey};

fn keypair(seed: u8) -> (SigningKey, VerifyingKey) {
    let signing = SigningKey::from_bytes(&[seed; 32]);
    let verifying = signing.verifying_key();
    (signing, verifying)
}

#[test]
fn sth_sign_verify_round_trip() {
    let (sk, vk) = keypair(1);
    let sth = sign_sth(&sk, 42, &[0x99; 32], 1_700_000_000_000);
    verify_sth(&sth, &vk).unwrap();

    let (_, other) = keypair(2);
    assert!(matches!(
        verify_sth(&sth, &other),
        Err(KtError::BadSignature)
    ));

    let mut tampered = sth.clone();
    tampered.tree_size = 43;
    assert!(verify_sth(&tampered, &vk).is_err());
    let mut tampered = sth.clone();
    tampered.root[0] ^= 0xff;
    assert!(verify_sth(&tampered, &vk).is_err());
    let mut tampered = sth.clone();
    tampered.timestamp_ms += 1;
    assert!(verify_sth(&tampered, &vk).is_err());
    let mut tampered = sth;
    tampered.signature[0] ^= 0xff;
    assert!(verify_sth(&tampered, &vk).is_err());
}

#[test]
fn sth_monotonicity_rejects_regression() {
    let (sk, vk) = keypair(1);
    let prev = sign_sth(&sk, 9, &[0x11; 32], 1000);
    let same = sign_sth(&sk, 9, &[0x22; 32], 2000);
    let next = sign_sth(&sk, 10, &[0x33; 32], 3000);
    verify_sth(&prev, &vk).unwrap();
    check_monotonic(&prev, &same).unwrap();
    check_monotonic(&prev, &next).unwrap();
    assert!(matches!(
        check_monotonic(&prev, &sign_sth(&sk, 4, &[0x44; 32], 4000)),
        Err(KtError::TreeSizeRegression { old: 9, new: 4 })
    ));
}

#[test]
fn sth_freshness_window() {
    let (sk, _) = keypair(1);
    let now = 1_700_000_000_000u64;
    let fresh = sign_sth(&sk, 5, &[0x55; 32], now);
    check_sth_freshness(&fresh, now).unwrap();
    let stale = sign_sth(&sk, 5, &[0x55; 32], now - 7_200_000);
    assert!(matches!(
        check_sth_freshness(&stale, now),
        Err(KtError::StaleEntry)
    ));
    let future = sign_sth(&sk, 5, &[0x55; 32], now + 7_200_000);
    assert!(matches!(
        check_sth_freshness(&future, now),
        Err(KtError::ClockSkew)
    ));
}

#[test]
fn successor_chain_three_keys_validates() {
    let (a_sk, a_vk) = keypair(1);
    let (b_sk, b_vk) = keypair(2);
    let (c_sk, c_vk) = keypair(3);
    let p1 = sign_successor(&a_sk, &b_vk.to_bytes(), 1000);
    let p2 = sign_successor(&b_sk, &c_vk.to_bytes(), 2000);
    let current = validate_chain(&a_vk.to_bytes(), &[p1, p2]).unwrap();
    assert_eq!(current, c_vk.to_bytes());
    let _ = c_sk;

    let anchor_only = validate_chain(&a_vk.to_bytes(), &[]).unwrap();
    assert_eq!(anchor_only, a_vk.to_bytes());
}

#[test]
fn successor_chain_rejects_tampered_middle() {
    let (a_sk, a_vk) = keypair(1);
    let (b_sk, b_vk) = keypair(2);
    let (_, c_vk) = keypair(3);
    let p1 = sign_successor(&a_sk, &b_vk.to_bytes(), 1000);
    let p2 = sign_successor(&b_sk, &c_vk.to_bytes(), 2000);

    let mut bad_sig = p1.clone();
    bad_sig.signature[0] ^= 0xff;
    assert!(validate_chain(&a_vk.to_bytes(), &[bad_sig, p2.clone()]).is_err());

    let mut bad_key = p1.clone();
    bad_key.new_pub[0] ^= 0xff;
    assert!(validate_chain(&a_vk.to_bytes(), &[bad_key, p2.clone()]).is_err());

    let late = SuccessorProof {
        timestamp_ms: 500,
        ..p2.clone()
    };
    assert!(validate_chain(&a_vk.to_bytes(), &[p1.clone(), late]).is_err());

    let (_, stranger) = keypair(9);
    assert!(validate_chain(&stranger.to_bytes(), &[p1, p2]).is_err());
}
