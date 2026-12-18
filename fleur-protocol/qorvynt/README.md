# FLEUR protocol modules in QORVYNT Lang

The `.qv` programs are executable QORVYNT reference models, run by the
QORVYNT compiler/VM in FLEUR GitHub Actions.

- `issuance.qv`: provisional subsidy schedule, two-year halving and 50m cap.
- `tx_validation.qv`: account-ledger transfer rules, address validation,
  positive amount, non-negative fee, sequential nonce/replay rejection,
  balance checks, and rejection-without-state-mutation checks.
- `mining_reward.qv`: miner reward eligibility, two-year halving, remaining-supply clipping, and no-reward cases.\n- `pow_validation.qv`: candidate header policy checks for expected height,
  parent linkage, non-negative work/target values, and work-at-or-below-target.

## Security and integration boundary

These programs demonstrate real QORVYNT execution, but FLEUR's canonical Rust
ledger and PoW verifier still perform consensus-path validation. The
transaction example uses small integer account fixtures and does not verify
Ed25519 signatures; the Rust host currently verifies those. The PoW example
uses small numeric fixtures only: it does NOT calculate SHA-256, serialize a
real block header, or validate 256-bit targets. Rust currently calculates the
double-SHA-256 header hash and compares it with the target.

None of these QORVYNT models is yet called by the node's canonical state
transition. Before consensus integration, add deterministic host bindings,
fixed-width integer and overflow semantics, signature verification, resource
metering, and differential tests against Rust. A passing example is not proof
of network consensus safety. Issuance constants remain provisional until
frozen in a versioned network specification.
