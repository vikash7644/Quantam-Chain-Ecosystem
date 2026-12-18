//! Minimal deterministic proof-of-work primitives for Fleur block headers.
//!
//! This module is not yet wired into Blockchain::apply_block. It deliberately
//! keeps target validation separate until canonical consensus integration.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const HEADER_DOMAIN: &[u8] = b"FLEUR_POW_HEADER_V1";

/// Fixed-width header fields make the hashed preimage unambiguous.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowHeader {
    pub height: u64,
    pub previous_hash: [u8; 32],
    pub transactions_root: [u8; 32],
    pub timestamp: u64,
    /// Big-endian target. A hash is valid when hash <= target.
    pub target: [u8; 32],
    pub nonce: u64,
}

impl PowHeader {
    /// Bitcoin-style double SHA-256 over a domain-separated fixed-width header.
    pub fn pow_hash(&self) -> [u8; 32] {
        let mut bytes = Vec::with_capacity(HEADER_DOMAIN.len() + 8 * 3 + 32 * 3);
        bytes.extend_from_slice(HEADER_DOMAIN);
        bytes.extend_from_slice(&self.height.to_be_bytes());
        bytes.extend_from_slice(&self.previous_hash);
        bytes.extend_from_slice(&self.transactions_root);
        bytes.extend_from_slice(&self.timestamp.to_be_bytes());
        bytes.extend_from_slice(&self.target);
        bytes.extend_from_slice(&self.nonce.to_be_bytes());

        let first = Sha256::digest(&bytes);
        Sha256::digest(first).into()
    }

    /// Verify the proof against the target committed in this header.
    pub fn meets_target(&self) -> bool {
        self.pow_hash() <= self.target
    }
}

/// Verify that a candidate header is linked to the expected chain tip and
/// satisfies its committed PoW target. Difficulty-transition rules remain
/// the responsibility of the future consensus integration.
pub fn verify_pow_header(
    header: &PowHeader,
    expected_height: u64,
    expected_previous_hash: &[u8; 32],
) -> Result<(), PowError> {
    if header.height != expected_height {
        return Err(PowError::BadHeight);
    }
    if &header.previous_hash != expected_previous_hash {
        return Err(PowError::BadParent);
    }
    if !header.meets_target() {
        return Err(PowError::InsufficientWork);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowError {
    BadHeight,
    BadParent,
    InsufficientWork,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn easy_header() -> PowHeader {
        PowHeader {
            height: 1,
            previous_hash: [7; 32],
            transactions_root: [9; 32],
            timestamp: 1_800_000_000,
            target: [0xff; 32],
            nonce: 0,
        }
    }

    #[test]
    fn maximum_target_accepts_any_hash_and_header_is_deterministic() {
        let header = easy_header();
        assert!(header.meets_target());
        assert_eq!(header.pow_hash(), header.pow_hash());
    }

    #[test]
    fn zero_target_rejects_normal_candidate() {
        let mut header = easy_header();
        header.target = [0; 32];
        assert!(!header.meets_target());
        assert_eq!(
            verify_pow_header(&header, 1, &[7; 32]),
            Err(PowError::InsufficientWork)
        );
    }

    #[test]
    fn verifier_checks_height_and_parent_before_work() {
        let header = easy_header();
        assert_eq!(
            verify_pow_header(&header, 2, &[7; 32]),
            Err(PowError::BadHeight)
        );
        assert_eq!(
            verify_pow_header(&header, 1, &[8; 32]),
            Err(PowError::BadParent)
        );
        assert_eq!(verify_pow_header(&header, 1, &[7; 32]), Ok(()));
    }

    #[test]
    fn changing_nonce_changes_header_hash() {
        let first = easy_header();
        let mut second = first.clone();
        second.nonce = 1;
        assert_ne!(first.pow_hash(), second.pow_hash());
    }
}
