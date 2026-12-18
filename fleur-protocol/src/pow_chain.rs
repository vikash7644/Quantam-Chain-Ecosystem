//! A PoW-enforced chain path, kept separate from the legacy non-PoW
//! Blockchain API until journal/RPC migration is completed.
use crate::{LedgerState, ProtocolError, SignedTransaction};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::pow::{verify_pow_header, PowError, PowHeader};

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
}

impl PowBlockchain {
    pub fn new(
        genesis_state: LedgerState,
        genesis_hash: [u8; 32],
        expected_target: [u8; 32],
    ) -> Self {
        Self {
            ledger: genesis_state,
            tip_height: 0,
            tip_hash: genesis_hash,
            expected_target,
        }
    }

    /// Verify header linkage, transaction commitment and PoW before applying
    /// signed transfers. State and tip are updated only after all checks pass.
    ///
    /// This path intentionally does not yet implement difficulty retargeting,
    /// timestamp rules, device certificates, or persistent-journal replay.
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
        self.ledger = next_ledger;
        self.tip_height = expected_height;
        self.tip_hash = next_hash;
        Ok(next_hash)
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
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let mut chain = PowBlockchain::new(LedgerState::default(), genesis, [0xff; 32]);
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
        let mut chain = PowBlockchain::new(LedgerState::default(), genesis, [0; 32]);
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
        let mut chain = PowBlockchain::new(LedgerState::default(), genesis, [0x7f; 32]);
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
        let mut chain = PowBlockchain::new(LedgerState::default(), genesis, [0xff; 32]);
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
        let mut chain = PowBlockchain::new(state, genesis, [0xff; 32]);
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
        let mut chain = PowBlockchain::new(state, genesis, [0xff; 32]);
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
        let mut chain = PowBlockchain::new(LedgerState::default(), genesis, [0xff; 32]);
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
    fn pow_chain_rejects_wrong_parent_without_mutation() {
        let genesis = [3; 32];
        let mut chain = PowBlockchain::new(LedgerState::default(), genesis, [0xff; 32]);
        let block = candidate([4; 32]);
        let before = chain.clone();

        assert_eq!(
            chain.apply_block(&block),
            Err(PowChainError::InvalidProofOfWork(PowError::BadParent))
        );
        assert_eq!(chain, before);
    }
}
