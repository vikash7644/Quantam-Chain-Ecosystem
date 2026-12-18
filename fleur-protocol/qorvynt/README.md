# FLEUR protocol modules in QORVYNT Lang

This directory is the first executable QORVYNT-language component maintained
inside the FLEUR repository. The source files use the canonical `.qv`
extension and are run by the public QORVYNT compiler/VM in the FLEUR CI job.

## Current module

- `issuance.qv`: integer-only reference implementation of the provisional
  FLEUR block-subsidy schedule, two-year halving boundaries, 50,000,000 FLEUR
  maximum-supply cap, and regression assertions.

Run from the repository root with a QORVYNT checkout beside this repository:

```sh
cargo run --locked --manifest-path ../qorvynt-lang/Cargo.toml -- fleur-protocol/qorvynt/issuance.qv
```

The FLEUR GitHub Actions workflow performs this check on pushes and pull
requests. It checks that QORVYNT can execute the policy program; it does not
claim that the Rust chain currently invokes the QORVYNT VM during consensus.

## Migration boundary

The current FLEUR node, ledger, proof-of-work prototype, and EVM sandbox remain
Rust-hosted. The QORVYNT issuance program is a deterministic reference model,
not yet the source of canonical block rewards. A later migration must add a
versioned host interface, deterministic integer semantics, resource metering,
state-transition integration, and cross-implementation differential tests
before QORVYNT can safely influence consensus.

Do not use floating-point values, wall-clock reads, random values, network
calls, or host-dependent behavior in consensus policy programs. Keep monetary
amounts in integer base units. The 50,000,000 FLEUR cap, 10-minute target and
237.823 FLEUR initial subsidy remain provisional until explicitly frozen in a
versioned network specification.

## Planned QORVYNT modules

1. Transaction validation rules with deterministic signed-input fixtures.
2. UTXO selection and conservation checks.
3. Block-header and proof-of-work validation rules.
4. Authorized-miner certificate policy and revocation fixtures.
5. EVM call policy and deterministic gas/fee accounting.

Each module must execute in QORVYNT CI and have negative tests before it is
described as implemented. The goal is gradual, verifiable adoption—not
renaming Rust files or copying upstream implementations and calling them
QORVYNT.
