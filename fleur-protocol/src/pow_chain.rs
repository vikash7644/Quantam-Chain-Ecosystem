//! A PoW-enforced chain path, kept separate from the legacy non-PoW
//! Blockchain API until journal/RPC migration is completed.
use crate::{LedgerState, ProtocolError, SignedTransaction};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::pow::{verify_pow_header, PowError, PowHeader};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowBlock {
    pub header: PowHeader,
    pub transactions: Vec<SignedTransaction>,
}

impl PowBlock {
    /// Root commitment for the ordered, signed transaction list.
    pub fn transactions_root(&self) -> Result<[u8; 32], PowChainError> {
        let bytes = serde_json::to_vec(&self.transactions)
            .map_err(|error| PowChainError::Encoding(error.to_string()))?;
        Ok(Sha256::digest(bytes).into())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowBlockchain {
    pub ledger: LedgerState,
    pub tip_height: u64,
    pub tip_hash: [u8; 32],
}

impl PowBlockchain {
    pub fn new(genesis_state: LedgerState, genesis_hash: [u8; 32]) -> Self {
        Self {
            ledger: genesis_state,
            tip_height: 0,
            tip_hash: genesis_hash,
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
        verify_pow_header(&block.header, expected_height, &self.tip_hash)
            .map_err(PowChainError::InvalidProofOfWork)?;

        if block.header.transactions_root != block.transactions_root()? {
            return Err(PowChainError::TransactionsRootMismatch);
        }

        let mut next_ledger = self.ledger.clone();
        for transaction in &block.transactions {
            next_ledger
                .apply_signed_transfer(transaction)
                .map_err(PowChainError::InvalidTransaction)?;
        }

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
    InvalidTransaction(ProtocolError),
    Encoding(String),
}
