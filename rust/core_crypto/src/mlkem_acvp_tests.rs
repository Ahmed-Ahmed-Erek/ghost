#![allow(deprecated)]

use crate::identity::HybridKyberKeyPair;
use ml_kem::{
    DecapsulationKey, EncapsulationKey, ExpandedDecapsulationKey, ExpandedKeyEncoding, KeyExport,
    MlKem768, Seed,
};
use serde::Deserialize;
use serde_json::Value;

const KEYGEN_PROMPT: &str = include_str!("../testdata/acvp/ml-kem-768-fips203/keygen_prompt.json");
const KEYGEN_EXPECTED: &str =
    include_str!("../testdata/acvp/ml-kem-768-fips203/keygen_expected.json");
const ENCAP_PROMPT: &str = include_str!("../testdata/acvp/ml-kem-768-fips203/encap_prompt.json");
const ENCAP_EXPECTED: &str =
    include_str!("../testdata/acvp/ml-kem-768-fips203/encap_expected.json");

const ML_KEM_768_PUBLIC_KEY_BYTES: usize = 1184;
const ML_KEM_768_PKE_SECRET_KEY_BYTES: usize = 1152;
const ML_KEM_768_SECRET_KEY_BYTES: usize = 2400;
const ML_KEM_768_CIPHERTEXT_BYTES: usize = 1088;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AcvpSet {
    vs_id: u64,
    algorithm: String,
    mode: String,
    revision: String,
    is_sample: bool,
    test_groups: Vec<AcvpGroup>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AcvpGroup {
    tg_id: u64,
    #[serde(default)]
    test_type: Option<String>,
    #[serde(default)]
    parameter_set: Option<String>,
    #[serde(default)]
    function: Option<String>,
    tests: Vec<Value>,
}

fn parse_pair(prompt: &str, expected: &str, mode: &str, is_sample: bool) -> (AcvpSet, AcvpSet) {
    let prompt: AcvpSet = serde_json::from_str(prompt).expect("official ACVP prompt JSON parses");
    let expected: AcvpSet =
        serde_json::from_str(expected).expect("official ACVP expected-results JSON parses");

    for set in [&prompt, &expected] {
        assert_eq!(set.vs_id, 42);
        assert_eq!(set.algorithm, "ML-KEM");
        assert_eq!(set.mode, mode);
        assert_eq!(set.revision, "FIPS203");
        assert_eq!(set.is_sample, is_sample);
    }
    assert_eq!(prompt.test_groups.len(), expected.test_groups.len());
    for (prompt_group, expected_group) in prompt.test_groups.iter().zip(&expected.test_groups) {
        assert_eq!(prompt_group.tg_id, expected_group.tg_id);
        assert_eq!(prompt_group.tests.len(), expected_group.tests.len());
        if let Some(parameter_set) = &prompt_group.parameter_set {
            assert_eq!(parameter_set, "ML-KEM-768");
        }
    }
    (prompt, expected)
}

fn bytes(test: &Value, field: &str) -> Vec<u8> {
    hex::decode(
        test.get(field)
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("ACVP case is missing {field}")),
    )
    .unwrap_or_else(|error| panic!("ACVP field {field} is not valid hex: {error}"))
}

fn expected_group(set: &AcvpSet, tg_id: u64) -> &AcvpGroup {
    set.test_groups
        .iter()
        .find(|group| group.tg_id == tg_id)
        .unwrap_or_else(|| panic!("ACVP expected-results group {tg_id} is missing"))
}

#[test]
fn official_acvp_mlkem_768_fips203_keygen() {
    let (prompt, expected) = parse_pair(KEYGEN_PROMPT, KEYGEN_EXPECTED, "keyGen", false);
    assert_eq!(prompt.test_groups.len(), 1);
    let prompt_group = &prompt.test_groups[0];
    assert_eq!(prompt_group.tg_id, 2);
    assert_eq!(prompt_group.test_type.as_deref(), Some("AFT"));
    assert_eq!(prompt_group.tests.len(), 25);
    let expected_group = expected_group(&expected, prompt_group.tg_id);

    for (input, output) in prompt_group.tests.iter().zip(&expected_group.tests) {
        assert_eq!(input["tcId"], output["tcId"]);
        let mut seed_bytes = bytes(input, "d");
        seed_bytes.extend(bytes(input, "z"));
        let seed = Seed::try_from(seed_bytes.as_slice()).expect("d||z has 64 bytes");
        let keypair = DecapsulationKey::<MlKem768>::from_seed(seed);
        let public_key = keypair.encapsulation_key().to_bytes();
        let secret_key = keypair.to_expanded_bytes();

        assert_eq!(public_key.as_ref(), bytes(output, "ek"));
        assert_eq!(secret_key.as_ref(), bytes(output, "dk"));

        let restored = HybridKyberKeyPair::from_bytes(public_key.as_ref(), secret_key.as_ref())
            .expect("aws-lc-rs accepts the official FIPS 203 keypair bytes");
        restored
            .verify_consistency()
            .expect("aws-lc-rs validates the official FIPS 203 keypair");

        seed_bytes.fill(0);
    }
}

