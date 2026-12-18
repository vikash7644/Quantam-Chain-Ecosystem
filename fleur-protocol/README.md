# Fleur Network — independent protocol

Fleur Network is an independent blockchain protocol project. It is not a
Solana fork and shares no source files with Zenvora Lang. The current product
direction is a 50-million-FLEUR Proof-of-Work network with a two-year halving
and company-authorized mining devices; see [FLEUR_POW_DESIGN.md](FLEUR_POW_DESIGN.md).
The issuance schedule is enforced by the experimental PoW chain path, but that path is not yet the canonical RPC node. The selected smart
contract target is Solidity/EVM only. A REVM-backed sandbox method is exposed over RPC,
but it does not share state with the persistent ledger.

## Implemented in this development slice

- Deterministic transfer ledger with checked arithmetic and fee accounting.
- Genesis-issued native supply is tracked with checked u128 arithmetic; current circulating balances and burned transfer fees are exposed in chain status.
- Transfers cannot mint supply; supply-invariant tests check that circulating balances plus burned fees equal genesis issuance.
- Ed25519 signatures with public-key-to-sender binding and tamper rejection.
- Per-sender sequential nonces to reject replayed transactions.
- Atomic block application that rejects invalid transactions without partial state changes.
- SHA-256 block hashes, block-height checks, and parent-hash continuity checks.
- Append-only JSONL journal with validation and deterministic replay on restart; startup rejects journals larger than 64 MiB or containing more than 100,000 blocks instead of attempting unbounded replay.
- Operator health endpoint `GET /health` reports service status and current chain height for smoke checks and deployment probes.
- `fleur_getBalance` returns the balance as a decimal string with `asset: FLEUR`, `unit: base-unit`, and `amountEncoding: decimal-string`; no human-facing decimal precision has been finalized.
- JSON-RPC method `fleur_nativeCoin` identifies the planned FLEUR native asset; it explicitly marks the supply policy as not finalized and network status as development-only. This metadata is not evidence of a public launch or integrated gas settlement.
- Single-node HTTP JSON-RPC methods: `fleur_chainStatus`, `fleur_getBalance`,
  `fleur_submitTransaction`, `fleur_produceBlock` to construct and atomically seal a block from up to 1,024 signed transactions, `fleur_submitBlock` for validating an explicitly supplied block, and `fleur_getBlockByHeight` for persisted block lookup. `fleur_produceBlock` is a single-node development block-production API, not a mempool or distributed proposer.
- Initial Ethereum metadata compatibility methods: `eth_chainId` (development chain ID defaults to decimal 61800 / `0xf168`; override with `FLEUR_CHAIN_ID`) and `eth_blockNumber`. These are a small RPC subset, not full Ethereum JSON-RPC compatibility.
- A pinned REVM 43.0.3 execution sandbox plus a replayable EVM command journal. `fleur_evmPersistentDeployAndCall` deploys bytecode and calls it; `fleur_evmPersistentCall` replays the journal and calls an existing contract address.
- Experimental PoW path: validates configured-target proof-of-work, parent/height linkage and miner-bound transaction commitments; applies the scheduled, 50-million-FLEUR-capped subsidy atomically with signed transfers.
- `PersistentPowChain` appends validated PoW blocks to a JSONL journal and revalidates them on restart; tests cover reward replay and ensuring rejected blocks are not appended.
- Executable QORVYNT `.qv` reference policies for issuance, transaction checks, PoW header policy and miner rewards run in GitHub Actions. Rust remains the authoritative implementation; QORVYNT policies are not yet called by canonical node state transitions.
- GitHub Actions checks for formatting, tests, and a release build.

## Not public-testnet ready

This is a development scaffold, **not a public testnet**. There is no distributed
consensus or peer-to-peer networking. `fleur_evmSandboxDeployAndCall` runs init bytecode
and calls the resulting contract in a fresh in-memory EVM, and is not a production Ethereum-compatible transaction path. The separate EVM command journal can replay deployments and calls to existing contract addresses across requests and restarts, but it is not included in chain blocks, has no standard contract-code/storage query methods, and is not an atomic part of block validation. Ethereum account/signature handling
and EVM gas settlement are not integrated with ledger transactions. The canonical JSONL journal is an MVP persistence layer, capped at 64 MiB and 100,000 replayed blocks per startup; it is not a production database. The `/health` endpoint is a process/readiness probe, not a consensus or data-integrity guarantee. `fleur_submitTransaction` currently seals one accepted transaction per block; `fleur_submitBlock` accepts a caller-supplied block and validates it atomically, but there is no transaction mempool, block proposer, or production ordering. `fleur_getBlockByHeight` scans the local JSONL journal for explorer clients; height 0 (genesis) is configuration-defined and is not returned as a persisted block.
The demo binary uses a deterministic test key and must never be used with real
funds. Do not expose the development RPC server publicly.

## Clean-environment bootstrap

Install a current stable Rust toolchain with Cargo, then run from the repository
root:

