// Deploy OrbitTab to Stellar testnet and record the deployment.
//
// Usage: node deploy.mjs [path-to-agent_tab.wasm]
// Uses DEPLOYER_SECRET if set, otherwise generates a throwaway testnet
// account and funds it from friendbot. Never use a mainnet secret here.

import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { createHash, randomBytes } from "node:crypto";
import {
  Keypair,
  TransactionBuilder,
  Networks,
  BASE_FEE,
  rpc,
  Operation,
  Address,
} from "@stellar/stellar-sdk";

const RPC_URL = process.env.RPC_URL ?? "https://soroban-testnet.stellar.org";
// Native XLM Stellar Asset Contract on testnet.
const NATIVE_SAC = "CDLZFC3SYJYDZT7K67VZ75HPJVIEUVNIXF47ZG2FB2RMQQVU2HHGCYSC";
const wasmPath =
  process.argv[2] ?? new URL("../target/wasm32v1-none/release/agent_tab.wasm", import.meta.url).pathname;

const server = new rpc.Server(RPC_URL);
const deployer = process.env.DEPLOYER_SECRET
  ? Keypair.fromSecret(process.env.DEPLOYER_SECRET)
  : Keypair.random();

async function submit(tx, signer) {
  const sim = await server.simulateTransaction(tx);
  if (rpc.Api.isSimulationError(sim)) throw new Error(`simulation: ${sim.error}`);
  const prepared = rpc.assembleTransaction(tx, sim).build();
  prepared.sign(signer);
  const sent = await server.sendTransaction(prepared);
  if (sent.status === "ERROR") throw new Error(`send: ${JSON.stringify(sent.errorResult)}`);
  let result = await server.getTransaction(sent.hash);
  while (result.status === "NOT_FOUND") {
    await new Promise((r) => setTimeout(r, 2000));
    result = await server.getTransaction(sent.hash);
  }
  if (result.status !== "SUCCESS") throw new Error(`tx ${sent.hash}: ${result.status}`);
  return { hash: sent.hash, result };
}

async function buildTx(op) {
  const account = await server.getAccount(deployer.publicKey());
  return new TransactionBuilder(account, {
    fee: BASE_FEE,
    networkPassphrase: Networks.TESTNET,
  })
    .addOperation(op)
    .setTimeout(180)
    .build();
}

async function main() {
  console.log("deployer:", deployer.publicKey());
  if (!process.env.DEPLOYER_SECRET) {
    const res = await fetch(`https://friendbot.stellar.org?addr=${deployer.publicKey()}`);
    if (!res.ok) throw new Error(`friendbot: ${res.status}`);
    console.log("friendbot funded deployer");
  }

  const wasm = readFileSync(wasmPath);
  const wasmHash = createHash("sha256").update(wasm).digest();
  const upload = await submit(
    await buildTx(Operation.uploadContractWasm({ wasm })),
    deployer,
  );
  console.log("wasm uploaded, tx:", upload.hash);

  const salt = randomBytes(32);
  const create = await submit(
    await buildTx(
      Operation.createCustomContract({
        address: new Address(deployer.publicKey()),
        wasmHash,
        salt,
        constructorArgs: [new Address(NATIVE_SAC).toScVal()],
      }),
    ),
    deployer,
  );
  const contractId = Address.fromScVal(create.result.returnValue).toString();
  console.log("contract id:", contractId);
  console.log("deploy tx  :", create.hash);

  const record = {
    network: "testnet",
    contract_id: contractId,
    token_id: NATIVE_SAC,
    token: "native XLM (Stellar Asset Contract)",
    deployer: deployer.publicKey(),
    wasm_sha256: wasmHash.toString("hex"),
    upload_tx: upload.hash,
    deploy_tx: create.hash,
    deployed_at: new Date().toISOString(),
  };
  mkdirSync(new URL("../deployments", import.meta.url), { recursive: true });
  writeFileSync(
    new URL("../deployments/testnet.json", import.meta.url),
    JSON.stringify(record, null, 2) + "\n",
  );
  console.log("wrote deployments/testnet.json");
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
