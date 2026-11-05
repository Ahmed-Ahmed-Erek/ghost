use anyhow::{anyhow, Result};
#[cfg(feature = "mlkem-aws-lc")]
use core_crypto::identity::HybridKyberKeyPair;

pub const KYBER768_PUBLIC_KEY_BYTES: usize = 1184;
pub const KYBER768_SECRET_KEY_BYTES: usize = 2400;
pub const KYBER768_CIPHERTEXT_BYTES: usize = 1088;
pub const KYBER768_SHARED_SECRET_BYTES: usize = 32;

pub fn generate_keypair() -> Result<(Vec<u8>, Vec<u8>)> {
    #[cfg(feature = "mlkem-aws-lc")]
    {
        let keypair = HybridKyberKeyPair::generate().map_err(|error| anyhow!(error))?;
        Ok((
            keypair.public_key_bytes(),
            keypair.secret_key_bytes().map_err(|error| anyhow!(error))?,
        ))
    }
    #[cfg(not(feature = "mlkem-aws-lc"))]
    {
        Err(anyhow!(
            "ML-KEM-768 is disabled; hybrid identity generation is unavailable"
        ))
    }
}
