// Pure construction of the payment transaction for a requirement (no
// network, no keys), so the exact call a payer signs can be tested.

import type { Requirement } from "./x402.ts";

export const TGAS = 1_000_000_000_000n;

export const DEFAULT_RPC: Record<string, string> = {
  "near:mainnet": "https://free.rpc.fastnear.com",
  "near:testnet": "https://test.rpc.fastnear.com",
};

export type Mode = "direct" | "wallet";

export type PlannedCall = {
  receiverId: string;
  methodName: string;
  args: Record<string, unknown>;
  gas: bigint;
  deposit: bigint;
};

export function planPayment(requirement: Requirement, mode: Mode, wallet?: string): PlannedCall {
  const memo = requirement.extra?.memo;
  if (!memo) throw new Error("the requirement carries no extra.memo");
  if (!/^[0-9]+$/.test(requirement.amount)) throw new Error("the requirement amount is not an atomic integer string");
  if (requirement.extra?.assetTransferMethod !== "near-tx-proof") throw new Error("not a near-tx-proof requirement");
  if (mode === "direct") {
    return {
      receiverId: requirement.asset,
      methodName: "ft_transfer",
      args: { receiver_id: requirement.payTo, amount: requirement.amount, memo },
      gas: 30n * TGAS,
      deposit: 1n,
    };
  }
  if (!wallet) throw new Error("wallet mode needs the policy wallet account id");
  return {
    receiverId: wallet,
    methodName: "pay",
    args: { token: requirement.asset, receiver_id: requirement.payTo, amount: requirement.amount, memo },
    gas: 100n * TGAS,
    deposit: 0n,
  };
}

export function assertNetworkAllowed(network: string, allowMainnet: boolean): void {
  if (network === "near:mainnet" && !allowMainnet) {
    throw new Error("refusing a mainnet payment without --allow-mainnet (mainnet writes need an approved plan)");
  }
  if (!(network in DEFAULT_RPC)) throw new Error(`unsupported network ${network}`);
}
