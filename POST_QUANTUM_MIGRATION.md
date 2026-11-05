# Post-quantum identity migration status

This document describes the implementation in this repository, not a claim of
production readiness or an independent cryptographic audit.

## Algorithms and dependency status

- ML-KEM-768 is implemented for key establishment and is the algorithm specified
  by NIST FIPS 203. The application stores its private material in the encrypted
  SQLCipher database; profile PIN-derived encryption is also used where that
  key is available.
- ML-DSA-65 is implemented for identity signatures and MLS signatures, using
  the `ml-dsa` crate and the OpenMLS fork pinned in `Cargo.lock`.
- Ed25519 remains part of the migrated identity. Versioned identity bindings,
  X3DH prekey bundles, and linked-device pairing require both Ed25519 and
  ML-DSA-65 signatures. These are conjunctive checks, not fallback alternatives.
- MLS uses OpenMLS 0.9.1 with the `draft-ietf-mls-pq-ciphersuites` feature and
  the pinned OpenMLS 0.6.0 traits/credential crates. The selected suite is
  `MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65`; its code point is draft-specific,
  not a finalized interoperable standard. MLS message signatures are native
  ML-DSA-65 signatures; the MLS BasicCredential carries a versioned identity
  binding authenticated by both Ed25519 and ML-DSA-65.
- X-Wing follows `draft-connolly-cfrg-xwing-kem-11`. It is draft-specific, not
  a finalized RFC or FIPS standard. Its encoding must not be silently reused if
  the draft changes or a final specification differs.

## Implemented authentication coverage

- New profile identities include Ed25519 and ML-DSA-65 keypairs. The ML-DSA
  seed and generation are persisted and checked against the public key when
  loaded. Identity records use zeroizing key holders, and `Debug` output omits
  private key material.
- MLS group creation, key packages, joins, application messages, and commits
  use the draft ML-DSA suite. MLS credentials must contain a valid hybrid
  identity binding, and legacy Ed25519-only credentials/suites are rejected.
- Application messages and remote commits are bound to the transport sender's
  expected Ed25519 identity in the application receive path. Key-package
  admission checks the requested stable identity. MLS updates cannot silently
  replace a member credential; changed credentials require a verified rotation
  mechanism, which is not yet integrated.
- Linked-device QR and request messages use protocol version 2 and require
  Ed25519 plus ML-DSA-65 signatures. Device IDs must encode the corresponding
  Ed25519 identity. Trusted-device records reject key replacement unless a
  future authenticated rotation procedure permits it. Pairing IDs are claimed
  transactionally in the encrypted local database until their QR expiry, so
  restarting the app does not reopen a valid pairing link.
- Legacy MLS-only identities and unsigned/legacy pairing formats fail closed.
  Mnemonic-only recovery deliberately refuses to synthesize replacement
  hybrid keys; an encrypted database backup is required to preserve identity
  and sessions.

## Rotation, revocation, and interoperability limitations

`MlDsaKeyRotationCertificate` and the database rotation function verify
contiguous generations, the prior ML-DSA key's authorization, the new key's
proof of possession, and the stable Ed25519 identity's authorization before a
compare-and-swap local key update. Unauthenticated key replacement through the
ordinary identity-store function is rejected. However, the certificate is not
yet carried in MLS credentials, device pairing, or remote identity state. The
certificate format does not yet include expiration or a revocation mechanism,
and there is no persistent peer rotation-chain/replay/rollback store.
Consequently:

- Key rotation is not available end to end. A changed MLS member credential is
  rejected rather than accepted based on the locally verified certificate;
  no application-level rotation ceremony distributes or propagates it.
- Trusted-device key changes are rejected; there is no authenticated
  cross-device rotation flow.
- Generation values are checked for presence and equality with the local
  profile record, but remote generations are not yet checked against a
  persistent trusted generation chain.
- MLS/application peer lookup currently pins the expected stable Ed25519
  identity, not a separately established ML-DSA identity key for every
  contact. The credential requires both signatures, but a deployment still
  needs an authenticated out-of-band or previously trusted ML-DSA pin to
  prevent a replacement key from being rebound if the Ed25519 trust anchor is
  compromised (including by a future cryptographically relevant quantum
  computer).
- Certificate revocation, expiry, replay, rollback, and conflicting-chain
  checks are not implemented end to end. These limitations do not apply to
  the separate expiring device-pairing ID replay guard.
- Mixed-version peers that only support Ed25519 MLS or old pairing formats
  cannot join migrated sessions. There is no implicit downgrade or automatic
  conversion of an existing legacy MLS group.

These limitations mean that the identity migration is **not complete**. The
implemented MLS authentication uses ML-DSA for MLS signatures and requires a
dual-signed identity binding, but the repository does not yet provide the
requested complete rotation, revocation, and cross-device identity lifecycle.
Do not describe the whole product or every communication path as fully
post-quantum protected.

## Storage and recovery

Identity seed records are validated during loading and stored in the encrypted
application database; when the profile key is available, individual secret
records are additionally encrypted with domain-separated associated data.
ML-DSA database records carry explicit format version 1; older tables are
migrated with that version and unknown versions are rejected. Backups preserve
the encrypted database rather than exporting signing keys as plaintext.
Malformed key lengths, mismatched keypairs, decryption failures, and
unsupported identity formats return errors instead of replacing existing keys.
Mnemonic-only restoration is intentionally rejected because it cannot recover
the independently generated ML-DSA and ML-KEM private keys.

## Verification status

The MLS integration tests exercise hybrid group creation, joins, member
changes, application-message authentication, AAD authentication, tampered
credentials, wrong expected identities, and rejection of Ed25519-only MLS
credentials. Device-link tests exercise hybrid signing, tamper rejection,
identity binding, and in-process pairing replay rejection. Database tests
exercise persistent pairing claims and expiry. These are regression tests,
not independent review.

The exact commands and their results must be reported for each release or
change set. Passing compilation/tests does not establish protocol
interoperability, side-channel resistance, or production readiness. An
independent cryptographic and protocol review remains required.
