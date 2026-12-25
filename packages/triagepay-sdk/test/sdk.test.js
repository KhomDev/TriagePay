import test from "node:test";
import assert from "node:assert/strict";
import {
  BASE_SEPOLIA_USDC,
  buildPaymentPayload,
  createPolicyPayer,
  decodeHeader,
  ecdsaSignRequest,
  encodeHeader,
  erc20TransferCalldata,
  keccak256Hex,
  nearAiPaymentTool,
  payPerCall,
  policyPayCall,
  selectRequirement,
} from "../src/index.js";

test("keccak256 matches the empty and abc vectors", () => {
  assert.equal(keccak256Hex(Buffer.alloc(0)), "c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470");
  assert.equal(keccak256Hex(Buffer.from("abc")), "4e03657aea45a94fc7d47ba826c8d667c0d1e6e33a64a036ec44f58fa12d6c45");
});

test("policyPayCall is a zero-deposit pay on the wallet", () => {
  const call = policyPayCall({
    wallet: "wallet.testnet",
    token: "wrap.testnet",
    receiverId: "payee.testnet",
    amount: "1000",
    memo: "job-1",
  });
  assert.equal(call.receiverId, "wallet.testnet");
  assert.equal(call.methodName, "pay");
  assert.equal(call.deposit, "0");
  assert.deepEqual(call.args, {
    token: "wrap.testnet",
    receiver_id: "payee.testnet",
    amount: "1000",
    memo: "job-1",
  });
  assert.throws(() => policyPayCall({ wallet: "w", token: "t", receiverId: "p", amount: "0" }));
});

test("the payer returns an x402 proof from an injected signer", async () => {
  const payer = createPolicyPayer({
    wallet: "wallet.testnet",
    signerId: "agent.testnet",
    sign: async (call) => {
      assert.equal(call.args.receiver_id, "gateway.testnet");
      assert.equal(call.args.memo, "memo-9");
      return "txhash";
    },
  });
  const proof = await payer({
    asset: "token.testnet",
    payTo: "gateway.testnet",
    amount: "5",
    extra: { memo: "memo-9" },
  });
  assert.deepEqual(proof, { tx_hash: "txhash", signer_id: "agent.testnet" });
});

test("payPerCall retries a 402 with the payment header", async () => {
  const requirement = {
    scheme: "exact",
    network: "near:testnet",
    amount: "5",
    asset: "token.testnet",
    payTo: "gateway.testnet",
    extra: { assetTransferMethod: "near-tx-proof", paymentFlow: "upfront", memo: "memo-9" },
  };
  const calls = [];
  const fetchImpl = async (_url, init) => {
    calls.push(init.headers["payment-signature"] || null);
    if (calls.length === 1) {
      return {
        status: 402,
        headers: { get: (name) => (name.toLowerCase() === "payment-required" ? encodeHeader({ x402Version: 2, accepts: [requirement] }) : null) },
      };
    }
    return { status: 200, headers: { get: () => null }, body: { verdict: "supported" } };
  };
  const result = await payPerCall({
    fetchImpl,
    url: "http://api.local/v2/scan",
    body: { finding: 1 },
    payer: async () => ({ tx_hash: "abc", signer_id: "agent.testnet" }),
  });
  assert.equal(result.paid, true);
  assert.equal(result.response.status, 200);
  const payload = decodeHeader(calls[1]);
  assert.equal(payload.payload.tx_hash, "abc");
  assert.equal(payload.payload.intent_id, "memo-9");
  assert.equal(selectRequirement({ x402Version: 2, accepts: [requirement] }).payTo, "gateway.testnet");
  assert.equal(buildPaymentPayload(requirement, { tx_hash: "abc", signer_id: "agent.testnet" }).payload.signer_id, "agent.testnet");
});

test("the NEAR AI tool can only build a wallet pay", async () => {
  const tool = nearAiPaymentTool({
    wallet: "wallet.testnet",
    token: "wrap.testnet",
    sign: async (call) => {
      assert.equal(call.methodName, "pay");
      assert.equal(call.deposit, "0");
      return "signed";
    },
  });
  assert.equal(tool.function.name, "triagepay_pay");
  const result = await tool.execute({ receiver_id: "payee.testnet", amount: "3", memo: "m" });
  assert.equal(result.tx_hash, "signed");
  assert.equal(result.call.args.token, "wrap.testnet");
});

test("erc20 calldata uses the transfer selector and the sign request is not sent", () => {
  const data = erc20TransferCalldata("0x" + "11".repeat(20), 1n);
  assert.match(data, /^0xa9059cbb/);
  assert.equal(data.length, 2 + 8 + 64 + 64);
  const request = ecdsaSignRequest({
    payloadHex: "ab".repeat(32),
  });
  assert.equal(request.signer, "v1.signer-prod.testnet");
  assert.equal(request.depositYocto, "1");
  assert.equal(request.args.request.payload_v2.Ecdsa, "ab".repeat(32));
  assert.equal(request.args.request.path, "base-sepolia-1");
  assert.match(request.note, /Nothing is submitted/);
  assert.match(BASE_SEPOLIA_USDC, /^0x[0-9a-fA-F]{40}$/);
  assert.throws(() => ecdsaSignRequest({ payloadHex: "abcd" }));
});

