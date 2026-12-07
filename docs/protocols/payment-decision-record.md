# Payment decision records (TriagePay profile, v1)

Status: **implemented**, TriagePay-native, version 1 of this profile. This
is not an upstream x402 standard, not part of the x402 v2 core
specification, and not an independently audited certification. It is a
local auditability feature of this repository.

A payment decision record explains one decision the gateway made about one
NEAR payment: which checks ran, what each produced, the verified transfer
behind an authorization, and how far the payment lifecycle had advanced
when the record was signed. The record is a versioned JSON object, is
signed with ed25519 over its canonical JSON, and is verified offline by the
`aps-verify` binary in `crates/decision`.

**The record never decides anything.** It is an explanation and a
cryptographic commitment to a decision that the existing gateway logic has
already made. Authorization, funding, replay protection, settlement and
refusal all continue to run exactly as before (`crates/api/src/x402.rs`,
`crates/near-adapter/src/verify.rs`). A missing or failed signature never
changes a payment outcome; it only makes the record say it is unsigned.

## Where records are produced

Records are produced for the paid x402 route `POST /v2/scan` when the NEAR
provider is active (`APS_PROVIDER=near`):

| Event | Record |
|---|---|
| A presented proof is refused before the chain is read (caller binding, requirements echo, replay) | `decision: rejected`, the failing check, no settlement |
| The chain has no final answer (or cannot be read) | `decision: pending`, `settlement: null` |
| A transfer verified but did not fund (wrong amount, late transfer) | `decision: rejected`, the observed receipt, `job.state: not_set` |
| A transfer verified and funded the intent | `decision: authorized`, the verified receipt, the job outcome |

The record is created only after the intent is known, so it is always keyed
by the intent id. `GET /payment/intents/{intent_id}/decision` returns the
latest record for that intent. The successful `/v2/scan` response also
carries it under `payment_decision`; a replay of the same proof and request
returns the same stored record.

Not produced, by design:

- With the mock provider (`APS_PROVIDER` unset or `mock`) there is no
  on-chain payment to describe, so no record is produced and the response
  carries no `payment_decision`.
- The lower-level `POST /payment/intents/{id}/observations` route shares
  the receipt and reconciliation code but performs no x402 requirement
  checks, so it does not emit records in v1.

## Lifecycle

A record is created when the decision is reached, never earlier. It never
contains a transaction hash the client did not present, and it never claims
settlement before the receipt verifier has confirmed a token transfer.

| Lifecycle state | Meaning |
|---|---|
| `rejected` | The payment was refused. `reason_code` names the refusing check. |
| `pending` | No final answer yet: not final on chain, or the chain could not be read. |
| `verified` | The token receipt verified and the intent was funded; the paid job did not settle (validation failure, scanner failure, attempt limit, or no attempt yet). |
| `settled` | The token receipt verified, and the ledger job settled against a report content hash. |

`execution.observed` says whether the server read the transaction from the
chain. `execution.final` says whether the chain reported it final. A
rejection that happened before any chain read carries `observed: false`.

## Where each check is performed

The record's `checks` list names only checks the gateway itself ran on this
request. A check that an earlier refusal skipped stays `not_evaluated`; it
is never reported as passed.

| Check id | Evaluation point | Passes when |
|---|---|---|
| `payment.payload` | `parse_payment_payload` | The `PAYMENT-SIGNATURE` payload decoded and carried the required fields |
| `payment.network` | `scan_v2_inner` | The payload network is this server's network |
| `payment.intent_known` | `scan_v2_inner` | The intent id was issued by this server |
| `payment.caller_binding` | `scan_v2_inner` | The requirement was issued to this caller |
| `payment.requirements` | `check_accepted` | The echoed requirements equal the issued ones (scheme, network, asset, payee, amount, memo, method, flow) |
| `payment.replay` | consumption-key checks | The presented transaction was not consumed by another intent and the intent is not funded by a different transaction |
| `payment.receipt` | `aps_near::verify` via `observe_and_fund` | A finalized receipt executed by the token contract carries a `ft_transfer` (1 yocto, no `ft_transfer_call`) whose NEP-141 event pays the gateway with this memo |
| `payment.amount_reconciliation` | `aps_payment::reconcile` | The event amount and asset equal the intent exactly |
| `ledger.deposit` | `observe_and_fund` | The idempotent `intent:<id>` deposit was applied (or replayed) |
| `service.settlement` | `run_paid_scan` | The paid job settled against the report content hash |

