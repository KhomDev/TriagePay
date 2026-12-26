// The one call an agent is allowed to make: pay() on the policy wallet,
// with no deposit. The wallet enforces the allowlist and the limits.

const GAS = "50000000000000";
const MEMO_BYTES = 256;

export function clipMemo(memo) {
  if (memo == null) return null;
  const text = String(memo);
  const bytes = Buffer.from(text, "utf8");
  if (bytes.length <= MEMO_BYTES) return text;
  let end = MEMO_BYTES;
  while (end > 0 && (bytes[end] & 0xc0) === 0x80) end -= 1;
  return bytes.subarray(0, end).toString("utf8");
}

function atomicUnits(amount) {
  if (typeof amount === "bigint") return amount;
  if (typeof amount === "string" && /^[0-9]+$/.test(amount)) return BigInt(amount);
  throw new Error("amount must be a bigint or a decimal digit string in atomic units");
}

export function policyPayCall({ wallet, token, receiverId, amount, memo }) {
  if (!wallet || !token || !receiverId) {
    throw new Error("wallet, token, and receiverId are required");
  }
  const units = atomicUnits(amount);
  if (units <= 0n) throw new Error("amount must be positive");
  const note = clipMemo(memo);
  return {
    receiverId: wallet,
    methodName: "pay",
    args: {
      token,
      receiver_id: receiverId,
      amount: units.toString(),
      memo: note,
    },
    gas: GAS,
    deposit: "0",
  };
}

export function createPolicyPayer({ wallet, token, signerId, sign }) {
  if (!signerId) throw new Error("signerId is required");
  if (typeof sign !== "function") throw new Error("sign(call) must return a transaction hash");
  return async function pay(requirement) {
    if (token && token !== requirement.asset) {
      throw new Error(`this payer holds ${token}, but the requirement is priced in ${requirement.asset}`);
    }
    const memo = requirement.extra && requirement.extra.memo;
    if (clipMemo(memo) !== (memo ?? null)) {
      throw new Error(`the requirement memo is longer than ${MEMO_BYTES} bytes, so the server could not match the payment`);
    }
    const call = policyPayCall({
      wallet,
      token: requirement.asset,
      receiverId: requirement.payTo,
      amount: requirement.amount,
      memo,
    });
    const txHash = await sign(call);
    if (!txHash) throw new Error("sign did not return a transaction hash");
    return { tx_hash: String(txHash), signer_id: signerId };
  };
}
