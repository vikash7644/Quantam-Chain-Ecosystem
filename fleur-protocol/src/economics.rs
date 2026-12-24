//! Provisional Fleur proof-of-work issuance schedule.
//!
//! Consensus constants are intentionally isolated here. This module computes
//! the scheduled and supply-capped subsidy. The experimental `PowBlockchain`
//! applies that subsidy during block validation; the legacy `Blockchain` path
//! does not. Authorized-miner certificates are not implemented.

/// Smallest unit: one FLEUR = 100,000,000 base units.
pub const UNITS_PER_FLEUR: u128 = 100_000_000;
/// Consensus maximum: 50,000,000 FLEUR.
pub const MAX_SUPPLY_BASE_UNITS: u128 = 5_000_000_000_000_000;
/// Provisional target: one block every 10 minutes, 365 days per protocol year.
pub const TARGET_BLOCK_SECONDS: u64 = 600;
pub const SECONDS_PER_PROTOCOL_YEAR: u64 = 365 * 24 * 60 * 60;
/// Two protocol years at the target block interval.
pub const HALVING_INTERVAL_BLOCKS: u64 = (2 * SECONDS_PER_PROTOCOL_YEAR) / TARGET_BLOCK_SECONDS;
/// Provisional initial subsidy: 237.82300000 FLEUR per block.
pub const INITIAL_SUBSIDY_BASE_UNITS: u128 = 23_782_300_000;

/// Return the scheduled subsidy for a one-based block height, before applying
/// the remaining-supply cap. Height zero is the configured genesis block.
pub fn scheduled_subsidy(height: u64) -> u128 {
    if height == 0 {
        return 0;
    }
    let era = (height - 1) / HALVING_INTERVAL_BLOCKS;
    if era >= u128::BITS as u64 {
        return 0;
    }
    INITIAL_SUBSIDY_BASE_UNITS >> era
}

/// Return the maximum subsidy that can be issued at this height without
/// exceeding the hard supply cap. The caller must supply the already-issued
/// amount from validated canonical chain state.
pub fn capped_subsidy(height: u64, already_issued: u128) -> u128 {
    if already_issued >= MAX_SUPPLY_BASE_UNITS {
        return 0;
    }
    scheduled_subsidy(height).min(MAX_SUPPLY_BASE_UNITS - already_issued)
}

/// Sum the scheduled subsidies through an inclusive block height. This is a
/// schedule calculation, not a substitute for reading canonical chain state.
pub fn scheduled_issuance_through(height: u64) -> u128 {
    if height == 0 {
        return 0;
    }
    let mut remaining_blocks = height as u128;
    let mut reward = INITIAL_SUBSIDY_BASE_UNITS;
    let mut total = 0u128;
    while remaining_blocks > 0 && reward > 0 {
        let blocks_in_era = remaining_blocks.min(HALVING_INTERVAL_BLOCKS as u128);
        total = total.saturating_add(reward.saturating_mul(blocks_in_era));
        remaining_blocks -= blocks_in_era;
        reward /= 2;
    }
    total.min(MAX_SUPPLY_BASE_UNITS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subsidy_halves_after_each_two_protocol_years() {
        assert_eq!(HALVING_INTERVAL_BLOCKS, 105_120);
        assert_eq!(scheduled_subsidy(0), 0);
        assert_eq!(scheduled_subsidy(1), INITIAL_SUBSIDY_BASE_UNITS);
        assert_eq!(scheduled_subsidy(105_120), INITIAL_SUBSIDY_BASE_UNITS);
        assert_eq!(scheduled_subsidy(105_121), INITIAL_SUBSIDY_BASE_UNITS / 2);
        assert_eq!(scheduled_subsidy(210_240), INITIAL_SUBSIDY_BASE_UNITS / 2);
        assert_eq!(scheduled_subsidy(210_241), INITIAL_SUBSIDY_BASE_UNITS / 4);
    }

    #[test]
    fn scheduled_issuance_never_exceeds_fifty_million_fleur() {
        let terminal_height = HALVING_INTERVAL_BLOCKS.saturating_mul(40);
        let issued = scheduled_issuance_through(terminal_height);
        assert!(issued <= MAX_SUPPLY_BASE_UNITS);
        assert_eq!(issued, 4_999_990_750_633_440);
        assert_eq!(scheduled_subsidy(terminal_height + 1), 0);
    }

    #[test]
    fn capped_subsidy_respects_remaining_supply() {
        assert_eq!(capped_subsidy(1, MAX_SUPPLY_BASE_UNITS), 0);
        assert_eq!(capped_subsidy(1, MAX_SUPPLY_BASE_UNITS - 7), 7);
        assert_eq!(capped_subsidy(1, 0), INITIAL_SUBSIDY_BASE_UNITS);
    }
}
