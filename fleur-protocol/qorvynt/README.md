# FLEUR protocol modules in QORVYNT Lang

The `.qv` programs are executable QORVYNT reference models, run by the
QORVYNT compiler/VM in FLEUR GitHub Actions.

- `issuance.qv`: provisional subsidy schedule, two-year halving and 50m cap.
- `tx_validation.qv`: account-ledger transfer rules, address validation,
  positive amount, non-negative fee, sequential nonce/replay rejection,
  balance checks, and rejection-without-state-mutation checks.

## Security and integration boundary

These programs demonstrate real QORVYNT execution, but FLEUR's canonical Rust
ledger still performs consensus-path validation. The transaction example uses
small integer account fixtures and does not verify Ed25519 signatures; the
Rust host currently verifies those. It is not yet called by the node's
canonical state transition.

Before consensus integration, add deterministic host bindings, fixed-width
integer and overflow semantics, signature verification, resource metering,
and differential tests against Rust. A passing example is not proof of
network consensus safety. Issuance constants remain provisional until frozen
in a versioned network specification.