The policy wallet's own checks — paused, agent active, token allowlist,
payee allowlist, per-call and daily limits, owner review and approval —
run on chain in `contracts/policy-wallet`. The server does not re-derive
them and the record does not claim them. What the record does carry for a
wallet-mediated payment is the token contract's own transfer event, whose
`old_owner_id` (`payment.payer`) is the wallet contract; the event could
only exist if the wallet's `pay` executed and its `ft_transfer` succeeded.

## Schema (v1)

`schema` is `"triagepay.payment-decision"` and `version` is `1`. Every field
is always present; an absent optional value is JSON `null`. Unknown fields
are rejected by the verifier.

| Field | Type | Meaning |
|---|---|---|
| `schema` | string | `triagepay.payment-decision` |
| `version` | integer | `1` |
| `record_id` | string | `pd_` plus 128 random bits as lowercase hex |
| `created_at` | integer | Unix seconds at record creation |
| `network` | string | `near:testnet`, `near:mainnet` (or `aps:mock` if a record ever existed for mock) |
| `issuer` | object | `{component, version}` of the producing server |
| `payment` | object | Intent id, payee, asset, exact `amount_atomic` string, memo, presented `signer_id`, verified `payer` (token event's `old_owner_id`) or `null`, and the SHA-256 of the canonical accepted requirements or `null` |
| `decision` | string | `authorized`, `rejected` or `pending` |
| `reason_code` | string/null | The refusing or pending reason (a check's `reason_code`) |
| `checks` | array | One object per check: `id`, `version`, `result`, `reason_code`, `source`, `params`, `evidence` |
| `execution` | object/null | `transaction`, `signer_id`, `observed`, `final` |
| `settlement` | object/null | Verified receipt facts and the job outcome (below) |
| `lifecycle` | object | `state` and zero-based `attempt` |
| `signature` | object/null | `algorithm`, `key_id`, `public_key`, `signed_sha256`, `value` |
| `signature_note` | string/null | Why there is no signature (`signing_key_unavailable`, `signing_failed`) |

`checks[].result` is one of:

| Result | Meaning |
|---|---|
| `passed` | The check ran and passed |
| `failed` | The check ran and failed |
| `not_evaluated` | The check was not reached because an earlier check decided |
| `unavailable` | The check applies but its input was not available (for example a transaction not final yet) |

An `unavailable` or `not_evaluated` check is never treated as a pass. The
verifier reports those states as they are.

`settlement` is present only when a transfer verified:

| Field | Meaning |
|---|---|
| `job.state` | `not_set`, `settled` or `refunded` |
| `job.job_id` | The ledger job id when a job existed |
| `job.report_hash` | The 64-hex report content hash a settlement was bound to |
| `job.deposit_idempotency_key` | The funding deposit key, `intent:<intent_id>` |
| `receipt` | The token receipt facts: transaction, receipt id, executor, predecessor, payer, receiver, exact atomic amount, memo, block time, event standard and name |
| `receipt_sha256` | SHA-256 of the canonical `receipt` object |

## Canonicalization

The bytes a signature covers are canonical JSON:

- object keys sorted by Unicode code point;
- no insignificant whitespace;
- strings escaped as `serde_json` escapes them;
- integers only. A floating-point number anywhere in the record is
  rejected, because two JSON encoders can disagree on the shortest
  round-trip form of an `f64`, and this profile never needs one.

The signature covers the record with its `signature` member set to
`null` (including `signature_note`). The verifier rebuilds exactly those
bytes and reports whether the input bytes were already canonical. A record
that was reformatted (pretty-printed, keys reordered) still verifies,
because the signature covers the canonical rendering rather than the
transmitted bytes; the report's `canonicalization.raw_is_canonical` says
which it was.

## Signing and the trust model

- Algorithm: ed25519 (`ed25519-dalek 2.2.0`, the version `crates/auth`
  already pins).
- `key_id` is the first 8 bytes of SHA-256 of the public key, lowercase
  hex. It is a short label, not a trust anchor.
- The public key travels in the record (`signature.public_key`, 32 bytes of
  lowercase hex). A verifier trusts only keys supplied to it out of band.
  There is no key registry and no remote signing service.
- The server reads a 32-byte hex seed from `APS_DECISION_SIGNING_KEY` at
  start-up and logs the public key (never the seed). An unset variable
  means records are produced **unsigned** with
  `signature_note: "signing_key_unavailable"`. A malformed variable stops
  start-up with the variable name, never its value.
- If signing itself fails, the record is left with `signature: null`,
  `signature_note: "signing_failed"`, and the payment proceeds exactly as
  it would have. A record is never labelled signed without a signature.

Generate a seed offline, for example with the standard-library only:

```text
python -c "import secrets; print(secrets.token_hex(32))"
```

Derive the public key a verifier should trust:

```text
cargo run -p aps-decision --bin aps-verify -- public-key --seed <64 hex>
```

## Local verification

```text
cargo run -p aps-decision --bin aps-verify -- verify \
  --record docs/protocols/examples/settled.json \
  --public-key 197f6b23e16c8532c6abc838facd5ea789be0c76b2920334039bfa8b3d368d61 \
  --pretty
```

Exit codes: `0` when the overall status is `valid_signature_consistent`,
`1` otherwise, `2` for a usage error. The order of checks never changes
the fact that a signature is valid or not.

The report separates:

| Section | What it establishes |
|---|---|
| `schema` | The value is a v1 record with the required fields and no unknown ones |
| `canonicalization` | The canonical form, whether the input bytes were canonical, and whether `signed_sha256` matches |
| `signature` | `valid`, `invalid`, `unverified` or `unsigned`, with a reason code |
| `payment_binding` | The record's own facts agree: memo is the intent id, receipt matches payee/asset/amount, lifecycle agrees with the decision and job state, an authorized record has no failed payment check, a refusal names the failing check |
| `evidence` | Commitments match: `settlement.receipt_sha256`, a passed receipt check has evidence, a passed deposit check names the deposit key |
| `settlement` | The claimed state, whether the receipt is present, whether it is internally consistent, and that it was **not** independently re-read |

`overall` is one of `schema_invalid`, `signature_invalid`,
`signature_unverified`, `unsigned`, `valid_signature_consistent` or
`valid_signature_inconsistent`. It is never a bare `VALID`.

A compact sample report for the settled example:

```json
{"overall":"valid_signature_consistent",
 "signature":{"state":"valid","algorithm":"ed25519","key_id":"b600306cfa76723f","trusted_key":true,"reason":null},
 "payment_binding":{"ok":true,"problems":[]},
 "evidence":{"ok":true,"problems":[]},
 "settlement":{"claimed":"settled","receipt_present":true,"job_state":"settled",
               "internally_consistent":true,"independently_verified":false,
               "note":"the verifier does not read NEAR; the receipt facts are the issuer's record of a chain read"}}
```

## What a valid signature proves, and what it does not

A valid ed25519 signature proves that the holder of the listed public key
signed exactly these canonical bytes. It does **not** prove that:

- the issuer ran the checks it says it ran, or ran them correctly;
- the inputs to those checks (an RPC answer, a caller identity) were true;
- the record is complete, or that no other decision was made;
- the payment settled. The verifier does not read NEAR; it checks the
  receipt's internal consistency and commitment, and says so.

The report always prints these limitations, and lists the claims that
remain issuer assertions. Treat a record as evidence of what the issuer
committed to, not as proof that what it says happened happened.

## Examples

All accounts, keys and transaction identifiers below are fictional. The
three records were signed with a throwaway test key whose public key is
`197f6b23e16c8532c6abc838facd5ea789be0c76b2920334039bfa8b3d368d61`
(`key_id` `b600306cfa76723f`). The seed is published with the example
generator so the records can be reproduced; it must never be used for
anything else. Reproduce them with:

```text
cargo run -p aps-decision --example decision_examples
```

### Post-settlement outcome (authorized, job settled)

[`docs/protocols/examples/settled.json`](examples/settled.json)

```json
{
  "schema": "triagepay.payment-decision",
  "version": 1,
  "record_id": "pd_example_settled",
  "created_at": 1765200100,
  "network": "near:testnet",
  "issuer": { "component": "triagepay-aps-api", "version": "0.1.0" },
  "payment": {
    "intent_id": "aps2_6900c3d0_00001_9f2c61d4a7b3e05c18d2f4a6b9c7e301",
    "payee": "gateway.example.testnet",
    "asset": "usdc.example.testnet",
    "amount_atomic": "1000000",
    "memo": "aps2_6900c3d0_00001_9f2c61d4a7b3e05c18d2f4a6b9c7e301",
    "signer_id": "agent.example.testnet",
    "payer": "agent.example.testnet",
    "requirements_sha256": "c9e54cd984bc84fe7248dd5216fd659430a07c733d80d748a1cfc95a24968093"
  },
  "decision": "authorized",
  "reason_code": null,
  "checks": [
    { "id": "payment.payload", "version": 1, "result": "passed", "reason_code": null, "source": "triagepay-api", "params": null, "evidence": null },
    { "id": "payment.network", "version": 1, "result": "passed", "reason_code": null, "source": "triagepay-api", "params": null, "evidence": null },
    { "id": "payment.intent_known", "version": 1, "result": "passed", "reason_code": null, "source": "triagepay-api", "params": null, "evidence": null },
    { "id": "payment.caller_binding", "version": 1, "result": "passed", "reason_code": null, "source": "triagepay-api", "params": null, "evidence": null },
    { "id": "payment.requirements", "version": 1, "result": "passed", "reason_code": null, "source": "triagepay-api", "params": null, "evidence": null },
    { "id": "payment.replay", "version": 1, "result": "passed", "reason_code": null, "source": "triagepay-api", "params": null, "evidence": null },
    { "id": "payment.receipt", "version": 1, "result": "passed", "reason_code": null, "source": "triagepay-api", "params": null,
      "evidence": { "kind": "receipt", "sha256": "9851049e15bb0bf6ff379845be3b3ef54e6790f2841d3744c064f1dcd932c023", "source": "near-chain" } },
    { "id": "payment.amount_reconciliation", "version": 1, "result": "passed", "reason_code": null, "source": "triagepay-api", "params": null, "evidence": null },
    { "id": "ledger.deposit", "version": 1, "result": "passed", "reason_code": null, "source": "triagepay-api", "params": null, "evidence": null },
    { "id": "service.settlement", "version": 1, "result": "passed", "reason_code": null, "source": "triagepay-api", "params": null, "evidence": null }
  ],
  "execution": {
    "transaction": "9VrJExampleTransactionHash11111111111111111111",
    "signer_id": "agent.example.testnet",
    "observed": true,
    "final": true
  },
  "settlement": {
    "job": {
      "state": "settled",
      "job_id": "job_0000000000000002",
      "report_hash": "bbd565b111ae3978ac153db249d4573a7e4e970e3567280722ce4a6ad877303c",
      "deposit_idempotency_key": "intent:aps2_6900c3d0_00001_9f2c61d4a7b3e05c18d2f4a6b9c7e301"
    },
    "receipt": {
      "transaction": "9VrJExampleTransactionHash11111111111111111111",
      "receipt_id": "H9x2ExampleReceipt1111111111111111111",
      "executor": "usdc.example.testnet",
      "predecessor": "agent.example.testnet",
      "payer": "agent.example.testnet",
      "receiver": "gateway.example.testnet",
      "amount_atomic": "1000000",
      "memo": "aps2_6900c3d0_00001_9f2c61d4a7b3e05c18d2f4a6b9c7e301",
      "block_time_unix": 1765200000,
      "event_standard": "nep141",
      "event": "ft_transfer"
    },
    "receipt_sha256": "9851049e15bb0bf6ff379845be3b3ef54e6790f2841d3744c064f1dcd932c023"
  },
  "lifecycle": { "state": "settled", "attempt": 0 },
  "signature": {
    "algorithm": "ed25519",
    "key_id": "b600306cfa76723f",
    "public_key": "197f6b23e16c8532c6abc838facd5ea789be0c76b2920334039bfa8b3d368d61",
    "signed_sha256": "70bdf961c785bf5e3b02e4e81a355a9580e32ac3568dcd2b08d062f8ca4e039f",
    "value": "fe2f8e9ca17fdb8e95f985fa8e34ce800d21f5a05223fe2af136aee877e6c2426c6f4790d1da6ae5658f8fe8cd38cb90b3387c3dce737a496ac6f8406e666e02"
  },
  "signature_note": null
}
```

### Authorized record whose paid job was refunded

The transfer verified and funded the intent, so the payment decision is
`authorized`; the envelope failed validation, so the job was refunded and
the lifecycle stays `verified`. The `service.settlement` check is `failed`
with `envelope_invalid`, and the payment is retained for a retry with the
same proof and a corrected body.

[`docs/protocols/examples/authorized-verified.json`](examples/authorized-verified.json)

### Rejected record (wrong amount)

The token receipt verified but moved `999999` atomic units where `1000000`
were required. The record is `rejected` with `reason_code`
`amount_mismatch`; `payment.receipt` passed, `payment.amount_reconciliation`
failed, and the observed receipt is preserved. The transfer is an orphan
for an operator-approved refund; the requirement stays open for the exact
payment.

[`docs/protocols/examples/rejected.json`](examples/rejected.json)

## Retention, versioning and failure behaviour

- **Process-local.** Records live in memory, one latest record per intent,
  for the life of the process; a restart loses them. The ledger itself is
  also process-local in this milestone (ADR-0012), so records and the state
  they describe have the same lifetime.
- **One latest record.** A retry after a failed scan produces a new record
  and replaces the stored one. Each record names its `attempt`; the
  `GET` route returns the most recent. Signed records are not chained in
  v1, so an earlier superseded record is not retained.
- **Versioned.** `schema` and `version` are fixed strings. A breaking
  change to fields, check ids or lifecycle states bumps `version`; the
  verifier refuses an unknown version as `schema_invalid`.
- **Signing failure.** Never a payment failure. The record is emitted with
  `signature: null` and a `signature_note`; the verifier reports
  `overall: "unsigned"` and `signature.state: "unsigned"`.

## Limitations and future work

- No record with the mock provider (no on-chain payment to describe).
- No record from the `POST /payment/intents/{id}/observations` route.
- No durable record store; no cross-process retrieval.
- No re-derivation of the policy wallet's internal limit and allowlist
  decisions; the record carries the token event that their enforcement
  produced, not the wallet's own view.
- No chain re-verification in the offline verifier. It checks the receipt
  facts against the payment and each other, and the commitment; it does not
  re-read the transaction. Re-running `aps_near::check_outcome` against the
  raw transaction outcome is the deterministic check that would close that
  gap.
- No key rotation or key registry. A verifier is given the trusted public
  key out of band.
