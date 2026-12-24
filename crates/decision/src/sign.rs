use std::fmt;

use ed25519_dalek::{Signer as _, SigningKey};
use sha2::{Digest, Sha256};

use crate::canonical;
use crate::hex;
use crate::record::{DecisionRecord, Signature};

pub const ALGORITHM: &str = "ed25519";
pub const ENV_SIGNING_KEY: &str = "APS_DECISION_SIGNING_KEY";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignerError {
    MalformedSeed,
    MalformedKey,
    Encoding,
}

impl fmt::Display for SignerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SignerError::MalformedSeed => {
                f.write_str("the signing seed must be 32 bytes of lowercase hex")
            }
            SignerError::MalformedKey => {
                f.write_str("the signing key environment variable is not valid UTF-8")
            }
            SignerError::Encoding => f.write_str("the record could not be encoded for signing"),
        }
    }
}

impl std::error::Error for SignerError {}

#[derive(Clone)]
pub struct DecisionSigner {
    key: SigningKey,
}

impl fmt::Debug for DecisionSigner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecisionSigner")
            .field("public_key", &self.public_key_hex())
            .field("secret", &"<redacted>")
            .finish()
    }
}

impl DecisionSigner {
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self {
            key: SigningKey::from_bytes(&seed),
        }
    }

    pub fn from_seed_hex(text: &str) -> Result<Self, SignerError> {
        let seed = hex::decode_array::<32>(text.trim()).map_err(|_| SignerError::MalformedSeed)?;
        Ok(Self::from_seed(seed))
    }

    pub fn from_env() -> Result<Option<Self>, SignerError> {
        match std::env::var(ENV_SIGNING_KEY) {
            Err(std::env::VarError::NotPresent) => Ok(None),
            Err(std::env::VarError::NotUnicode(_)) => Err(SignerError::MalformedKey),
            Ok(value) if value.trim().is_empty() => Ok(None),
            Ok(value) => Self::from_seed_hex(&value).map(Some),
        }
    }

    pub fn public_key_bytes(&self) -> [u8; 32] {
        self.key.verifying_key().to_bytes()
    }

    pub fn public_key_hex(&self) -> String {
        hex::encode(&self.public_key_bytes())
    }

    pub fn key_id(&self) -> String {
        key_id_for(&self.public_key_bytes())
    }

    pub fn sign_record(&self, record: &mut DecisionRecord) -> Result<(), SignerError> {
        record.signature = None;
        record.signature_note = None;
        let payload = record.signing_bytes().map_err(|_| SignerError::Encoding)?;
        let signature = self.key.sign(&payload);
        record.signature = Some(Signature {
            algorithm: ALGORITHM.to_string(),
            key_id: self.key_id(),
            public_key: self.public_key_hex(),
            signed_sha256: canonical::sha256_hex(&payload),
            value: hex::encode(&signature.to_bytes()),
        });
        Ok(())
    }
}

pub fn key_id_for(public_key: &[u8; 32]) -> String {
    hex::encode(&Sha256::digest(public_key)[..8])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::{Decision, Issuer, Lifecycle, LifecycleState, Payment};

    fn record() -> DecisionRecord {
        DecisionRecord::new(
            "pd_00000000000000000000000000000001".to_string(),
            1_765_000_000,
            "near:testnet".to_string(),
            Issuer {
                component: "triagepay-aps-api".to_string(),
                version: "0.1.0".to_string(),
            },
            Payment {
                intent_id: "aps2_test_00001".to_string(),
                payee: "gateway.testnet".to_string(),
                asset: "usdc.testnet".to_string(),
                amount_atomic: "1000000".to_string(),
                memo: "aps2_test_00001".to_string(),
                signer_id: "payer.testnet".to_string(),
                payer: None,
                requirements_sha256: None,
            },
            Decision::Rejected,
            Lifecycle {
                state: LifecycleState::Rejected,
                attempt: 0,
            },
        )
    }

    #[test]
    fn sign_then_verify_the_signed_bytes() {
        let signer = DecisionSigner::from_seed([7u8; 32]);
        let mut value = record();
        signer.sign_record(&mut value).expect("signs");
        let signature = value.signature.clone().expect("signature present");
        assert_eq!(signature.algorithm, ALGORITHM);
        assert_eq!(signature.key_id, signer.key_id());
        assert_eq!(signature.public_key, signer.public_key_hex());
        assert!(value.signature_note.is_none());

        let payload = value.signing_bytes().expect("canonical");
        assert_eq!(signature.signed_sha256, canonical::sha256_hex(&payload));
        let verifying =
            ed25519_dalek::VerifyingKey::from_bytes(&signer.public_key_bytes()).expect("valid key");
        let bytes = hex::decode_array::<64>(&signature.value).expect("64 bytes");
        verifying
            .verify_strict(&payload, &ed25519_dalek::Signature::from_bytes(&bytes))
            .expect("signature verifies");
    }

    #[test]
    fn different_seeds_produce_different_keys() {
        let first = DecisionSigner::from_seed([1u8; 32]);
        let second = DecisionSigner::from_seed([2u8; 32]);
        assert_ne!(first.public_key_hex(), second.public_key_hex());
        assert_ne!(first.key_id(), second.key_id());
    }

    #[test]
    fn malformed_seeds_are_rejected_without_echoing_them() {
        assert!(matches!(
            DecisionSigner::from_seed_hex("zz"),
            Err(SignerError::MalformedSeed)
        ));
        assert!(matches!(
            DecisionSigner::from_seed_hex(&"0".repeat(62)),
            Err(SignerError::MalformedSeed)
        ));
    }

    #[test]
    fn debug_never_prints_the_secret() {
        let signer = DecisionSigner::from_seed([9u8; 32]);
        let shown = format!("{signer:?}");
        assert!(shown.contains("<redacted>"));
        assert!(!shown.contains(&hex::encode(&[9u8; 32])));
    }
}
