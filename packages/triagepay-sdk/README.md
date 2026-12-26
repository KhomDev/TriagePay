# triagepay-sdk

One call wraps an agent's payment in the TriagePay policy wallet. The key
that signs can call only `pay`. The wallet caps the call, caps the day, and
allowlists the payee.

```js
import { payPerCall, createPolicyPayer } from "triagepay-sdk";

await payPerCall({
  url: "https://api.example/v2/scan",
  body: finding,
  payer: createPolicyPayer({
    wallet: "wallet.testnet",
    signerId: "agent.testnet",
    sign: (call) => near.signAndSend(call),
  }),
});
```

`sign(call)` is yours. `call` is `{ receiverId, methodName: "pay", args, gas, deposit: "0" }`.
This package does not read a secret and does not import `near-api-js`.

That is the two-minute path, once the wallet and the pay-only key exist:
`payPerCall` plus `createPolicyPayer`. The MCP server and a small outside
agent that does the same thing live in [examples](../../examples/README.md).

`paid: true` means a payment was signed. It does not mean the server accepted
it, so check `response.status`. While the server answers `settlement_pending`,
`payPerCall` sends the same proof again, up to `maxPendingRetries` times (40).
If it still fails, resend `proof` yourself. Calling `payPerCall` again pays
again.

A NEAR AI tool that can do the same call, and nothing else:

```js
import { nearAiPaymentTool } from "triagepay-sdk";

const tool = nearAiPaymentTool({
  wallet: "wallet.testnet",
  token: "wrap.testnet",
  sign: (call) => near.signAndSend(call),
});
```

Register `tool.function` with the model and run `tool.execute` only after
the model asks for it. The wallet still refuses a payee that is not allowed.

## Chain Signatures

`erc20TransferCalldata`, `eip1559SigningHash` and `ecdsaSignRequest` build a
NEAR `sign` request for an ERC-20 `transfer` on Base Sepolia.
`evmAddressFromNearKey` turns the signer's `derived_public_key` into the
EVM address, and `normalizeMpcSignature` plus `signedEip1559` turn the MPC
answer into a raw transaction. The package does not submit anything. One
real testnet request, its signature and the recovery check are in
[docs/contracts/chain-signatures.md](../../docs/contracts/chain-signatures.md).

## Tests

```sh
cd packages/triagepay-sdk
npm test
```

The package has no runtime dependencies. The tests use `fast-check`, so run
`npm ci` first.
