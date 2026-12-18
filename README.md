# OrbitTab

**Prepaid spending tabs with on-chain guardrails for AI agents, on Stellar.**

2026 is the year agents got wallets on Stellar — x402 and MPP payments are
live, and agents can now pay for APIs, data, and each other's work. The open
question is control: how do you let an agent spend without handing it a key
to the whole treasury?

OrbitTab's answer is the oldest idea in commerce, enforced by a Soroban
contract: **run a tab.**

A funder (a human, a company, or another agent) deposits funds into the
contract and authorizes one agent key to spend them — but only within hard
limits the contract checks on every single payment:

- **One allowlisted payee** per tab (e.g. a single API provider)
- **Per-call cap** — no single payment can exceed it
- **Rolling daily cap** — total spend per ~24h window is bounded
- **Expiry ledger** — spending stops automatically
- **Instant revocation** — the funder closes the tab and is refunded the
  unspent remainder, any time, even after expiry
- **Top-ups** by the funder only

The agent never custodies the money. A leaked or rogue agent key can lose at
most one day's cap, to one known payee — and every open, payment, top-up,
and revocation emits an on-chain event, so agent spend comes with a built-in
audit trail.

## How it works

```
Funder ──open_tab(deposit, caps, expiry)──▶ ┌─────────────┐
                                            │  OrbitTab   │ holds the funds
Agent  ──pay(amount ≤ caps)───────────────▶ │  contract   │──▶ Payee
Funder ──top_up / revoke(refund)──────────▶ └─────────────┘
```

| Function | Who | What |
|---|---|---|
| `open_tab(funder, agent, payee, deposit, per_call_cap, daily_cap, expiry_ledger)` | funder | Create and fund a tab, returns tab id |
| `pay(agent, tab_id, amount)` | agent | Pay the tab's payee if every guardrail passes |
| `top_up(funder, tab_id, amount)` | funder | Add funds to an open tab |
| `revoke(funder, tab_id)` | funder | Close the tab, refund the remainder |
| `get_tab(tab_id)` / `tab_count()` / `token_id()` | anyone | Read state |

Tabs are denominated in whatever Stellar Asset Contract the contract was
deployed with — native XLM in the testnet deployment below; a stablecoin SAC
(USDC etc.) works unchanged for production agent payments.

## Testnet deployment (verifiable)

- **Contract:** `CDOR6NJSXFIWDE34XQQ4256U2CVDKO3JJYIUKWCZCKNGNS4IWEDQTBQK`
- **Token:** native XLM SAC `CDLZFC3SYJYDZT7K67VZ75HPJVIEUVNIXF47ZG2FB2RMQQVU2HHGCYSC`
- **Deploy tx:** `9988534eb1510a0321fccc125b9b515ef4c453db0548d8c0dbbf740991faa43f`
- Full record: [`deployments/testnet.json`](deployments/testnet.json)

A complete lifecycle already ran against this deployment (2026-12-18):

| Step | Result | Tx |
|---|---|---|
| `open_tab` | tab 1, 100 XLM deposit, caps 10 / 25 XLM | `3cf1fbc761a2e98cbe8d6cce1949da0694ef9c7e2e8e4b807fe6f8686da0dddf` |
| `pay` 5 XLM | paid, 95 XLM left | `bb2ed672e6e77a120d7a777a505d3c7441a1e75014b21273cc953fc0cff0a38f` |
| `pay` 20 XLM | **rejected on-chain** — per-call cap (contract error #8) | — (simulation) |
| `revoke` | funder refunded 95 XLM | `e4689ad9c18c0d9a4fac85047cad897488aa76e9ac636521757529afae595cf7` |

Verify any hash at <https://stellar.expert/explorer/testnet>.

## How to run

Prerequisites: Rust (stable) + `wasm32v1-none` target, Node 20+.

```bash
# 1. Contract tests (7 tests: caps, window rollover, expiry, auth, refunds)
cargo test

# 2. Build the contract wasm
rustup target add wasm32v1-none
cargo build --target wasm32v1-none --release -p agent-tab
# (or: stellar contract build)

# 3. End-to-end demo against the deployed testnet contract.
#    Generates throwaway funder/agent/payee accounts, funds them from
#    friendbot, and walks open -> pay -> rejected overspend -> revoke.
cd demo && npm install && npm run demo

# Optional: deploy your own instance to testnet
node deploy.mjs
```

No secrets or environment variables are required for the demo; it uses
friendbot-funded throwaway testnet accounts. `CONTRACT_ID` can override the
contract the demo talks to, and `DEPLOYER_SECRET` can pin the deployer for
`deploy.mjs` (testnet only).

## Project layout

```
contracts/agent-tab/   Soroban contract (Rust, soroban-sdk 30) + unit tests
demo/demo.mjs          End-to-end testnet demo (Node, @stellar/stellar-sdk)
demo/deploy.mjs        Deploy a fresh instance to testnet
deployments/           Recorded testnet deployment (contract id, tx hashes)
```

## Status & honest limitations

Built during Stellar Hacks: Full Orbit (Dec 2026). Working today: the full
tab lifecycle above, enforced caps/expiry/revocation, events, unit tests,
testnet deployment, and the scripted demo. Not built yet: a web UI / wallet
integration, multi-payee tabs, and stablecoin-denominated deployment (the
contract already supports any SAC; only the demo uses native XLM). The daily
window approximates 24h as 17,280 ledgers (~5s close time).

## License

MIT
