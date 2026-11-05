use ghost_sovereign_core::api::{GroupCallSession, ParticipantMediaState};
use ghost_sovereign_core::db;

#[tokio::test]
async fn group_call_creates_persists_and_joins() {
    let dir = std::env::temp_dir().join(format!("ghost_gc_e2e_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("gc_e2e.db").to_string_lossy().to_string();
    let _ = std::fs::remove_file(&db_path);
    db::db_init_with_key(db_path, &[0x42; 32]).unwrap();

    let now = chrono::Utc::now().timestamp_millis();
    let group_id = "group_e2e_1".to_string();
    let host_id = "host_e2e_1".to_string();
    db::create_group(&group_id, "E2E Group", &host_id, "key1", now).unwrap();

    let call_id = format!("group_call_{}", uuid::Uuid::new_v4());
    let session = GroupCallSession {
        call_id: call_id.clone(),
        group_id: group_id.clone(),
        host_id: host_id.clone(),
        created_at: now,
        participants: vec![],
        max_participants: 5,
        recording_enabled: false,
        screen_share_enabled: true,
    };
    db::create_group_call_session(&session).unwrap();

    let loaded = db::get_group_call_session(&call_id)
        .unwrap()
        .expect("session must persist");
    assert_eq!(loaded.call_id, call_id);
    assert_eq!(loaded.participants.len(), 1);
    assert_eq!(loaded.participants[0].participant_id, host_id);

    let mut joined = loaded.clone();
    joined.participants.push(ParticipantMediaState {
        participant_id: "peer2".to_string(),
        display_name: "Peer2".to_string(),
        tracks: vec![],
        is_host: false,
        joined_at: chrono::Utc::now().timestamp_millis(),
    });
    db::update_group_call_session(&joined).unwrap();

    let reloaded = db::get_group_call_session(&call_id)
        .unwrap()
        .expect("session must persist after join");
    assert_eq!(reloaded.participants.len(), 2);

    db::end_group_call_session(&call_id).unwrap();
    let after_end = db::get_group_call_session(&call_id).unwrap();
    assert!(after_end.is_none());
}
