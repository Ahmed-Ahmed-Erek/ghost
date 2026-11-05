//! Compile-time KT mirror anchors (Phase 2B scope §6).
//!
//! Three officially-operated mirrors (EU + US + AP), pinned as Ed25519 public
//! keys. The handler takes an anchor slice as a parameter so tests can inject
//! their own keys; production call sites pass [`ANCHORS`].

/// A pinned log mirror: routing id plus its Ed25519 STH key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Anchor {
    /// Mirror routing identity (also the gossip `mirror_id`).
    pub id: &'static [u8],
    /// Ed25519 STH verification key.
    pub pubkey: [u8; 32],
}

// Release gating: there is no offline-signed production ceremony artifact in
// this source tree. Keeping the anchor set empty is fail-closed and prevents
// shipping dev-only mirror IDs in release builds.
pub static ANCHORS: &[Anchor] = &[];

/// Look up a mirror's anchor key. `anchors` is [`ANCHORS`] in production and
/// caller-supplied test keys under test.
#[must_use]
pub fn lookup_anchor<'a>(anchors: &'a [Anchor], mirror_id: &[u8]) -> Option<&'a [u8; 32]> {
    if cfg!(not(debug_assertions))
        && mirror_id
            .windows(b"-dev".len())
            .any(|window| window == b"-dev")
    {
        log::error!("Rejecting development KT mirror anchor in release build");
        return None;
    }

    anchors
        .iter()
        .find(|anchor| anchor.id == mirror_id)
        .map(|anchor| &anchor.pubkey)
}

/// Whether `mirror_id` is in the production anchor set.
#[must_use]
pub fn is_anchored(mirror_id: &[u8]) -> bool {
    lookup_anchor(ANCHORS, mirror_id).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn development_anchor_ids_are_rejected_in_release_builds() {
        let anchor = Anchor {
            id: b"mirror-dev-test",
            pubkey: [7; 32],
        };

        if cfg!(not(debug_assertions)) {
            assert_eq!(lookup_anchor(&[anchor], anchor.id), None);
        } else {
            assert_eq!(lookup_anchor(&[anchor], anchor.id), Some(&anchor.pubkey));
        }
    }
}
