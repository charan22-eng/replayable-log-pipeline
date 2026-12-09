use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};

use crate::model::{Frame, sha256};

#[derive(Serialize, Deserialize)]
pub struct Manifest {
    pub version: u8,
    pub event_id: String,
    pub source: String,
    pub received: String,
    pub segment: String,
    pub transport: String,
    pub framing: String,
    pub bytes: usize,
    pub sha256: String,
}

#[derive(Serialize, Deserialize)]
pub struct Evidence {
    pub manifest: Manifest,
    pub payload_base64: String,
    pub public_key_hex: String,
    pub signature_hex: String,
}

pub fn make(id: String, segment: String, frame: &Frame, seed: &str) -> Result<Evidence> {
    frame.verify()?;
    let manifest = Manifest {
        version: 1,
        event_id: id,
        source: frame.source.id.clone(),
        received: frame.received.to_rfc3339(),
        segment,
        transport: frame.transport.clone(),
        framing: frame.framing.clone(),
        bytes: frame.bytes,
        sha256: frame.sha256.clone(),
    };
    let bytes: [u8; 32] = hex::decode(seed)?
        .try_into()
        .ok()
        .context("signing seed must contain 32 bytes")?;
    let key = SigningKey::from_bytes(&bytes);
    let signature = key.sign(&serde_json::to_vec(&manifest)?);
    Ok(Evidence {
        manifest,
        payload_base64: STANDARD.encode(&frame.payload),
        public_key_hex: hex::encode(key.verifying_key().to_bytes()),
        signature_hex: hex::encode(signature.to_bytes()),
    })
}

pub fn verify(evidence: &Evidence, trusted: Option<&str>) -> Result<Vec<u8>> {
    ensure!(
        evidence.manifest.version == 1,
        "unsupported evidence format"
    );
    if let Some(trusted) = trusted {
        ensure!(
            trusted.eq_ignore_ascii_case(&evidence.public_key_hex),
            "evidence key differs from trusted key"
        );
    }
    let bytes: [u8; 32] = hex::decode(&evidence.public_key_hex)?
        .try_into()
        .ok()
        .context("invalid public key")?;
    let key = VerifyingKey::from_bytes(&bytes)?;
    let signature = Signature::from_slice(&hex::decode(&evidence.signature_hex)?)?;
    key.verify_strict(&serde_json::to_vec(&evidence.manifest)?, &signature)?;
    let raw = STANDARD.decode(&evidence.payload_base64)?;
    ensure!(
        raw.len() == evidence.manifest.bytes && sha256(&raw) == evidence.manifest.sha256,
        "payload checksum mismatch"
    );
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Source;

    #[test]
    fn signs_and_detects_a_changed_payload() {
        let bytes = vec![0, 0xFF, 10, 13];
        let frame = Frame::new(Source::default(), "file", "whole", bytes.clone());
        let mut bundle = make(
            "sample-id".into(),
            "segment".into(),
            &frame,
            &"01".repeat(32),
        )
        .unwrap();
        assert_eq!(
            verify(&bundle, Some(&bundle.public_key_hex)).unwrap(),
            bytes
        );
        bundle.payload_base64 = STANDARD.encode([0, 255, 10, 12]);
        assert!(verify(&bundle, None).is_err());
    }
}
