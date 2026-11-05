use session_store::{SessionStore, StoredSession};
use tempfile::tempdir;

#[test]
fn test_session_store_lifecycle() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("session_store.bin");
    let master_key = [7u8; 32];

    // 1. Create a new session store
    let mut store = SessionStore::create_new(&file_path, master_key).unwrap();

    // 2. Insert some session
    let session = StoredSession {
        peer_id: "peer_alice".to_string(),
        root_key: [1u8; 32],
        n_send: 10,
        n_recv: 5,
        p_n_send: 4,
        remote_dh_pub: Some([2u8; 32]),
    };
    store.set_session(session).unwrap();

    // 3. Load the session store back
    let loaded_store = SessionStore::load_existing(&file_path, master_key).unwrap();
    let loaded_session = loaded_store.get_session("peer_alice").unwrap();

    assert_eq!(loaded_session.peer_id, "peer_alice");
    assert_eq!(loaded_session.root_key, [1u8; 32]);
    assert_eq!(loaded_session.n_send, 10);
    assert_eq!(loaded_session.n_recv, 5);
    assert_eq!(loaded_session.p_n_send, 4);
    assert_eq!(loaded_session.remote_dh_pub, Some([2u8; 32]));

    // 4. Try loading with wrong key - should fail
    let wrong_key = [9u8; 32];
    let fail_load = SessionStore::load_existing(&file_path, wrong_key);
    assert!(fail_load.is_err());
}
