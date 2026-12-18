# Fleur Network — PoW and authorized-miner design

**Status: design proposal + isolated issuance-schedule code; not active consensus.**

This document records the current product direction. It does not claim that the
existing development node mines blocks, enforces device registration, or is
safe for real-value use.

## Protocol goals

- Maximum native issuance: 50,000,000 FLEUR (50 million).
- Proof of Work is the block-production mechanism.
- Subsidy halves every two protocol years.
- Only company-authorized Fleur mining devices may submit valid PoW blocks.
- Ordinary CPU, GPU, and third-party ASIC miners are not authorized.
- All full nodes independently validate block linkage, target, work, subsidy,
  transactions, and the authorized device certificate.
- The chain should eventually support Bitcoin-like UTXO payments and an
  Ethereum-compatible EVM execution layer. Neither is complete in the current
  prototype.

## Provisional issuance parameters

The new `src/economics.rs` module isolates the proposed schedule:

| Parameter | Provisional value |
|---|---:|
| Maximum supply | 50,000,000 FLEUR |
| Precision | 8 decimal places |
| Target block interval | 10 minutes |
| Protocol year | 365 days |
| Halving interval | 105,120 blocks (two protocol years) |
| Initial subsidy | 237.82300000 FLEUR per block |
| Scheduled total | 49,999,907.50633440 FLEUR |

The schedule uses integer base units and right-shift halving. Fractional
remainders are rounded down. Therefore the scheduled total is below, not above,
the 50-million hard cap; the small unissued remainder is intentional. A final
consensus specification must freeze these parameters before a public testnet.
Changing block interval or calendar-year semantics changes the meaning of
"every two years" and must be versioned as a consensus change.

At every block, the consensus transition must calculate:

1. expected subsidy from the block height;
2. remaining cap = maximum supply minus already-issued subsidy;
3. permitted subsidy = the smaller of scheduled subsidy and remaining cap;
4. reject any coinbase/reward output above permitted subsidy plus explicitly
   defined transaction fees.

No RPC, wallet, miner, or administrator API may create extra native supply.
Genesis allocations, if any, must be included in the same 50-million budget;
they are not additional to it.

## Authorized Fleur miner model

A proprietary miner application alone cannot prevent alternative software from
mining. Exclusivity must be enforced by consensus, not by branding or a closed
download link.

Proposed validation path:

1. Each sold device receives a unique keypair generated inside a secure element
   or equivalent tamper-resistant hardware. The private key is non-exportable.
2. The company issues a device certificate binding a device ID, public key,
   hardware model, firmware policy, and certificate expiry/epoch.
3. The miner searches PoW candidates locally. It must still satisfy the chain's
   normal target/hash rule; a certificate is not a replacement for PoW.
4. A candidate block includes a signature from the certified device key over a
   domain-separated block-work commitment (network ID, block height, parent
   hash, target, and candidate header hash).
5. Every validating node checks both the PoW target and the device certificate
   against the consensus registry and checks that the certificate was not
   revoked at that block's defined registry height.
6. Nodes reject blocks from unregistered, expired, revoked, or invalid device
   keys. The miner software must never hold the company's root signing key.

The certificate registry, registration transaction, revocation transaction,
key rotation, offline root-key recovery, firmware update policy, and
certificate-expiry behavior are not implemented yet. They require deterministic
on-chain rules and tests before any public testnet.

## Centralization and security trade-offs

This is permissioned mining. The issuer controls which hardware identities can
participate and can revoke them under the published rules. It is not equivalent
to Bitcoin's open mining model. Device keys can be stolen, firmware can be
compromised, certificates can be misissued, and a small authorized fleet can
concentrate block production. Secure elements reduce some risks but do not
prove that a machine is honest or that the company will remain available.

Mitigations to design and test:

- keep root keys offline and use threshold authorization;
- publish the complete certificate/revocation registry and audit trail;
- require multiple independent signers for certificate issuance and revocation;
- define an appeal/recovery process for lost or defective devices;
- retain public verification of PoW and every state transition;
- publish fleet concentration and certificate issuance statistics;
- test key compromise, revocation races, clock skew, stale registry views,
  firmware rollback, and company-key loss.

## Implementation status

- [x] Isolated integer issuance schedule and boundary tests added in
      `src/economics.rs`.
- [ ] Integrate subsidy into canonical block validation and ledger accounting.
- [ ] Replace the current signed-transfer block model with a PoW block header,
      target/difficulty validation, and bounded retargeting rules.
- [ ] Implement UTXO transaction validation and coinbase maturity.
- [ ] Implement device certificates and consensus-enforced miner registry.
- [ ] Implement P2P propagation, chain selection, reorg handling, and multi-node
      adversarial tests.
- [ ] Decide whether and how the EVM state is committed atomically with blocks.
- [ ] Run independent security review before public testnet or real funds.

Until these gates are complete, the current Fleur node remains a single-node
development scaffold. Do not sell mining devices as network-compatible or
promise mining returns based on this prototype.
