use sha2::{Digest, Sha256};

pub struct Fingerprint;

impl Fingerprint {
    /// Compute a safety number or cryptographic fingerprint for two public keys.
    /// This fingerprint is symmetric (it outputs the same value regardless of the argument order).
    pub fn compute(alice_pub: &[u8], bob_pub: &[u8]) -> String {
        let mut sorted_keys = [alice_pub, bob_pub];
        sorted_keys.sort();

        let mut hasher = Sha256::new();
        hasher.update(sorted_keys[0]);
        hasher.update(sorted_keys[1]);
        let result = hasher.finalize();

        // Format as groups of 5 digits or characters
        let mut hex_rep = hex::encode(result);
        hex_rep.truncate(30);
        let mut fingerprint = String::new();
        for (i, c) in hex_rep.chars().enumerate() {
            if i > 0 && i % 5 == 0 {
                fingerprint.push(' ');
            }
            fingerprint.push(c.to_ascii_uppercase());
        }
        fingerprint
    }
}
