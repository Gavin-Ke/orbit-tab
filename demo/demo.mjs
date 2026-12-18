// OrbitTab end-to-end demo on Stellar testnet.
//
// Generates three throwaway testnet accounts (funder, agent, payee), funds
// them from friendbot, then walks the full tab lifecycle against the deployed
// contract: open -> agent pays -> oversized payment is rejected on-chain ->
// funder revokes and is refunded. Every transaction hash is printed so the
// run can be verified on a testnet explorer.
//
// Usage:  CONTRACT_ID=C... npm run demo
//         (defaults to the contract id in ../deployments/testnet.json)

import { readFileSync, existsSync } from "node:fs";
import {
  Keypair,
  Contract,
  TransactionBuilder,
  Networks,
  BASE_FEE,
  rpc,
  nativeToScVal,
  scValToNative,
  Address,
} from "@stellar/stellar-sdk";

const RPC_URL = process.env.RPC_URL ?? "https://soroban-testnet.stellar.org";
const FRIENDBOT = "https://friendbot.stellar.org";
const XLM = 10_000_000n; // stroops per XLM

function contractId() {
  if (process.env.CONTRACT_ID) return process.env.CONTRACT_ID;
  const path = new URL("../deployments/testnet.json", import.meta.url);
  if (existsSync(path)) return JSON.parse(readFileSync(path, "utf8")).contract_id;
  throw new Error("Set CONTRACT_ID or provide deployments/testnet.json");
}

const server = new rpc.Server(RPC_URL);
const contract = new Contract(contractId());

async function friendbot(kp) {
  const res = await fetch(`${FRIENDBOT}?addr=${kp.publicKey()}`);
  if (!res.ok) throw new Error(`friendbot failed for ${kp.publicKey()}: ${res.status}`);
}

async function invoke(source, method, args) {
  const account = await server.getAccount(source.publicKey());
  const tx = new TransactionBuilder(account, {
    fee: BASE_FEE,
    networkPassphrase: Networks.TESTNET,
  })
    .addOperation(contract.call(method, ...args))
    .setTimeout(120)
    .build();
  const sim = await server.simulateTransaction(tx);
  if (rpc.Api.isSimulationError(sim)) {
    throw new Error(`simulation failed (${method}): ${sim.error}`);
  }
  const prepared = rpc.assembleTransaction(tx, sim).build();
  prepared.sign(source);
  const sent = await server.sendTransaction(prepared);
  if (sent.status === "ERROR") {
    throw new Error(`send failed (${method}): ${JSON.stringify(sent.errorResult)}`);
  }
  let result = await server.getTransaction(sent.hash);
  while (result.status === "NOT_FOUND") {
    await new Promise((r) => setTimeout(r, 2000));
    result = await server.getTransaction(sent.hash);
  }
  if (result.status !== "SUCCESS") {
    throw new Error(`tx failed (${method}) ${sent.hash}: ${result.status}`);
  }
  return { hash: sent.hash, value: scValToNative(result.returnValue) };
}

const addr = (kp) => new Address(kp.publicKey()).toScVal();
const i128 = (n) => nativeToScVal(n, { type: "i128" });
const u64 = (n) => nativeToScVal(n, { type: "u64" });
const u32 = (n) => nativeToScVal(n, { type: "u32" });

async function main() {
  const funder = Keypair.random();
  const agent = Keypair.random();
  const payee = Keypair.random();
  console.log("contract :", contractId());
  console.log("funder   :", funder.publicKey());
  console.log("agent    :", agent.publicKey());
  console.log("payee    :", payee.publicKey());
  await Promise.all([friendbot(funder), friendbot(agent), friendbot(payee)]);
  console.log("friendbot: all three accounts funded (testnet XLM)\n");

  const latest = await server.getLatestLedger();
  const expiry = latest.sequence + 100_000;

  const opened = await invoke(funder, "open_tab", [
    addr(funder), addr(agent), addr(payee),
    i128(100n * XLM), // deposit 100 XLM
    i128(10n * XLM),  // per-call cap 10 XLM
    i128(25n * XLM),  // daily cap 25 XLM
    u32(expiry),
  ]);
  const tabId = opened.value;
  console.log(`open_tab   tab=${tabId} deposit=100 XLM caps=10/25 tx=${opened.hash}`);

  const paid = await invoke(agent, "pay", [addr(agent), u64(tabId), i128(5n * XLM)]);
  console.log(`pay        agent paid payee 5 XLM, tab left=${Number(paid.value) / 1e7} XLM tx=${paid.hash}`);

  try {
    await invoke(agent, "pay", [addr(agent), u64(tabId), i128(20n * XLM)]);
    console.log("pay 20 XLM UNEXPECTEDLY SUCCEEDED (per-call cap broken!)");
    process.exitCode = 1;
  } catch (e) {
    console.log(`pay 20 XLM correctly rejected on-chain (per-call cap): ${String(e.message).slice(0, 120)}...`);
  }

  const revoked = await invoke(funder, "revoke", [addr(funder), u64(tabId)]);
  console.log(`revoke     funder refunded ${Number(revoked.value) / 1e7} XLM tx=${revoked.hash}`);
  console.log("\nDone. Verify any hash at https://stellar.expert/explorer/testnet");
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
