use crate::backup::{
    chunk_backup_blob, decode_backup_blob, derive_backup_key_from_mnemonic,
    derive_legacy_backup_key, encode_backup_blob, generate_backup_mnemonic,
    join_backup_blob_chunks, open_backup, seal_backup, BACKUP_AAD_V2, BACKUP_MAGIC_V2,
    BACKUP_SALT_LEN,
};

#[test]
fn mnemonic_is_24_words_and_derives_deterministically() {
    let phrase = generate_backup_mnemonic().expect("mnemonic generation failed");
    assert_eq!(phrase.split_whitespace().count(), 24);
    let salt = [7u8; BACKUP_SALT_LEN];
    let first = derive_backup_key_from_mnemonic(&phrase, &salt).expect("derive failed");
    let second = derive_backup_key_from_mnemonic(&phrase, &salt).expect("derive failed");
    assert_eq!(first.as_ref(), second.as_ref());
}

#[test]
fn invalid_mnemonic_is_rejected() {
    assert!(derive_backup_key_from_mnemonic("not a valid bip39 phrase", &[0u8; 16]).is_err());
}

#[test]
fn compact_blob_and_chunks_round_trip() {
    let salt = [9u8; BACKUP_SALT_LEN];
    let key = derive_legacy_backup_key("offline passphrase", &salt).expect("derive failed");
    let frame = seal_backup(
        b"encrypted database snapshot",
        &key,
        &salt,
        BACKUP_MAGIC_V2,
        BACKUP_AAD_V2,
    )
    .expect("seal failed");
    let blob = encode_backup_blob(&frame).expect("encode failed");
    assert!(blob.starts_with("GHSTBK02:B64:"));
    let decoded = decode_backup_blob(blob.as_bytes()).expect("decode failed");
    let opened = open_backup(&decoded, &key).expect("open failed");
    assert_eq!(&*opened, b"encrypted database snapshot");

    let chunks = chunk_backup_blob(&blob, 64).expect("chunk failed");
    let joined = join_backup_blob_chunks(&chunks).expect("join failed");
    assert_eq!(joined, blob);
}

#[test]
fn corrupted_frame_fails_closed() {
    let salt = [3u8; BACKUP_SALT_LEN];
    let key = derive_legacy_backup_key("passphrase", &salt).expect("derive failed");
    let mut frame = seal_backup(
        b"secret database",
        &key,
        &salt,
        BACKUP_MAGIC_V2,
        BACKUP_AAD_V2,
    )
    .expect("seal failed");
    let last = frame.last_mut().expect("frame contains ciphertext");
    *last ^= 0x01;
    assert!(open_backup(&frame, &key).is_err());
}
