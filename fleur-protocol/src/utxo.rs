//! Experimental Bitcoin-style UTXO state transition module.
//!
//! This module is deliberately separate from the account-balance ledger and
//! is not yet wired into canonical block validation or mining rewards.
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// Defensive limits for the experimental transaction format.
pub const MAX_UTXO_INPUTS: usize = 1_024;
pub const MAX_UTXO_OUTPUTS: usize = 1_024;
pub const MAX_UTXO_TRANSACTION_BYTES: usize = 256_000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct OutPoint {
    pub transaction_id: [u8; 32],
    pub output_index: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TxInput {
    pub previous_output: OutPoint,
    /// Hex-encoded Ed25519 public key controlling the referenced output.
    pub public_key: String,
    /// Hex-encoded Ed25519 signature over the transaction's unsigned payload.
    pub signature: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TxOutput {
    pub value: u128,
    /// Hex-encoded Ed25519 public key that may spend this output.
    pub owner: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct UtxoTransaction {
    pub inputs: Vec<TxInput>,
    pub outputs: Vec<TxOutput>,
    pub fee: u128,
}

#[derive(Serialize)]
struct UnsignedInput<'a> {
    previous_output: &'a OutPoint,
    public_key: &'a str,
}

impl UtxoTransaction {
    fn validate_limits(&self) -> Result<(), UtxoError> {
        if self.inputs.len() > MAX_UTXO_INPUTS {
            return Err(UtxoError::TooManyInputs);
        }
        if self.outputs.len() > MAX_UTXO_OUTPUTS {
            return Err(UtxoError::TooManyOutputs);
        }
        // Bound attacker-controlled hex strings before allocating the JSON
        // serialization used for the aggregate transaction-size check.
        for input in &self.inputs {
            if input.public_key.len() != 64 {
                return Err(UtxoError::InvalidPublicKey);
            }
            // Empty signatures are permitted only while constructing the
            // unsigned signing payload; verification rejects them later.
            if !input.signature.is_empty() && input.signature.len() != 128 {
                return Err(UtxoError::InvalidSignature);
            }
        }
        for output in &self.outputs {
            if output.owner.len() != 64 {
                return Err(UtxoError::InvalidPublicKey);
            }
        }
        let encoded = serde_json::to_vec(self).map_err(|_| UtxoError::Encoding)?;
        if encoded.len() > MAX_UTXO_TRANSACTION_BYTES {
            return Err(UtxoError::TransactionTooLarge);
        }
        Ok(())
    }

    /// Canonical signing payload excludes signatures to avoid circular signing.
    pub fn signing_bytes(&self) -> Result<Vec<u8>, UtxoError> {
        self.validate_limits()?;
        let inputs: Vec<_> = self
            .inputs
            .iter()
            .map(|input| UnsignedInput {
                previous_output: &input.previous_output,
                public_key: &input.public_key,
            })
            .collect();
        serde_json::to_vec(&(inputs, &self.outputs, self.fee)).map_err(|_| UtxoError::Encoding)
    }

    /// Transaction ID commits to the complete signed transaction.
    pub fn transaction_id(&self) -> Result<[u8; 32], UtxoError> {
        self.validate_limits()?;
        let bytes = serde_json::to_vec(self).map_err(|_| UtxoError::Encoding)?;
        Ok(Sha256::digest(bytes).into())
    }

    pub fn sign_all_inputs(&mut self, keys: &[SigningKey]) -> Result<(), UtxoError> {
        self.validate_limits()?;
        if keys.len() != self.inputs.len() {
            return Err(UtxoError::InputKeyCountMismatch);
        }
        for (input, key) in self.inputs.iter().zip(keys) {
            let public_key = hex_encode(&key.verifying_key().to_bytes());
            if input.public_key != public_key {
                return Err(UtxoError::SignerDoesNotControlInput);
            }
        }
        for input in &mut self.inputs {
            input.signature.clear();
        }
        let payload = self.signing_bytes()?;
        for (input, key) in self.inputs.iter_mut().zip(keys) {
            input.signature = hex_encode(&key.sign(&payload).to_bytes());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UtxoSet {
    outputs: BTreeMap<OutPoint, TxOutput>,
}

impl UtxoSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Construct an initial UTXO snapshot. Live consensus must call this only
    /// while validating genesis; later issuance needs a dedicated coinbase path.
    pub fn from_genesis(
        outputs: impl IntoIterator<Item = (OutPoint, TxOutput)>,
    ) -> Result<Self, UtxoError> {
        let mut set = Self::new();
        for (outpoint, output) in outputs {
            set.insert_genesis_output(outpoint, output)?;
        }
        Ok(set)
    }

    fn insert_genesis_output(
        &mut self,
        outpoint: OutPoint,
        output: TxOutput,
    ) -> Result<(), UtxoError> {
        validate_output(&output)?;
        if self.outputs.contains_key(&outpoint) {
            return Err(UtxoError::OutputAlreadyExists);
        }
        self.outputs.insert(outpoint, output);
        Ok(())
    }

    pub fn get(&self, outpoint: &OutPoint) -> Option<&TxOutput> {
        self.outputs.get(outpoint)
    }

    pub fn len(&self) -> usize {
        self.outputs.len()
    }
    pub fn is_empty(&self) -> bool {
        self.outputs.is_empty()
    }

    /// Verify signatures, reject duplicate/spent inputs, enforce exact value
    /// conservation (outputs + fee = inputs), then commit atomically.
    pub fn apply_transaction(&mut self, tx: &UtxoTransaction) -> Result<[u8; 32], UtxoError> {
        tx.validate_limits()?;
        if tx.inputs.is_empty() {
            return Err(UtxoError::NoInputs);
        }
        if tx.outputs.is_empty() {
            return Err(UtxoError::NoOutputs);
        }
        let mut seen = BTreeSet::new();
        let mut input_total = 0u128;
        let payload = tx.signing_bytes()?;

        for input in &tx.inputs {
            if !seen.insert(input.previous_output.clone()) {
                return Err(UtxoError::DuplicateInput);
            }
            let previous = self
                .outputs
                .get(&input.previous_output)
                .ok_or(UtxoError::MissingOrSpentOutput)?;
            if previous.owner != input.public_key {
                return Err(UtxoError::SignerDoesNotControlInput);
            }
            verify_input_signature(input, &payload)?;
            input_total = input_total
                .checked_add(previous.value)
                .ok_or(UtxoError::ValueOverflow)?;
        }

        let mut output_total = 0u128;
        for output in &tx.outputs {
            validate_output(output)?;
            output_total = output_total
                .checked_add(output.value)
                .ok_or(UtxoError::ValueOverflow)?;
        }
        let required = output_total
            .checked_add(tx.fee)
            .ok_or(UtxoError::ValueOverflow)?;
        if required > input_total {
            return Err(UtxoError::InsufficientInputValue);
        }
        if required < input_total {
            return Err(UtxoError::UnaccountedInputValue);
        }

        let txid = tx.transaction_id()?;
        let mut next = self.clone();
        for input in &tx.inputs {
            next.outputs.remove(&input.previous_output);
        }
        for (index, output) in tx.outputs.iter().enumerate() {
            let output_index = u32::try_from(index).map_err(|_| UtxoError::TooManyOutputs)?;
            let outpoint = OutPoint {
                transaction_id: txid,
                output_index,
            };
            if next.outputs.insert(outpoint, output.clone()).is_some() {
                return Err(UtxoError::OutputAlreadyExists);
            }
        }
        *self = next;
        Ok(txid)
    }
}

fn verify_input_signature(input: &TxInput, payload: &[u8]) -> Result<(), UtxoError> {
    let public_bytes = hex_decode(&input.public_key)?;
    let public_array: [u8; 32] = public_bytes
        .try_into()
        .map_err(|_| UtxoError::InvalidPublicKey)?;
    let key = VerifyingKey::from_bytes(&public_array).map_err(|_| UtxoError::InvalidPublicKey)?;
    let signature_bytes = hex_decode(&input.signature)?;
    let signature =
        Signature::from_slice(&signature_bytes).map_err(|_| UtxoError::InvalidSignature)?;
    key.verify(payload, &signature)
        .map_err(|_| UtxoError::InvalidSignature)
}

fn validate_output(output: &TxOutput) -> Result<(), UtxoError> {
    if output.value == 0 {
        return Err(UtxoError::ZeroValueOutput);
    }
    let bytes = hex_decode(&output.owner)?;
    let public_array: [u8; 32] = bytes.try_into().map_err(|_| UtxoError::InvalidPublicKey)?;
    VerifyingKey::from_bytes(&public_array).map_err(|_| UtxoError::InvalidPublicKey)?;
    Ok(())
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 15) as usize] as char);
    }
    out
}

