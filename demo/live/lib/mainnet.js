import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { DemoError } from "./http.js";

const PROOFS_PATH = join(dirname(fileURLToPath(import.meta.url)), "..", "mainnet-proofs.json");

export const MAINNET_PAID_AMOUNT = "1000";

export const MAINNET = {
  network: "mainnet",
  rpcUrl: "https://rpc.mainnet.fastnear.com",
  indexerAccountsBase: "https://api.nearblocks.io/v3/accounts/",
  explorerTxBase: "https://nearblocks.io/txns/",
  explorerAccountBase: "https://nearblocks.io/address/",
  accounts: {
    owner: "hlpok1lad.tg",
    agent: "tp-e2e-agent.hlpok1lad.tg",
    wallet: "e2e044e80.triagepay.hlpok1lad.tg",
    token: "wrap.near",
    payee: "gateway.hlpok1lad.tg",
    injected: "tp-mallory.hlpok1lad.tg",
  },
  policy: {
    decimals: 24,
    payees: ["gateway.hlpok1lad.tg"],
  },
};

export function loadProofFile() {
  const parsed = JSON.parse(readFileSync(PROOFS_PATH, "utf8"));
  const proofs = Array.isArray(parsed.proofs) ? parsed.proofs : [];
  return proofs
    .filter((item) => item && item.href && item.label && !/revok/i.test(item.label))
    .map((item) => ({
      label: String(item.label),
      href: String(item.href),
      memo: item.memo ? String(item.memo) : "",
      amount: item.amount ? String(item.amount) : "",
      kind: item.kind ? String(item.kind) : "",
    }));
}

const KEY_RE = /^ed25519:[1-9A-HJ-NP-Za-km-z]+$/;

export function mainnetAgentKey(env = process.env) {
  const raw = String(env.TRIAGEPAY_MAINNET_AGENT_SECRET_KEY || "").trim();
  if (!raw || !KEY_RE.test(raw)) return null;
  return raw;
}

export function mainnetFinished() {
  return new DemoError("mainnet_finished", "The mainnet run is finished and its wallets are closed. The proof links are the record.", 410);
}

export function mainnetStatus() {
  return {
    signing: false,
    wallet: MAINNET.accounts.wallet,
    agent: MAINNET.accounts.agent,
    payee: MAINNET.accounts.payee,
    injected: MAINNET.accounts.injected,
    paidAmount: MAINNET_PAID_AMOUNT,
    proofs: loadProofFile(),
    remaining: null,
    runs: null,
  };
}

export { scoreboard } from "./scoreboard.js";

// Public mainnet accounts. These are account ids, not a claim that a
// particular transaction has landed. Transaction hashes belong in the
// evidence files.

export const MAINNET_CONTRACTS = {
  network: "mainnet",
  factory: "triagepay.hlpok1lad.tg",
  wallet: "e2e044e80.triagepay.hlpok1lad.tg",
  agent: "tp-e2e-agent.hlpok1lad.tg",
  feeRecipient: "hlpok1lad.tg",
};
