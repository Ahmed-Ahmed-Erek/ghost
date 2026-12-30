use openmls_rust_crypto::RustCrypto;
use openmls_sqlite_storage::{Codec, SqliteStorageProvider};
use openmls_traits::OpenMlsProvider;
use rusqlite::Connection;
use serde::{de::DeserializeOwned, Serialize};

#[derive(Default)]
pub struct JsonCodec {}

impl Codec for JsonCodec {
    type Error = serde_json::Error;

    fn to_vec<T: Serialize>(value: &T) -> Result<Vec<u8>, Self::Error> {
        serde_json::to_vec(value)
    }

    fn from_slice<T: DeserializeOwned>(slice: &[u8]) -> Result<T, Self::Error> {
        serde_json::from_slice(slice)
    }
}

pub struct SqlCipherMlsProvider<'a> {
    crypto: RustCrypto,
    storage: SqliteStorageProvider<JsonCodec, &'a Connection>,
}

pub fn with_sqlcipher_mls_provider<T>(
    operation: impl FnOnce(&SqlCipherMlsProvider<'_>) -> Result<T, String>,
) -> Result<T, String> {
    let database = crate::db::get_db().ok_or_else(|| "Database is not initialized".to_string())?;
    let mut connection = database
        .lock()
        .map_err(|error| format!("Database lock poisoned: {error}"))?;

    {
        let mut storage = SqliteStorageProvider::<JsonCodec, _>::new(&mut *connection);
        storage
            .run_migrations()
            .map_err(|error| format!("OpenMLS SQLCipher migration failed: {error}"))?;
    }

    let provider = SqlCipherMlsProvider::new(&connection);
    operation(&provider)
}

impl<'a> SqlCipherMlsProvider<'a> {
    pub fn new(connection: &'a Connection) -> Self {
        Self {
            crypto: RustCrypto::default(),
            storage: SqliteStorageProvider::new(connection),
        }
    }
}

impl<'a> OpenMlsProvider for SqlCipherMlsProvider<'a> {
    type CryptoProvider = RustCrypto;
    type RandProvider = RustCrypto;
    type StorageProvider = SqliteStorageProvider<JsonCodec, &'a Connection>;

    fn storage(&self) -> &Self::StorageProvider {
        &self.storage
    }

    fn crypto(&self) -> &Self::CryptoProvider {
        &self.crypto
    }

    fn rand(&self) -> &Self::RandProvider {
        &self.crypto
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_crypto::mls::{MlsGroup, MlsIdentity};
    use ed25519_dalek::SigningKey;

    #[test]
    fn group_state_reloads_from_sqlite_storage() -> Result<(), Box<dyn std::error::Error>> {
        let mut connection = Connection::open_in_memory()?;
        connection.execute_batch(
            "PRAGMA key = \"x'4242424242424242424242424242424242424242424242424242424242424242'\";",
        )?;
        let cipher_version: String =
            connection.query_row("PRAGMA cipher_version", [], |row| row.get(0))?;
        assert!(!cipher_version.is_empty());
        let mut migrations = SqliteStorageProvider::<JsonCodec, _>::new(&mut connection);
        migrations.run_migrations()?;

        let ed_seed = [0x42; 32];
        let pq_seed = [0x24; 32];
        let identity_key = SigningKey::from_bytes(&ed_seed).verifying_key().to_bytes();
        let group_id = b"persisted-mls-group";
        let public_key = {
            let provider = SqlCipherMlsProvider::new(&connection);
            let identity =
                MlsIdentity::from_hybrid_seed(&identity_key, &ed_seed, &pq_seed, 1, &provider)?;
            let public_key = identity.public_key().to_vec();
            let group = MlsGroup::create(group_id, identity, &provider)?;
            assert_eq!(group.epoch(), 0);
            public_key
        };

        let provider = SqlCipherMlsProvider::new(&connection);
        let identity =
            MlsIdentity::from_hybrid_seed(&identity_key, &ed_seed, &pq_seed, 1, &provider)?;
        assert_eq!(identity.public_key(), public_key);
        let group = MlsGroup::load(group_id, identity, provider.storage())?;
        assert_eq!(group.group_id(), group_id);
        assert_eq!(group.epoch(), 0);
        Ok(())
    }
}
