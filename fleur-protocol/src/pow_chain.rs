//! A PoW-enforced chain path, kept separate from the legacy non-PoW
//! Blockchain API until journal/RPC migration is completed.
use crate::{LedgerState, ProtocolError, SignedTransaction};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::pow::{
    calculate_retarget, verify_median_time_past, verify_pow_header, PowError, PowHeader,
    DIFFICULTY_ADJUSTMENT_INTERVAL, TARGET_TIMESPAN_SECONDS,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowBlock {
    pub header: PowHeader,
    /// Address receiving the consensus block subsidy; included in the root commitment.
    pub miner: String,
    pub transactions: Vec<SignedTransaction>,
}

impl PowBlock {
    /// Root commitment for the ordered, signed transaction list.
    pub fn transactions_root(&self) -> Result<[u8; 32], PowChainError> {
        let bytes = serde_json::to_vec(&(&self.miner, &self.transactions))
            .map_err(|error| PowChainError::Encoding(error.to_string()))?;
        Ok(Sha256::digest(bytes).into())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowBlockchain {
    pub ledger: LedgerState,
    pub tip_height: u64,
    pub tip_hash: [u8; 32],
    /// Chain-configured target; block producers cannot choose an easier target.
    pub expected_target: [u8; 32],
    /// Recent accepted timestamps, including genesis, for median-time-past.
    timestamp_history: Vec<u64>,
    /// Timestamp at the previous difficulty epoch boundary (genesis at height 0).
    retarget_start_timestamp: u64,
}

impl PowBlockchain {
    pub fn new(
        genesis_state: LedgerState,
        genesis_hash: [u8; 32],
        genesis_timestamp: u64,
        expected_target: [u8; 32],
    ) -> Self {
        Self {
            ledger: genesis_state,
            tip_height: 0,
            tip_hash: genesis_hash,
            expected_target,
            timestamp_history: vec![genesis_timestamp],
            retarget_start_timestamp: genesis_timestamp,
        }
    }

    /// Verify header linkage, target, MTP, transaction commitment and PoW before
    /// applying signed transfers. At each 2,016-block boundary, calculate the
    /// next epoch's bounded target from the previous epoch's observed timespan.
    /// State, tip and next target publish only after every block check succeeds.
    /// Device certificates and future-drift policy remain unimplemented.
    pub fn apply_block(&mut self, block: &PowBlock) -> Result<[u8; 32], PowChainError> {
        let expected_height = self
            .tip_height
            .checked_add(1)
            .ok_or(PowChainError::HeightOverflow)?;
        if block.header.target != self.expected_target {
            return Err(PowChainError::UnexpectedTarget);
        }
        verify_pow_header(&block.header, expected_height, &self.tip_hash)
            .map_err(PowChainError::InvalidProofOfWork)?;

        if !self.timestamp_history.is_empty() {
            let history_start = self.timestamp_history.len().saturating_sub(11);
            verify_median_time_past(
                block.header.timestamp,
                &self.timestamp_history[history_start..],
            )
            .map_err(PowChainError::InvalidProofOfWork)?;
        }

        if block.header.transactions_root != block.transactions_root()? {
            return Err(PowChainError::TransactionsRootMismatch);
        }

        if block.miner.trim().is_empty() {
            return Err(PowChainError::InvalidMinerAddress);
        }

        let mut next_ledger = self.ledger.clone();
        for transaction in &block.transactions {
            next_ledger
                .apply_signed_transfer(transaction)
                .map_err(PowChainError::InvalidTransaction)?;
        }
        let _subsidy = next_ledger
            .issue_block_subsidy(&block.miner, expected_height)
            .map_err(PowChainError::InvalidTransaction)?;

        let next_hash = block.header.pow_hash();
        let mut next_timestamp_history = self.timestamp_history.clone();
        next_timestamp_history.push(block.header.timestamp);
        let mut next_expected_target = self.expected_target;
        let mut next_retarget_start_timestamp = self.retarget_start_timestamp;

        // The just-accepted boundary block still uses the old target. The
        // newly calculated target applies to the following block.
        if expected_height % DIFFICULTY_ADJUSTMENT_INTERVAL == 0 {
            let actual_timespan = block
                .header
                .timestamp
                .saturating_sub(self.retarget_start_timestamp);
            next_expected_target = calculate_retarget(
                self.expected_target,
                actual_timespan,
                TARGET_TIMESPAN_SECONDS,
            )
            .map_err(PowChainError::InvalidProofOfWork)?;
            next_retarget_start_timestamp = block.header.timestamp;
        }

        // Keep the latest eleven timestamps for MTP. Retarget timing is tracked
        // independently from the timestamp at the previous epoch boundary.
        let max_history = 11usize;
        if next_timestamp_history.len() > max_history {
            next_timestamp_history.remove(0);
        }

        // Publish all consensus state together only after every calculation.
        self.ledger = next_ledger;
        self.tip_height = expected_height;
        self.tip_hash = next_hash;
        self.expected_target = next_expected_target;
        self.timestamp_history = next_timestamp_history;
        self.retarget_start_timestamp = next_retarget_start_timestamp;
        Ok(next_hash)
    }
}

/// Append-only persistence for the PoW chain path. Each line stores one
/// validated PoW block; replay revalidates proof-of-work and all state changes.
pub struct PersistentPowChain {
    pub chain: PowBlockchain,
    journal_path: PathBuf,
}

impl PersistentPowChain {
    pub fn open(
        journal_path: impl AsRef<Path>,
        genesis_state: LedgerState,
        genesis_hash: [u8; 32],
        genesis_timestamp: u64,
        expected_target: [u8; 32],
    ) -> Result<Self, PowChainError> {
        const MAX_JOURNAL_BYTES: usize = 64 * 1024 * 1024;
        const MAX_JOURNAL_BLOCKS: usize = 100_000;

        let journal_path = journal_path.as_ref().to_path_buf();
        let mut chain = PowBlockchain::new(
            genesis_state,
            genesis_hash,
            genesis_timestamp,
            expected_target,
        );
        let journal = match fs::read_to_string(&journal_path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(PowChainError::Io(error.to_string())),
        };
        if journal.len() > MAX_JOURNAL_BYTES {
            return Err(PowChainError::JournalTooLarge {
                limit: MAX_JOURNAL_BYTES,
                actual: journal.len(),
            });
        }

        let mut replayed = 0usize;
        for (line_index, line) in journal.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            if replayed >= MAX_JOURNAL_BLOCKS {
                return Err(PowChainError::TooManyJournalBlocks {
                    limit: MAX_JOURNAL_BLOCKS,
                });
            }
            let block: PowBlock =
                serde_json::from_str(line).map_err(|error| PowChainError::InvalidJournal {
                    line: line_index + 1,
                    message: error.to_string(),
                })?;
            chain.apply_block(&block)?;
            replayed += 1;
        }

        Ok(Self {
            chain,
            journal_path,
        })
    }

    /// Validate on a cloned chain, append and sync the block, then publish
    /// the in-memory state. Invalid blocks are never appended.
    pub fn append_block(&mut self, block: &PowBlock) -> Result<[u8; 32], PowChainError> {
        let mut next_chain = self.chain.clone();
        let hash = next_chain.apply_block(block)?;

        if let Some(parent) = self
            .journal_path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            fs::create_dir_all(parent).map_err(|error| PowChainError::Io(error.to_string()))?;
        }
        let encoded = serde_json::to_string(block)
            .map_err(|error| PowChainError::Encoding(error.to_string()))?;
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.journal_path)
            .map_err(|error| PowChainError::Io(error.to_string()))?;
        writeln!(file, "{encoded}").map_err(|error| PowChainError::Io(error.to_string()))?;
        file.sync_all()
            .map_err(|error| PowChainError::Io(error.to_string()))?;

        self.chain = next_chain;
        Ok(hash)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PowChainError {
    HeightOverflow,
    InvalidProofOfWork(PowError),
    TransactionsRootMismatch,
    UnexpectedTarget,
    InvalidMinerAddress,
    InvalidTransaction(ProtocolError),
    Encoding(String),
    Io(String),
    InvalidJournal { line: usize, message: String },
    JournalTooLarge { limit: usize, actual: usize },
    TooManyJournalBlocks { limit: usize },
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_GENESIS_TIMESTAMP: u64 = 1_799_999_999;

    fn candidate(genesis: [u8; 32]) -> PowBlock {
        let transactions = Vec::new();
        let miner = "flr_test_miner".to_string();
        let bytes = serde_json::to_vec(&(&miner, &transactions)).unwrap();
        let root: [u8; 32] = Sha256::digest(bytes).into();
        PowBlock {
            header: PowHeader {
                height: 1,
                previous_hash: genesis,
                transactions_root: root,
                timestamp: 1_800_000_000,
                target: [0xff; 32],
                nonce: 0,
            },
            miner,
            transactions,
        }
    }

    #[test]
    fn pow_chain_accepts_valid_empty_block_and_advances_tip() {
        let genesis = [3; 32];
        let mut chain = PowBlockchain::new(
            LedgerState::default(),
            genesis,
            TEST_GENESIS_TIMESTAMP,
            [0xff; 32],
        );
        let block = candidate(genesis);
        let expected_hash = block.header.pow_hash();

        assert_eq!(chain.apply_block(&block), Ok(expected_hash));
        assert_eq!(chain.tip_height, 1);
        assert_eq!(chain.tip_hash, expected_hash);
        assert_eq!(
            chain.ledger.balance("flr_test_miner"),
            crate::economics::INITIAL_SUBSIDY_BASE_UNITS
        );
        assert_eq!(
            chain.ledger.issued_supply,
            crate::economics::INITIAL_SUBSIDY_BASE_UNITS
        );
        assert!(chain.ledger.supply_invariant_holds());
    }

    #[test]
    fn pow_chain_rejects_insufficient_work_without_advancing_tip() {
        let genesis = [3; 32];
        let mut chain = PowBlockchain::new(
            LedgerState::default(),
            genesis,
            TEST_GENESIS_TIMESTAMP,
            [0; 32],
        );
        let mut block = candidate(genesis);
        block.header.target = [0; 32];
        let before = chain.clone();

        assert_eq!(
            chain.apply_block(&block),
            Err(PowChainError::InvalidProofOfWork(
                PowError::InsufficientWork
            ))
        );
        assert_eq!(chain, before);
    }

    #[test]
    fn pow_chain_rejects_block_selected_easier_target_without_mutation() {
        let genesis = [3; 32];
        let mut chain = PowBlockchain::new(
            LedgerState::default(),
            genesis,
            TEST_GENESIS_TIMESTAMP,
            [0x7f; 32],
        );
        let block = candidate(genesis);
        let before = chain.clone();

        assert_eq!(
            chain.apply_block(&block),
            Err(PowChainError::UnexpectedTarget)
        );
        assert_eq!(chain, before);
    }

    #[test]
    fn pow_chain_rejects_wrong_transaction_root_without_mutation() {
        let genesis = [3; 32];
        let mut chain = PowBlockchain::new(
            LedgerState::default(),
            genesis,
            TEST_GENESIS_TIMESTAMP,
            [0xff; 32],
        );
        let mut block = candidate(genesis);
        block.header.transactions_root = [9; 32];
        let before = chain.clone();

        assert_eq!(
            chain.apply_block(&block),
            Err(PowChainError::TransactionsRootMismatch)
        );
        assert_eq!(chain, before);
    }

    #[test]
    fn pow_chain_caps_reward_at_remaining_supply() {
        let genesis = [3; 32];
        let remaining = 7;
        let state = LedgerState::with_genesis([(
            "genesis_holder".into(),
            crate::economics::MAX_SUPPLY_BASE_UNITS - remaining,
        )]);
        let mut chain = PowBlockchain::new(
            state,
            genesis,
            TEST_GENESIS_TIMESTAMP,
            [0xff; 32],
        );
        let block = candidate(genesis);

        chain.apply_block(&block).unwrap();

        assert_eq!(chain.ledger.balance("flr_test_miner"), remaining);
        assert_eq!(
            chain.ledger.issued_supply,
            crate::economics::MAX_SUPPLY_BASE_UNITS
        );
        assert!(chain.ledger.supply_invariant_holds());
    }

    #[test]
    fn pow_chain_stops_issuing_after_supply_cap() {
        let genesis = [3; 32];
        let state = LedgerState::with_genesis([(
            "genesis_holder".into(),
            crate::economics::MAX_SUPPLY_BASE_UNITS,
        )]);
        let mut chain = PowBlockchain::new(
            state,
            genesis,
            TEST_GENESIS_TIMESTAMP,
            [0xff; 32],
        );
        let block = candidate(genesis);

        chain.apply_block(&block).unwrap();

        assert_eq!(chain.ledger.balance("flr_test_miner"), 0);
        assert_eq!(
            chain.ledger.issued_supply,
            crate::economics::MAX_SUPPLY_BASE_UNITS
        );
        assert!(chain.ledger.supply_invariant_holds());
    }

    #[test]
    fn pow_chain_rejects_empty_miner_without_mutation() {
        let genesis = [3; 32];
        let mut chain = PowBlockchain::new(
            LedgerState::default(),
            genesis,
            TEST_GENESIS_TIMESTAMP,
            [0xff; 32],
        );
        let mut block = candidate(genesis);
        block.miner = "  ".into();
        let bytes = serde_json::to_vec(&(&block.miner, &block.transactions)).unwrap();
        block.header.transactions_root = Sha256::digest(bytes).into();
        let before = chain.clone();

        assert_eq!(
            chain.apply_block(&block),
            Err(PowChainError::InvalidMinerAddress)
        );
        assert_eq!(chain, before);
    }

    #[test]
    fn transaction_commitment_binds_miner_address() {
        let genesis = [3; 32];
        let block = candidate(genesis);
        let original_root = block.transactions_root().unwrap();
        let mut changed_miner = block;
        changed_miner.miner = "flr_other_miner".into();

        assert_ne!(changed_miner.transactions_root().unwrap(), original_root);
    }

    #[test]
    fn persistent_pow_chain_replays_mining_reward_after_restart() {
        let genesis = [8; 32];
        let path = std::env::temp_dir().join(format!(
            "fleur-pow-journal-{}-{}.jsonl",
            std::process::id(),
            genesis[0]
        ));
        let _ = std::fs::remove_file(&path);

        let block = candidate(genesis);
        let expected_hash = block.header.pow_hash();
        {
            let mut persistent =
                PersistentPowChain::open(
                    &path,
                    LedgerState::default(),
                    genesis,
                    TEST_GENESIS_TIMESTAMP,
                    [0xff; 32],
                )
                    .unwrap();
            assert_eq!(persistent.append_block(&block), Ok(expected_hash));
            assert_eq!(
                persistent.chain.ledger.balance("flr_test_miner"),
                crate::economics::INITIAL_SUBSIDY_BASE_UNITS
            );
        }

        let reopened =
            PersistentPowChain::open(
                    &path,
                    LedgerState::default(),
                    genesis,
                    TEST_GENESIS_TIMESTAMP,
                    [0xff; 32],
                ).unwrap();
        assert_eq!(reopened.chain.tip_height, 1);
        assert_eq!(reopened.chain.retarget_start_timestamp, TEST_GENESIS_TIMESTAMP);
        assert_eq!(reopened.chain.tip_hash, expected_hash);
        assert_eq!(
            reopened.chain.ledger.issued_supply,
            crate::economics::INITIAL_SUBSIDY_BASE_UNITS
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn persistent_pow_chain_does_not_append_invalid_block() {
        let genesis = [9; 32];
        let path = std::env::temp_dir().join(format!(
            "fleur-pow-invalid-journal-{}-{}.jsonl",
            std::process::id(),
            genesis[0]
        ));
        let _ = std::fs::remove_file(&path);

        let mut persistent =
            PersistentPowChain::open(
                    &path,
                    LedgerState::default(),
                    genesis,
                    TEST_GENESIS_TIMESTAMP,
                    [0xff; 32],
                ).unwrap();
        let mut invalid = candidate(genesis);
        invalid.header.transactions_root = [0x55; 32];

        assert_eq!(
            persistent.append_block(&invalid),
            Err(PowChainError::TransactionsRootMismatch)
        );
        assert_eq!(persistent.chain.tip_height, 0);
        assert!(!path.exists());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn pow_chain_retargets_after_each_2016_block_epoch() {
        let genesis = [0x42; 32];
        let start_time = 1_800_000_000u64;
        let mut chain = PowBlockchain::new(
            LedgerState::default(),
            genesis,
            start_time - 300,
            [0xff; 32],
        );

        for height in 1..=DIFFICULTY_ADJUSTMENT_INTERVAL {
            let mut block = candidate(chain.tip_hash);
            block.header.height = height;
            block.header.timestamp = start_time + (height - 1) * 300;
            block.header.target = chain.expected_target;
            block.header.nonce = 0;
            assert!(block.header.meets_target());
            chain.apply_block(&block).unwrap();
        }

        assert_eq!(chain.tip_height, DIFFICULTY_ADJUSTMENT_INTERVAL);
        let expected_target = crate::pow::calculate_retarget(
            [0xff; 32],
            DIFFICULTY_ADJUSTMENT_INTERVAL * 300,
            TARGET_TIMESPAN_SECONDS,
        )
        .unwrap();
        assert_eq!(chain.expected_target, expected_target);
        assert_eq!(chain.timestamp_history.len(), 11);
        assert_eq!(
            chain.retarget_start_timestamp,
            start_time + (DIFFICULTY_ADJUSTMENT_INTERVAL - 1) * 300
        );

        let mut stale_target_block = candidate(chain.tip_hash);
        stale_target_block.header.height = DIFFICULTY_ADJUSTMENT_INTERVAL + 1;
        stale_target_block.header.timestamp = start_time + DIFFICULTY_ADJUSTMENT_INTERVAL * 300;
        let before = chain.clone();
        assert_eq!(
            chain.apply_block(&stale_target_block),
            Err(PowChainError::UnexpectedTarget)
        );
        assert_eq!(chain, before);

        let mut next_block = candidate(chain.tip_hash);
        next_block.header.height = DIFFICULTY_ADJUSTMENT_INTERVAL + 1;
        next_block.header.timestamp = start_time + DIFFICULTY_ADJUSTMENT_INTERVAL * 300;
        next_block.header.target = chain.expected_target;
        next_block.header = crate::pow::search_nonce(next_block.header, 100)
            .expect("retargeted target should be reachable in the bounded test search");
        chain.apply_block(&next_block).unwrap();
        assert_eq!(chain.tip_height, DIFFICULTY_ADJUSTMENT_INTERVAL + 1);
    }

    #[test]
    fn pow_chain_enforces_median_time_past_after_first_block() {
        let genesis = [6; 32];
        let mut chain = PowBlockchain::new(
            LedgerState::default(),
            genesis,
            TEST_GENESIS_TIMESTAMP,
            [0xff; 32],
        );
        let first = candidate(genesis);
        chain.apply_block(&first).unwrap();

        let mut second = candidate(chain.tip_hash);
        second.header.height = 2;
        second.header.timestamp = first.header.timestamp;
        let before = chain.clone();
        assert_eq!(
            chain.apply_block(&second),
            Err(PowChainError::InvalidProofOfWork(
                PowError::InvalidTimestamp
            ))
        );
        assert_eq!(chain, before);

        second.header.timestamp = first.header.timestamp + 1;
        chain.apply_block(&second).unwrap();
        assert_eq!(chain.tip_height, 2);
        assert_eq!(chain.timestamp_history.len(), 3);
    }

    #[test]
    fn pow_chain_rejects_wrong_parent_without_mutation() {
        let genesis = [3; 32];
        let mut chain = PowBlockchain::new(
            LedgerState::default(),
            genesis,
            TEST_GENESIS_TIMESTAMP,
            [0xff; 32],
        );
        let block = candidate([4; 32]);
        let before = chain.clone();

        assert_eq!(
            chain.apply_block(&block),
            Err(PowChainError::InvalidProofOfWork(PowError::BadParent))
        );
        assert_eq!(chain, before);
    }
}
