# ADR 0014: Payment decision records

Status: accepted

## Context

The gateway decides, per presented proof, whether a payment is authorized,
whether it funds an intent, and whether the paid job settles. Those
decisions are visible only as HTTP status codes, `PAYMENT-RESPONSE`
headers and transient log lines. An operator, a payer or a reviewer cannot
later inspect why a payment was accepted or refused, which checks ran,
what evidence supported them, or whether "paid" meant authorized or
actually settled.

The record must not become an authorization input, a remote service, or a
new dependency on the payment critical path. The project already pins
`ed25519-dalek 2.2.0` and `sha2 0.10.9` for NEP-413 in `crates/auth`, and
its NEAR receipt verifier is the source of truth for settlement.

## Decision

Introduce `crates/decision`, a dependency-light crate (`ed25519-dalek`,
`sha2`, `getrandom`, `serde`, `serde_json`) that defines a versioned
payment decision record, canonical JSON, an ed25519 signer, and an offline
verifier (`aps-verify`). The API builds records from the state it has
already established in `crates/api/src/x402.rs` and the `FundingResult`
from the one funding path; it never re-runs a check to fill a record.

Invariants:

- The record is an explanation and a commitment, never an input.
  Authorization, replay protection, funding and settlement keep their
  existing code paths and outcomes.
- A missing or failed signature changes only the record: `signature` is
  `null` with a `signature_note`. It never changes a payment.
- `settlement` is present only after `crates/near-adapter`'s receipt
  verifier produced the transfer evidence; the record never invents a
  transaction hash or a settlement claim.
- A check skipped by an earlier refusal is `not_evaluated`; unavailable
  input is `unavailable`; neither is a pass.
- The verifier reports schema, canonicalization, signature, binding,
  evidence and settlement separately and prints what a valid signature
  does not prove. There is no bare `VALID`.
- Records are emitted for the NEAR provider only; the mock provider has no
  on-chain payment to describe.

## Consequences

- The paid route gains a `payment_decision` field and one read route. The
  mock provider and the `/payment/intents` observation route keep their
  current shapes (no record).
- A signing key is optional and read from `APS_DECISION_SIGNING_KEY`. The
  server logs the public key, never the seed. There is no key registry:
  the verifier is given the trusted public key out of band.
- Records are process-local, one latest record per intent, like the ledger
  they describe. Durability arrives with the ledger persistence milestone
  (ADR-0012), not before.
- The offline verifier does not read NEAR, so settlement verification is
  internal consistency plus a hash commitment. Re-running
  `aps_near::check_outcome` against the raw transaction outcome remains
  the deterministic chain check; wiring it into the verifier is future
  work.
- The policy wallet's internal limit, allowlist and approval decisions are
  not re-derived. The record carries the token event their enforcement
  produced, and says so.
