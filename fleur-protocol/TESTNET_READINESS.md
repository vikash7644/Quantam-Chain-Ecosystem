# Fleur Network Testnet Readiness Gates

This checklist is intentionally conservative. A passing unit-test suite is not proof that the network is ready for public funds or public validators.

## Current development baseline

- [x] Deterministic single-node ledger with checked transfer arithmetic and fee accounting.
- [x] Signed Ed25519 transfer verification and sender/address binding.
- [x] Sender nonce replay protection.
- [x] Block height/parent continuity checks and append-only block journal replay.
- [x] Single-node JSON-RPC for chain status, balance, and signed transfer submission.
- [x] Single-node atomic block production RPC for bounded batches (up to 1,024 signed transactions), with rollback on any invalid transaction.
- [ ] Persistent mempool, deterministic transaction selection/ordering policy, and proposer/finality rules.
- [x] Native coin metadata RPC identifies FLEUR and reports an explicitly not-finalized issuance policy; no minting RPC is exposed.
- [x] Genesis-issued supply tracking, checked aggregate genesis arithmetic, circulating-supply reporting, and supply invariant tests.
- [ ] Explicit maximum supply cap and validator fee-reward policy finalized.
- [x] Operator `GET /health` endpoint with a smoke-test check.
- [x] REVM sandbox and replayable EVM command journal smoke-tested in CI.
- [ ] EVM contract state committed atomically with chain blocks.
- [ ] EVM transaction signatures, account nonce, intrinsic gas, fee charging/refunds, and failure semantics specified and tested.
- [x] Existing deployed-contract call path that replays persisted state changes across calls/restarts (still separate from canonical blocks).
- [ ] Multi-node peer discovery, authenticated peer messages, block propagation, and synchronization.
- [ ] A consensus/finality mechanism with adversarial and restart tests.
- [ ] Public-facing wallet connected to real chain RPC with transaction signing and receipt/status handling.
- [ ] Explorer API/UI driven by canonical blocks, transactions, balances, and contract data.
- [ ] Clean-environment node bootstrap, configuration validation, backups, and operator documentation.
- [ ] End-to-end multi-node testnet deployment and external test instructions.
- [ ] Independent security review and documented incident/recovery process before any real-value use.

## PoW node implementation status

The PoW protocol core is currently a library path, not a running node service.

- `PowBlockchain` validates PoW headers, parent linkage, median-time-past, transaction commitments, and capped miner subsidy.
- `PersistentPowChain` replays and appends validated PoW blocks to a local JSONL journal.
- The existing `src/bin/node.rs` binary uses the legacy `Blockchain` / `PersistentChain` path. It does **not** mine or validate PoW blocks.
- There is no PoW-specific RPC listener, peer-to-peer transport, block gossip, peer synchronization, or multi-node fork-choice implementation yet.
- The experimental UTXO module is not connected to this PoW block path.

Next implementation sequence:
1. [x] Add a separate PoW node CLI with explicit genesis timestamp/hash/target configuration and a dedicated journal.
2. [x] Expose local read-only status and block-tip details through the CLI; remote RPC remains disabled.
3. [x] Add bounded local mining against the current expected target, with miner address validation and atomic journal append.
4. [ ] Expand integration tests for malformed configuration, timestamp boundaries, retarget boundaries, and supply-cap behavior; the CI smoke test currently checks mine + journal replay using a deliberately trivial target.
5. [ ] Add authenticated peer transport and multi-node synchronization.

Until these steps and the multi-node release gates pass, report the PoW network as not launched and its live mined-block count as zero.

## Release gates

### Gate A — single-node correctness
Run `sh scripts/verify.sh` and `sh scripts/evm-smoke.sh` from a clean checkout. Add restart tests for every persisted state transition. Invalid transactions and failed contract executions must not partially change canonical state.

### Gate B — EVM and ledger atomicity
A contract transaction must be validated and executed against the parent block state. Its EVM state diff, sender nonce, gas charge/refund, receipt, and block hash must commit together or all roll back. The separate JSONL EVM command journal does not satisfy this gate.

### Gate C — multi-node correctness
At least three independently started nodes must converge on the same finalized block/state under normal operation, restarts, delayed messages, and invalid peer data. Document the consensus and threat model; a shared file or one process is not consensus.

### Gate D — wallet and explorer
Wallet balances and receipts must be read from canonical node state. Signed transfers must be verified by the node, have clear confirmation status, and be tested against rejected/duplicate transactions. Explorer data must be derived from the same canonical chain.

### Gate E — public testnet
Publish reproducible node setup, network identifiers, genesis/configuration hashes, RPC limits, faucet policy (if any), monitoring, upgrade/recovery instructions, and a known-limitations page. Keep real funds disabled until security review is complete.

## Current status

**Development prototype only. Not public-testnet ready.** Current CI validates the existing single-node slice and the EVM replay smoke test; it does not validate consensus, multi-node behavior, or atomic EVM/ledger integration.
