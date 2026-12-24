//! Minimal deterministic proof-of-work primitives for Fleur block headers.
//!
//! Deterministic PoW primitives used by the experimental persistent PoW chain.
//! The legacy Blockchain API remains separate until full network migration.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const HEADER_DOMAIN: &[u8] = b"FLEUR_POW_HEADER_V1";
/// Retarget every 2,016 blocks (nominally fourteen days at ten minutes/block).
pub const DIFFICULTY_ADJUSTMENT_INTERVAL: u64 = 2_016;
pub const TARGET_TIMESPAN_SECONDS: u64 = DIFFICULTY_ADJUSTMENT_INTERVAL * 600;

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

/// Search a bounded nonce range for a header that meets its committed target.
///
/// This is a simple reference miner for tests and small demonstrations, not
/// optimized production mining software. Returns `None` if the range is
/// exhausted or the nonce would overflow.
pub fn search_nonce(mut header: PowHeader, max_attempts: u64) -> Option<PowHeader> {
    for attempt in 0..max_attempts {
        if header.meets_target() {
            return Some(header);
        }
        if attempt + 1 < max_attempts {
            header.nonce = header.nonce.checked_add(1)?;
        }
    }
    None
}

/// Verify that a candidate header is linked to the expected chain tip and
/// satisfies its committed PoW target. This helper checks header linkage and
/// work only; `PowBlockchain` separately enforces its configured target,
/// difficulty transitions, and timestamp-history rules.
pub fn verify_pow_header(
    header: &PowHeader,
    expected_height: u64,
    expected_previous_hash: &[u8; 32],
) -> Result<(), PowError> {
    if header.height == 0 || header.height != expected_height {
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

/// Calculate a Bitcoin-style bounded target retarget using unsigned 256-bit
/// big-endian targets. Actual timespan is clamped to [¼, 4×] the target window.
pub fn calculate_retarget(
    previous_target: [u8; 32],
    actual_timespan: u64,
    target_timespan: u64,
) -> Result<[u8; 32], PowError> {
    if target_timespan == 0 {
        return Err(PowError::InvalidRetargetTimespan);
    }
    let minimum = (target_timespan / 4).max(1);
    let maximum = target_timespan.saturating_mul(4);
    let bounded = actual_timespan.clamp(minimum, maximum);

    let mut product = [0u8; 40];
    let mut carry = 0u128;
    for index in (0..32).rev() {
        let value = u128::from(previous_target[index]) * u128::from(bounded) + carry;
        product[index + 8] = value as u8;
        carry = value >> 8;
    }
    for index in (0..8).rev() {
        product[index] = carry as u8;
        carry >>= 8;
    }
    debug_assert_eq!(carry, 0);

    let mut quotient = [0u8; 40];
    let mut remainder = 0u128;
    for index in 0..40 {
        let value = remainder * 256 + u128::from(product[index]);
        quotient[index] = (value / u128::from(target_timespan)) as u8;
        remainder = value % u128::from(target_timespan);
    }
    if quotient[..8].iter().any(|byte| *byte != 0) {
        return Ok([0xff; 32]);
    }
    let mut result = [0u8; 32];
    result.copy_from_slice(&quotient[8..]);
    Ok(result)
}

/// Enforce median-time-past (MTP): a candidate timestamp must be strictly
/// greater than the median timestamp of its preceding blocks. The caller
/// supplies up to the protocol's configured history window in chain order.
/// This helper is deterministic; wall-clock/future-drift checks belong in
/// peer policy and must not make historical block replay depend on local time.
pub fn verify_median_time_past(
    candidate_timestamp: u64,
    previous_timestamps: &[u64],
) -> Result<(), PowError> {
    if previous_timestamps.is_empty() {
        return Err(PowError::MissingTimestampHistory);
    }
    let mut ordered = previous_timestamps.to_vec();
    ordered.sort_unstable();
    let median = ordered[ordered.len() / 2];
    if candidate_timestamp <= median {
        return Err(PowError::InvalidTimestamp);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowError {
    BadHeight,
    BadParent,
    InsufficientWork,
    MissingTimestampHistory,
    InvalidTimestamp,
    InvalidRetargetTimespan,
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

    /// Keep this Rust verifier contract aligned with the executable
    /// QORVYNT policy cases in qorvynt/pow_validation.qv. QORVYNT currently
    /// checks fixture-sized integers; Rust remains authoritative for the
    /// real 256-bit double-SHA-256 proof.
    #[test]
    fn rust_pow_verifier_matches_qorvynt_header_policy_contract() {
        let valid = easy_header();
        assert_eq!(verify_pow_header(&valid, 1, &[7; 32]), Ok(()));

        let mut insufficient_work = valid.clone();
        insufficient_work.target = [0; 32];
        assert_eq!(
            verify_pow_header(&insufficient_work, 1, &[7; 32]),
            Err(PowError::InsufficientWork)
        );

        assert_eq!(
            verify_pow_header(&valid, 2, &[7; 32]),
            Err(PowError::BadHeight)
        );
        assert_eq!(
            verify_pow_header(&valid, 1, &[8; 32]),
            Err(PowError::BadParent)
        );

        // Invalid header fields must never be accepted as valid policy input.
        let mut zero_height = valid.clone();
        zero_height.height = 0;
        assert_eq!(
            verify_pow_header(&zero_height, 0, &[7; 32]),
            Err(PowError::BadHeight)
        );
    }

    #[test]
    fn bounded_nonce_search_finds_a_solution_for_easy_target() {
        let mut header = easy_header();
        header.target = [0xff; 32];
        header.nonce = 42;
        let mined = search_nonce(header, 1).expect("maximum target is immediately valid");
        assert_eq!(mined.nonce, 42);
        assert!(mined.meets_target());
    }

    #[test]
    fn bounded_nonce_search_returns_none_when_range_has_no_solution() {
        let mut header = easy_header();
        header.target = [0; 32];
        assert_eq!(search_nonce(header, 8), None);
    }

    #[test]
    fn bounded_nonce_search_stops_before_nonce_overflow() {
        let mut header = easy_header();
        header.target = [0; 32];
        header.nonce = u64::MAX;
        assert_eq!(search_nonce(header, 2), None);
    }

    #[test]
    fn retarget_scales_target_and_clamps_timespan() {
        let target = [0x10; 32];
        let faster = calculate_retarget(target, 300, 600).unwrap();
        let slower = calculate_retarget(target, 1200, 600).unwrap();
        assert_eq!(faster, [0x08; 32]);
        assert_eq!(slower, [0x20; 32]);
        assert_eq!(calculate_retarget(target, 6000, 600).unwrap(), [0x40; 32]);
        assert_eq!(calculate_retarget(target, 1, 600).unwrap(), [0x04; 32]);
    }

    #[test]
    fn retarget_rejects_zero_window_and_saturates_overflow() {
        assert_eq!(
            calculate_retarget([0x01; 32], 100, 0),
            Err(PowError::InvalidRetargetTimespan)
        );
        assert_eq!(calculate_retarget([0xff; 32], 2400, 600), Ok([0xff; 32]));
    }

    #[test]
    fn median_time_past_requires_timestamp_strictly_after_median() {
        assert_eq!(verify_median_time_past(101, &[90, 100, 80, 99, 95]), Ok(()));
        assert_eq!(
            verify_median_time_past(95, &[90, 100, 80, 99, 95]),
            Err(PowError::InvalidTimestamp)
        );
        assert_eq!(verify_median_time_past(99, &[90, 100, 80, 99, 95]), Ok(()));
    }

    #[test]
    fn median_time_past_is_order_independent_and_requires_history() {
        assert_eq!(
            verify_median_time_past(11, &[9, 1, 7, 3, 5]),
            verify_median_time_past(11, &[5, 3, 1, 9, 7])
        );
        assert_eq!(
            verify_median_time_past(11, &[]),
            Err(PowError::MissingTimestampHistory)
        );
    }

    #[test]
    fn changing_nonce_changes_header_hash() {
        let first = easy_header();
        let mut second = first.clone();
        second.nonce = 1;
        assert_ne!(first.pow_hash(), second.pow_hash());
    }
}
