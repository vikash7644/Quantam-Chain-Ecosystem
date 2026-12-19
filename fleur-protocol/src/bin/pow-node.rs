//! Separate local PoW node/miner entry point.
//!
//! This binary operates PersistentPowChain. It is not a peer-to-peer daemon
//! and deliberately exposes no remote mining or block-submission endpoint.
use fleur_protocol::{
    economics::MAX_SUPPLY_BASE_UNITS,
    pow::{search_nonce, PowHeader},
    pow_chain::{PersistentPowChain, PowBlock},
    LedgerState,
};
use std::{
    env,
    error::Error,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

fn parse_hex_32(name: &str) -> Result<[u8; 32], Box<dyn Error>> {
    let value = env::var(name)?;
    if value.len() != 64 {
        return Err(format!("{name} must contain exactly 64 hexadecimal characters").into());
    }
    let mut bytes = [0u8; 32];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16)?;
    }
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn required(name: &str) -> Result<String, Box<dyn Error>> {
    let value = env::var(name)?;
    if value.trim().is_empty() {
        return Err(format!("{name} cannot be empty").into());
    }
    Ok(value)
}

fn open_chain() -> Result<PersistentPowChain, Box<dyn Error>> {
    let genesis_hash = parse_hex_32("FLEUR_POW_GENESIS_HASH")?;
    let initial_target = parse_hex_32("FLEUR_POW_INITIAL_TARGET")?;
    let genesis_timestamp = env::var("FLEUR_POW_GENESIS_TIMESTAMP")?.parse::<u64>()?;
    let journal = env::var_os("FLEUR_POW_JOURNAL")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("./data/fleur-pow-chain.jsonl"));
    let chain = PersistentPowChain::open(
        journal,
        LedgerState::default(),
        genesis_hash,
        genesis_timestamp,
        initial_target,
    )
    .map_err(|error| format!("{error:?}"))?;
    Ok(chain)
}

fn mine_one_block(chain: &mut PersistentPowChain) -> Result<(), Box<dyn Error>> {
    let miner = required("FLEUR_MINER_ADDRESS")?;
    let attempts = env::var("FLEUR_POW_MAX_ATTEMPTS")
        .unwrap_or_else(|_| "1000000".to_string())
        .parse::<u64>()?;
    if attempts == 0 {
        return Err("FLEUR_POW_MAX_ATTEMPTS must be greater than zero".into());
    }
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let transactions = Vec::new();
    let height = chain
        .chain
        .tip_height
        .checked_add(1)
        .ok_or("block height overflow")?;
    let header = PowHeader {
        height,
        previous_hash: chain.chain.tip_hash,
        transactions_root: [0; 32],
        timestamp,
        target: chain.chain.expected_target,
        nonce: 0,
    };
    let mut block = PowBlock {
        header,
        miner,
        transactions,
    };
    // Commit the miner and ordered transactions before searching for a nonce.
    // Changing the root after mining would invalidate the proof-of-work hash.
    block.header.transactions_root = block
        .transactions_root()
        .map_err(|error| format!("{error:?}"))?;
    let Some(header) = search_nonce(block.header, attempts) else {
        return Err(format!("no valid nonce found within {attempts} attempts").into());
    };
    block.header = header;
    let hash = chain
        .append_block(&block)
        .map_err(|error| format!("{error:?}"))?;
    println!("Mined and persisted PoW block");
    println!("height: {}", chain.chain.tip_height);
    println!("hash: {}", hex(&hash));
    println!("nonce: {}", block.header.nonce);
    println!(
        "miner balance (base units): {}",
        chain.chain.ledger.balance(&block.miner)
    );
    println!(
        "issued supply (base units): {}",
        chain.chain.ledger.issued_supply
    );
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let command = env::args().nth(1).unwrap_or_else(|| "status".to_string());
    if command == "--help" || command == "-h" || command == "help" {
        println!("FLEUR experimental local PoW node");
        println!("usage: fleur-pow-node [status|mine]");
        println!("commands:");
        println!("  status  replay the local PoW journal and show chain status");
        println!("  mine    mine one empty-transaction block and persist it");
        println!("configuration:");
        println!("  FLEUR_POW_GENESIS_HASH       64-character hex genesis hash");
        println!("  FLEUR_POW_INITIAL_TARGET     64-character hex initial target");
        println!("  FLEUR_POW_GENESIS_TIMESTAMP  fixed Unix timestamp in seconds");
        println!(
            "  FLEUR_POW_JOURNAL            journal path (default ./data/fleur-pow-chain.jsonl)"
        );
        println!("  FLEUR_MINER_ADDRESS          required for mine");
        println!("  FLEUR_POW_MAX_ATTEMPTS       bounded nonce attempts (default 1000000)");
        println!("This is a local single-process harness, not a network daemon.");
        return Ok(());
    }
    if command != "status" && command != "mine" {
        return Err("usage: fleur-pow-node [status|mine|--help]".into());
    }
    let mut chain = open_chain()?;
    match command.as_str() {
        "status" => {
            println!("FLEUR experimental PoW chain (single process; no peer network)");
            println!("height: {}", chain.chain.tip_height);
            println!("tip: {}", hex(&chain.chain.tip_hash));
            println!("next target: {}", hex(&chain.chain.expected_target));
            println!(
                "issued supply (base units): {}",
                chain.chain.ledger.issued_supply
            );
            println!("maximum supply (base units): {MAX_SUPPLY_BASE_UNITS}");
            println!(
                "supply invariant: {}",
                chain.chain.ledger.supply_invariant_holds()
            );
        }
        "mine" => mine_one_block(&mut chain)?,
        _ => unreachable!("command was validated before opening the chain"),
    }
    Ok(())
}
