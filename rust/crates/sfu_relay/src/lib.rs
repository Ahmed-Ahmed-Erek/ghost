#![doc = "NOT an SFU. Group-call signaling mesh router only, max 5 participants. Media stays peer-to-peer via WebRTC."]

use std::collections::HashSet;

pub const MAX_SIGNALING_PARTICIPANTS: usize = 5;
pub const MAX_SIGNAL_PAYLOAD_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SignalKind {
    JoinOffer,
    JoinAnswer,
    Leave,
    MediaUpdate,
    IceCandidate,
    ParticipantJoined,
    ParticipantLeft,
    ParticipantMediaUpdate,
    ScreenShare,
    Ended,
}

impl SignalKind {
    fn requires_recipient(self) -> bool {
        matches!(
            self,
            Self::JoinOffer | Self::JoinAnswer | Self::IceCandidate
        )
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RoutedSignal {
    pub recipient_id: String,
}

/// Validates and routes signaling metadata only. Media remains in the
/// participants' Flutter WebRTC peer connections; this is not an SFU.
#[derive(Clone, Copy, Debug, Default)]
pub struct SignalingMeshRouter;

impl SignalingMeshRouter {
    pub fn route(
        &self,
        roster: &[String],
        sender_id: &str,
        recipient_id: Option<&str>,
        kind: SignalKind,
        payload: &str,
    ) -> Result<Vec<RoutedSignal>, String> {
        if payload.len() > MAX_SIGNAL_PAYLOAD_BYTES {
            return Err("Group-call signaling payload exceeds the size limit".into());
        }

        let sender_id = sender_id.trim();
        if sender_id.is_empty() {
            return Err("Group-call signaling sender cannot be empty".into());
        }

        let mut members = HashSet::with_capacity(roster.len());
        for member_id in roster {
            let member_id = member_id.trim();
            if member_id.is_empty() || !members.insert(member_id) {
                return Err("Group-call roster contains an empty or duplicate participant".into());
            }
        }
        if members.len() < 2 || members.len() > MAX_SIGNALING_PARTICIPANTS {
            return Err(format!(
                "Signaling mesh supports 2 to {MAX_SIGNALING_PARTICIPANTS} total participants"
            ));
        }
        if !members.contains(sender_id) {
            return Err("Group-call signaling sender is not a participant".into());
        }

        let recipient_id = match recipient_id {
            Some(recipient) if recipient.trim().is_empty() => {
                return Err("Group-call signaling recipient cannot be empty".into());
            }
            Some(recipient) => Some(recipient.trim()),
            None => None,
        };
        let recipients = match recipient_id {
            Some(recipient) => {
                if recipient == sender_id || !members.contains(recipient) {
                    return Err("Group-call signaling recipient is not another participant".into());
                }
                vec![recipient]
            }
            None if kind.requires_recipient() => {
                return Err("This signaling message requires a participant recipient".into());
            }
            None => members
                .into_iter()
                .filter(|member_id| *member_id != sender_id)
                .collect(),
        };

        let mut recipients = recipients;
        recipients.sort_unstable();
        Ok(recipients
            .into_iter()
            .map(|recipient_id| RoutedSignal {
                recipient_id: recipient_id.to_owned(),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::{SignalKind, SignalingMeshRouter};

    fn roster() -> Vec<String> {
        ["alice", "bob", "carol"]
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn routes_offer_only_to_selected_participant() {
        let routed = SignalingMeshRouter
            .route(
                &roster(),
                "alice",
                Some("bob"),
                SignalKind::JoinOffer,
                "sdp",
            )
            .expect("valid offer should route");

        assert_eq!(routed.len(), 1);
        assert_eq!(routed[0].recipient_id, "bob");
    }

    #[test]
    fn fans_out_broadcast_signal_to_every_other_participant() {
        let routed = SignalingMeshRouter
            .route(
                &roster(),
                "alice",
                None,
                SignalKind::ParticipantJoined,
                "{}",
            )
            .expect("valid announcement should route");

        assert_eq!(
            routed
                .into_iter()
                .map(|signal| signal.recipient_id)
                .collect::<Vec<_>>(),
            ["bob", "carol"]
        );
    }

    #[test]
    fn rejects_out_of_roster_and_oversized_groups() {
        assert!(SignalingMeshRouter
            .route(
                &roster(),
                "mallory",
                Some("bob"),
                SignalKind::JoinOffer,
                "sdp"
            )
            .is_err());

        let oversized = (0..6).map(|id| format!("peer-{id}")).collect::<Vec<_>>();
        assert!(SignalingMeshRouter
            .route(
                &oversized,
                "peer-0",
                Some("peer-1"),
                SignalKind::JoinOffer,
                "sdp"
            )
            .is_err());
    }

    #[test]
    fn requires_recipient_for_offer_and_rejects_self_route() {
        assert!(SignalingMeshRouter
            .route(&roster(), "alice", None, SignalKind::JoinOffer, "sdp")
            .is_err());
        assert!(SignalingMeshRouter
            .route(
                &roster(),
                "alice",
                Some("alice"),
                SignalKind::JoinOffer,
                "sdp"
            )
            .is_err());
    }

    #[test]
    fn rejects_single_member_rosters_and_empty_explicit_recipients() {
        let single_member = vec!["alice".to_owned()];
        assert!(SignalingMeshRouter
            .route(
                &single_member,
                "alice",
                Some("bob"),
                SignalKind::JoinOffer,
                "sdp"
            )
            .is_err());
        assert!(SignalingMeshRouter
            .route(
                &roster(),
                "alice",
                Some(" "),
                SignalKind::ParticipantJoined,
                "{}"
            )
            .is_err());
    }

    #[test]
    fn rejects_duplicate_roster_entries_and_oversized_payloads() {
        let duplicate_roster = vec!["alice".to_owned(), "alice".to_owned()];
        assert!(SignalingMeshRouter
            .route(
                &duplicate_roster,
                "alice",
                Some("alice"),
                SignalKind::JoinOffer,
                "sdp"
            )
            .is_err());
        assert!(SignalingMeshRouter
            .route(
                &roster(),
                "alice",
                Some("bob"),
                SignalKind::JoinOffer,
                &"x".repeat(64 * 1024 + 1)
            )
            .is_err());
    }
}