```sh
cd fleur-protocol
cargo fmt --all -- --check
cargo test --all-targets
cargo build --release
sh scripts/verify.sh
sh scripts/evm-smoke.sh
```

The verification script runs the formatting, test, and release-build checks. The EVM smoke script starts the release node and exercises the EVM JSON-RPC path end to end (using `curl`).

This smoke test confirms the basic Ethereum metadata methods, deployment, a later call
to the returned contract address, and journal replay across RPC requests. It does **not**
prove block-level EVM state commitment or ledger gas integration.

Run the demo binary:

```sh
cargo run --release
```

Run the single-node development JSON-RPC server in a separate process:

```sh
FLEUR_RPC_ADDR=127.0.0.1:8545 cargo run --release --bin node
```

Optional environment variables:

- `FLEUR_JOURNAL`: append-only journal path (default `./data/fleur-chain.jsonl`).
- `FLEUR_GENESIS_ADDRESS`: address to fund at genesis (default empty ledger).
- `FLEUR_GENESIS_BALANCE`: initial balance for that address (default `0`; invalid non-integer values stop startup rather than silently becoming zero; a nonzero balance without `FLEUR_GENESIS_ADDRESS` also stops startup).
- `FLEUR_RPC_ADDR`: bind address (default `127.0.0.1:8545`).
- `FLEUR_EVM_JOURNAL`: replayable EVM command journal path (default `./data/fleur-evm.jsonl`).
- `FLEUR_CHAIN_ID`: development chain ID as an unsigned decimal integer (default `61800`; invalid values are reported as a JSON-RPC configuration error).

The server supports JSON-RPC 2.0 over `POST /rpc`. For example, query status:

```sh
curl -s http://127.0.0.1:8545/rpc \
  -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"fleur_chainStatus"}'
```

For a disposable EVM sandbox smoke test, submit init bytecode that returns a tiny
runtime contract. The returned `returnData` should be a 32-byte hex value ending in
`2a` (decimal 42):

```sh
curl -s http://127.0.0.1:8545/rpc \
  -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":2,"method":"fleur_evmPersistentDeployAndCall","params":{"initCode":"0x600a600c600039600a6000f3602a60005260206000f3"}}'
```

The persistent method appends the deployment/call command to the EVM JSONL journal and replays the command history on subsequent requests and restarts. The journal is still separate from chain blocks and ledger transactions; reported gas is diagnostic only and is not charged. The older `fleur_evmSandboxDeployAndCall` method remains available for isolated, stateless testing.

### Experimental PoW node/miner CLI

A separate `fleur-pow-node` binary now opens and replays the PoW journal. It has
two local commands:

```sh
cargo run --release --bin fleur-pow-node -- status
cargo run --release --bin fleur-pow-node -- mine
```

Required configuration (the same values must be reused every time this journal
is opened):

- `FLEUR_POW_GENESIS_HASH`: 64 hex characters.
- `FLEUR_POW_INITIAL_TARGET`: 64 hex characters, big-endian target.
- `FLEUR_POW_GENESIS_TIMESTAMP`: fixed Unix timestamp in seconds.
- `FLEUR_MINER_ADDRESS`: required only for `mine`; receives the block subsidy.
- `FLEUR_POW_MAX_ATTEMPTS`: bounded nonce attempts (default 1,000,000).
- `FLEUR_POW_JOURNAL`: PoW journal path (default `./data/fleur-pow-chain.jsonl`).

For a disposable smoke test only, an all-`ff` target makes a solution immediate.
That target provides effectively no mining difficulty and is **not suitable for
a public network or any value-bearing testnet**. Use a fresh journal and a
genesis timestamp safely earlier than the machine clock. This CLI currently
mines empty-transaction blocks only; it is not connected to a mempool, remote
RPC, peer network, or hardware miner. It is a local development harness, not a
launched network.

## Ten-day sprint target

1. Protocol rules and clean bootstrap.
2. Signed transaction envelope and key verification.
3. Block validation and parent continuity.
4. Append-only journal and replay validation.
5. Single-node RPC.
6. Integrate the REVM engine with an isolated deploy/call sandbox and add compatibility tests.
7. Connect EVM state, transaction validation, gas settlement, and rollback to chain blocks.
8. Multi-node synchronization and adversarial tests.
9. End-to-end testnet scripts and explorer-facing APIs.
10. CI evidence, operational docs, and limitations report.

Transfer fees are currently burned rather than paid to validators. The experimental `PowBlockchain`/`PersistentPowChain` path now enforces the proposed 50-million-FLEUR capped subsidy and persists/replays PoW blocks, but it is separate from the canonical RPC `Blockchain`/`PersistentChain` path. The node's canonical RPC path therefore does not yet enforce PoW or mining rewards. The PoW library path now includes 2,016-block difficulty retargeting and median-time-past checks, but no wall-clock future-drift policy, distributed consensus, peer-to-peer networking, or authorized-miner device registry exists yet. The new CLI is a local single-process harness and is not the canonical RPC node. The sprint target is a testnet prototype, not a security-audited mainnet.