#[test]
fn official_acvp_mlkem_768_fips203_encapsulation_and_decapsulation() {
    use ml_kem::kem::Decapsulate;

    let (prompt, expected) = parse_pair(ENCAP_PROMPT, ENCAP_EXPECTED, "encapDecap", true);
    let encapsulation_group = prompt
        .test_groups
        .iter()
        .find(|group| group.tg_id == 2)
        .expect("official ML-KEM-768 encapsulation group exists");
    assert_eq!(
        encapsulation_group.function.as_deref(),
        Some("encapsulation")
    );
    assert_eq!(encapsulation_group.test_type.as_deref(), Some("AFT"));
    assert_eq!(encapsulation_group.tests.len(), 25);
    let encapsulation_expected = expected_group(&expected, encapsulation_group.tg_id);

    for (input, output) in encapsulation_group
        .tests
        .iter()
        .zip(&encapsulation_expected.tests)
    {
        assert_eq!(input["tcId"], output["tcId"]);
        let ek_bytes = bytes(input, "ek");
        let randomness = bytes(input, "m");
        let ek = EncapsulationKey::<MlKem768>::new(
            &ek_bytes
                .as_slice()
                .try_into()
                .expect("official ML-KEM-768 encapsulation key has the FIPS 203 length"),
        )
        .expect("official ACVP encapsulation key parses");
        let randomness = ml_kem::B32::try_from(randomness.as_slice())
            .expect("official encapsulation randomness has 32 bytes");
        let (ciphertext, shared_secret) = ek.encapsulate_deterministic(&randomness);
        assert_eq!(ciphertext.as_ref(), bytes(output, "c"));
        assert_eq!(shared_secret.as_ref(), bytes(output, "k"));
    }

    let decapsulation_group = prompt
        .test_groups
        .iter()
        .find(|group| group.tg_id == 5)
        .expect("official ML-KEM-768 decapsulation group exists");
    assert_eq!(
        decapsulation_group.function.as_deref(),
        Some("decapsulation")
    );
    assert_eq!(decapsulation_group.test_type.as_deref(), Some("VAL"));
    assert_eq!(decapsulation_group.tests.len(), 10);
    let decapsulation_expected = expected_group(&expected, decapsulation_group.tg_id);

    for (input, output) in decapsulation_group
        .tests
        .iter()
        .zip(&decapsulation_expected.tests)
    {
        assert_eq!(input["tcId"], output["tcId"]);
        let secret_key = bytes(input, "dk");
        let ciphertext = bytes(input, "c");
        assert_eq!(secret_key.len(), ML_KEM_768_SECRET_KEY_BYTES);
        assert_eq!(ciphertext.len(), ML_KEM_768_CIPHERTEXT_BYTES);
        let public_key = &secret_key[ML_KEM_768_PKE_SECRET_KEY_BYTES
            ..ML_KEM_768_PKE_SECRET_KEY_BYTES + ML_KEM_768_PUBLIC_KEY_BYTES];

        let aws_lc_keypair = HybridKyberKeyPair::from_bytes(public_key, &secret_key)
            .expect("aws-lc-rs loads the official FIPS 203 decapsulation key");
        assert_eq!(
            aws_lc_keypair.decapsulate(&ciphertext).unwrap(),
            bytes(output, "k")
        );

        let expanded = ExpandedDecapsulationKey::<MlKem768>::try_from(secret_key.as_slice())
            .expect("official decapsulation key has the FIPS 203 expanded length");
        let rustcrypto_keypair = DecapsulationKey::<MlKem768>::from_expanded_bytes(&expanded)
            .expect("RustCrypto loads the official ACVP decapsulation key");
        let ciphertext = ml_kem::Ciphertext::<MlKem768>::try_from(ciphertext.as_slice())
            .expect("official ciphertext has the FIPS 203 length");
        assert_eq!(
            rustcrypto_keypair.decapsulate(&ciphertext).as_ref(),
            bytes(output, "k")
        );
    }
}