fn hex_decode(value: &str) -> Result<Vec<u8>, UtxoError> {
    if !value.len().is_multiple_of(2) {
        return Err(UtxoError::InvalidHex);
    }
    value
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            let digit = |b: u8| match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                b'A'..=b'F' => Some(b - b'A' + 10),
                _ => None,
            };
            let high = digit(pair[0]).ok_or(UtxoError::InvalidHex)?;
            let low = digit(pair[1]).ok_or(UtxoError::InvalidHex)?;
            Ok((high << 4) | low)
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UtxoError {
    Encoding,
    InvalidHex,
    InvalidPublicKey,
    InvalidSignature,
    InputKeyCountMismatch,
    SignerDoesNotControlInput,
    NoInputs,
    NoOutputs,
    DuplicateInput,
    MissingOrSpentOutput,
    ZeroValueOutput,
    ValueOverflow,
    InsufficientInputValue,
    UnaccountedInputValue,
    TooManyInputs,
    TooManyOutputs,
    TransactionTooLarge,
    OutputAlreadyExists,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (SigningKey, OutPoint, UtxoSet) {
        let key = SigningKey::from_bytes(&[7; 32]);
        let owner = hex_encode(&key.verifying_key().to_bytes());
        let outpoint = OutPoint {
            transaction_id: [1; 32],
            output_index: 0,
        };
        let set =
            UtxoSet::from_genesis([(outpoint.clone(), TxOutput { value: 100, owner })]).unwrap();
        (key, outpoint, set)
    }

    fn spend(key: &SigningKey, outpoint: OutPoint, value: u128, fee: u128) -> UtxoTransaction {
        let owner = hex_encode(&key.verifying_key().to_bytes());
        let mut tx = UtxoTransaction {
            inputs: vec![TxInput {
                previous_output: outpoint,
                public_key: owner.clone(),
                signature: String::new(),
            }],
            outputs: vec![TxOutput { value, owner }],
            fee,
        };
        tx.sign_all_inputs(std::slice::from_ref(key)).unwrap();
        tx
    }

    #[test]
    fn rejects_wrong_length_public_key_and_signature_before_serialization() {
        let (key, previous, mut set) = fixture();
        let mut bad_key = spend(&key, previous.clone(), 90, 10);
        bad_key.inputs[0].public_key = "ab".to_string();
        assert_eq!(
            set.apply_transaction(&bad_key),
            Err(UtxoError::InvalidPublicKey)
        );

        let mut bad_signature = spend(&key, previous, 90, 10);
        bad_signature.inputs[0].signature = "ab".to_string();
        assert_eq!(
            set.apply_transaction(&bad_signature),
            Err(UtxoError::InvalidSignature)
        );
        assert_eq!(set.len(), 1);
    }

    #[test]
    fn rejects_malformed_signature_hex_without_mutating_state() {
        let (key, previous, mut set) = fixture();
        let mut tx = spend(&key, previous, 90, 10);
        tx.inputs[0].signature = "z".repeat(128);
        let before = set.clone();
        assert_eq!(set.apply_transaction(&tx), Err(UtxoError::InvalidHex));
        assert_eq!(set, before);
    }

    #[test]
    fn rejects_invalid_genesis_owner_and_zero_value() {
        let outpoint = OutPoint {
            transaction_id: [2; 32],
            output_index: 0,
        };
        assert_eq!(
            UtxoSet::from_genesis([(
                outpoint.clone(),
                TxOutput {
                    value: 10,
                    owner: "zz".to_string(),
                },
            )]),
            Err(UtxoError::InvalidHex)
        );
        assert_eq!(
            UtxoSet::from_genesis([(
                outpoint,
                TxOutput {
                    value: 0,
                    owner: hex_encode(&SigningKey::from_bytes(&[3; 32]).verifying_key().to_bytes()),
                },
            )]),
            Err(UtxoError::ZeroValueOutput)
        );
    }

    #[test]
    fn rejects_duplicate_genesis_outpoints() {
        let key = SigningKey::from_bytes(&[4; 32]);
        let output = TxOutput {
            value: 10,
            owner: hex_encode(&key.verifying_key().to_bytes()),
        };
        let outpoint = OutPoint {
            transaction_id: [5; 32],
            output_index: 1,
        };
        assert_eq!(
            UtxoSet::from_genesis([(outpoint.clone(), output.clone()), (outpoint, output),]),
            Err(UtxoError::OutputAlreadyExists)
        );
    }

    #[test]
    fn signed_spend_conserves_value_and_creates_new_output() {
        let (key, previous, mut set) = fixture();
        let tx = spend(&key, previous, 90, 10);
        let txid = set.apply_transaction(&tx).unwrap();
        assert_eq!(set.len(), 1);
        assert!(set
            .get(&OutPoint {
                transaction_id: [1; 32],
                output_index: 0
            })
            .is_none());
        assert_eq!(
            set.get(&OutPoint {
                transaction_id: txid,
                output_index: 0
            })
            .unwrap()
            .value,
            90
        );
    }

    #[test]
    fn rejects_transactions_with_too_many_inputs_or_outputs() {
        let (key, previous, mut set) = fixture();
        let mut too_many_inputs = spend(&key, previous.clone(), 90, 10);
        too_many_inputs
            .inputs
            .resize(MAX_UTXO_INPUTS + 1, too_many_inputs.inputs[0].clone());
        assert_eq!(
            set.apply_transaction(&too_many_inputs),
            Err(UtxoError::TooManyInputs)
        );

        let mut too_many_outputs = spend(&key, previous, 90, 10);
        too_many_outputs
            .outputs
            .resize(MAX_UTXO_OUTPUTS + 1, too_many_outputs.outputs[0].clone());
        assert_eq!(
            set.apply_transaction(&too_many_outputs),
            Err(UtxoError::TooManyOutputs)
        );
        assert_eq!(set.len(), 1);
    }

    #[test]
    fn rejects_oversized_serialized_transaction() {
        let (key, previous, mut set) = fixture();
        let mut tx = spend(&key, previous, 90, 10);
        tx.inputs.resize(MAX_UTXO_INPUTS, tx.inputs[0].clone());
        tx.outputs.resize(MAX_UTXO_OUTPUTS, tx.outputs[0].clone());
        assert_eq!(
            tx.validate_limits(),
            Err(UtxoError::TransactionTooLarge)
        );
        assert_eq!(set.len(), 1);
    }

    #[test]
    fn rejects_double_spend_without_mutating_state() {
        let (key, previous, mut set) = fixture();
        let tx = spend(&key, previous, 90, 10);
        set.apply_transaction(&tx).unwrap();
        let before = set.clone();
        assert_eq!(
            set.apply_transaction(&tx),
            Err(UtxoError::MissingOrSpentOutput)
        );
        assert_eq!(set, before);
    }

    #[test]
    fn rejects_duplicate_input_without_mutating_state() {
        let (key, previous, mut set) = fixture();
        let mut tx = spend(&key, previous, 90, 10);
        tx.inputs.push(tx.inputs[0].clone());
        tx.sign_all_inputs(&[key.clone(), key]).unwrap();
        let before = set.clone();
        assert_eq!(set.apply_transaction(&tx), Err(UtxoError::DuplicateInput));
        assert_eq!(set, before);
    }

    #[test]
    fn rejects_unaccounted_input_value_instead_of_silently_burning_it() {
        let (key, previous, mut set) = fixture();
        let tx = spend(&key, previous, 90, 5);
        let before = set.clone();
        assert_eq!(
            set.apply_transaction(&tx),
            Err(UtxoError::UnaccountedInputValue)
        );
        assert_eq!(set, before);
    }

    #[test]
    fn rejects_value_creation_and_bad_signatures() {
        let (key, previous, mut set) = fixture();
        let mut inflation = spend(&key, previous.clone(), 101, 0);
        let before = set.clone();
        assert_eq!(
            set.apply_transaction(&inflation),
            Err(UtxoError::InsufficientInputValue)
        );
        assert_eq!(set, before);
        inflation = spend(&key, previous, 90, 10);
        inflation.inputs[0].signature = hex_encode(&[0; 64]);
        assert_eq!(
            set.apply_transaction(&inflation),
            Err(UtxoError::InvalidSignature)
        );
        assert_eq!(set, before);
    }

    #[test]
    fn failed_signing_with_wrong_key_preserves_existing_signatures() {
        let (key, previous, _set) = fixture();
        let mut tx = spend(&key, previous, 90, 10);
        let original_signatures: Vec<_> = tx
            .inputs
            .iter()
            .map(|input| input.signature.clone())
            .collect();
        let wrong_key = SigningKey::from_bytes(&[9; 32]);

        assert_eq!(
            tx.sign_all_inputs(std::slice::from_ref(&wrong_key)),
            Err(UtxoError::SignerDoesNotControlInput)
        );
        assert_eq!(
            tx.inputs
                .iter()
                .map(|input| input.signature.clone())
                .collect::<Vec<_>>(),
            original_signatures
        );
    }

    #[test]
    fn rejects_spending_with_a_different_key() {
        let (key, previous, mut set) = fixture();
        let other = SigningKey::from_bytes(&[8; 32]);
        let mut tx = spend(&other, previous, 90, 10);
        // Signatures are valid for the wrong key, but it does not own the UTXO.
        tx.sign_all_inputs(std::slice::from_ref(&other)).unwrap();
        assert_eq!(
            set.apply_transaction(&tx),
            Err(UtxoError::SignerDoesNotControlInput)
        );
        assert_eq!(set.len(), 1);
        let _ = key;
    }
}