test("an amount that is not a bigint or a decimal digit string is refused", () => {
  const amountOf = (amount) => policyPayCall({ wallet: "w", token: "t", receiverId: "p", amount }).args.amount;
  assert.equal(amountOf(100000000000000000001n), "100000000000000000001");
  assert.equal(amountOf("100000000000000000001"), "100000000000000000001");
  const roundedByJson = JSON.parse("100000000000000000001");
  for (const amount of [roundedByJson, 1e21, 5, true, ["5"], "0x10", " 7 ", "", null, undefined]) {
    assert.throws(() => amountOf(amount), /digit string/, String(amount));
  }
});

test("the NEAR AI tool refuses a JSON number instead of paying a rounded amount", async () => {
  let signed = 0;
  const tool = nearAiPaymentTool({ wallet: "w", token: "t", sign: async () => { signed += 1; return "h"; } });
  await assert.rejects(tool.execute(JSON.parse('{"receiver_id":"p","amount":100000000000000000001}')), /digit string/);
  assert.equal(signed, 0);
});

function requirementFor(overrides = {}) {
  return {
    scheme: "exact",
    network: "near:testnet",
    amount: "250000",
    asset: "usdc.testnet",
    payTo: "gateway.testnet",
    extra: { assetTransferMethod: "near-tx-proof", paymentFlow: "upfront", memo: "memo-9" },
    ...overrides,
  };
}

function countingPayer(options = {}) {
  const signed = [];
  const payer = createPolicyPayer({
    wallet: "wallet.testnet",
    signerId: "agent.testnet",
    sign: async (call) => { signed.push(call); return "h"; },
    ...options,
  });
  return { payer, signed };
}

test("a payer pinned to one token never pays a requirement priced in another", async () => {
  const { payer, signed } = countingPayer({ token: "wrap.testnet" });
  await assert.rejects(payer(requirementFor()), /priced in usdc\.testnet/);
  assert.equal(signed.length, 0);
  await payer(requirementFor({ asset: "wrap.testnet" }));
  assert.equal(signed[0].args.token, "wrap.testnet");
});

test("a requirement memo the wallet cannot carry whole is refused before paying", async () => {
  const { payer, signed } = countingPayer();
  const extra = requirementFor().extra;
  await assert.rejects(payer(requirementFor({ extra: { ...extra, memo: "m".repeat(257) } })), /memo is longer than 256 bytes/);
  assert.equal(signed.length, 0);
  await payer(requirementFor({ extra: { ...extra, memo: "m".repeat(256) } }));
  assert.equal(signed[0].args.memo.length, 256);
});

function serverAnswering(replies) {
  const proofs = [];
  let paidRequests = 0;
  const fetchImpl = async (_url, init) => {
    const proof = init.headers["payment-signature"];
    if (!proof) {
      const required = encodeHeader({ x402Version: 2, accepts: [requirementFor()] });
      return { status: 402, headers: new globalThis.Headers({ "payment-required": required }) };
    }
    proofs.push(proof);
    const reply = replies[Math.min(paidRequests, replies.length - 1)];
    paidRequests += 1;
    return { status: reply.status, headers: new globalThis.Headers(reply.headers || {}) };
  };
  return { fetchImpl, proofs };
}

const PENDING = {
  status: 402,
  headers: { "payment-response": encodeHeader({ success: false, errorReason: "settlement_pending" }), "retry-after": "3" },
};

test("payPerCall retries the same proof while settlement is pending, and pays once", async () => {
  const { payer, signed } = countingPayer();
  const { fetchImpl, proofs } = serverAnswering([PENDING, PENDING, { status: 200 }]);
  const waits = [];
  const result = await payPerCall({ url: "http://api.local", body: {}, payer, fetchImpl, sleep: async (ms) => { waits.push(ms); } });
  assert.equal(result.response.status, 200);
  assert.equal(signed.length, 1);
  assert.equal(proofs.length, 3);
  assert.equal(new Set(proofs).size, 1);
  assert.deepEqual(waits, [3000, 3000]);
});

test("payPerCall stops after maxPendingRetries and does not retry a final refusal", async () => {
  const pending = serverAnswering([PENDING]);
  const stopped = await payPerCall({
    url: "http://api.local", body: {}, payer: countingPayer().payer, fetchImpl: pending.fetchImpl, maxPendingRetries: 2, sleep: async () => {},
  });
  assert.equal(stopped.response.status, 402);
  assert.equal(stopped.proof.tx_hash, "h");
  assert.equal(pending.proofs.length, 3);
  const refusal = { status: 402, headers: { "payment-response": encodeHeader({ success: false, errorReason: "amount_mismatch" }) } };
  const refused = serverAnswering([refusal]);
  await payPerCall({ url: "http://api.local", body: {}, payer: countingPayer().payer, fetchImpl: refused.fetchImpl, sleep: async () => {} });
  assert.equal(refused.proofs.length, 1);
});
