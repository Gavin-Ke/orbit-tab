//! OrbitTab — prepaid spending tabs with on-chain guardrails for AI agents.
//!
//! A funder (a human, a company, or another agent) opens a *tab*: it deposits
//! funds into this contract and authorizes one agent key to spend them, but
//! only within hard limits enforced by the contract itself:
//!
//! * a single allowlisted payee (e.g. one API provider),
//! * a per-call cap and a rolling daily cap,
//! * an expiry ledger after which spending stops,
//! * instant revocation by the funder, refunding whatever is left.
//!
//! The agent never holds the money. If the agent key leaks, the worst case is
//! bounded by the caps; if the agent goes rogue, the funder revokes and the
//! remainder comes back. Every action emits an event, so spend is auditable
//! on-chain — the accounting trail agent payments (x402 / MPP style) need.

#![no_std]

use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, symbol_short, token, Address, Env,
};

/// Ledgers per day at Stellar's ~5s close time. Used for the rolling cap.
pub const LEDGERS_PER_DAY: u32 = 17_280;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    TabNotFound = 1,
    TabClosed = 2,
    TabExpired = 3,
    NotAgent = 4,
    NotFunder = 5,
    InvalidAmount = 6,
    InvalidCaps = 7,
    PerCallCapExceeded = 8,
    DailyCapExceeded = 9,
    InsufficientTabBalance = 10,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tab {
    pub funder: Address,
    pub agent: Address,
    pub payee: Address,
    /// Remaining prepaid balance held by the contract for this tab.
    pub balance: i128,
    /// Total ever deposited (for reporting / audits).
    pub deposited: i128,
    /// Total ever paid out to the payee.
    pub spent: i128,
    pub per_call_cap: i128,
    pub daily_cap: i128,
    /// Start ledger of the current daily window.
    pub window_start: u32,
    /// Amount spent inside the current daily window.
    pub window_spent: i128,
    /// Spending stops once the ledger sequence reaches this value.
    pub expiry_ledger: u32,
    pub open: bool,
}

#[contracttype]
enum DataKey {
    Token,
    Counter,
    Tab(u64),
}

#[contract]
pub struct AgentTab;

#[contractimpl]
impl AgentTab {
    /// `token` is the Stellar Asset Contract the tabs are denominated in
    /// (native XLM SAC on testnet for the demo deployment).
    pub fn __constructor(env: Env, token: Address) {
        env.storage().instance().set(&DataKey::Token, &token);
        env.storage().instance().set(&DataKey::Counter, &0u64);
    }

    /// Open a tab and fund it. Returns the new tab id.
    ///
    /// The funder authorizes the deposit transfer; the agent and payee need
    /// no signature and never custody the funds.
    pub fn open_tab(
        env: Env,
        funder: Address,
        agent: Address,
        payee: Address,
        deposit: i128,
        per_call_cap: i128,
        daily_cap: i128,
        expiry_ledger: u32,
    ) -> Result<u64, Error> {
        funder.require_auth();
        if deposit <= 0 {
            return Err(Error::InvalidAmount);
        }
        if per_call_cap <= 0 || daily_cap < per_call_cap {
            return Err(Error::InvalidCaps);
        }
        if expiry_ledger <= env.ledger().sequence() {
            return Err(Error::TabExpired);
        }

        token::Client::new(&env, &Self::token(&env)).transfer(
            &funder,
            &env.current_contract_address(),
            &deposit,
        );

        let id: u64 = env
            .storage()
            .instance()
            .get(&DataKey::Counter)
            .unwrap_or(0)
            + 1;
        env.storage().instance().set(&DataKey::Counter, &id);

        let tab = Tab {
            funder: funder.clone(),
            agent: agent.clone(),
            payee: payee.clone(),
            balance: deposit,
            deposited: deposit,
            spent: 0,
            per_call_cap,
            daily_cap,
            window_start: env.ledger().sequence(),
            window_spent: 0,
            expiry_ledger,
            open: true,
        };
        Self::save(&env, id, &tab);

        env.events().publish(
            (symbol_short!("tab_open"), id),
            (funder, agent, payee, deposit),
        );
        Ok(id)
    }

    /// The agent pays the tab's payee. This is the only way money leaves a
    /// tab other than a funder revocation, and every guardrail is checked
    /// here, on-chain, on every call.
    pub fn pay(env: Env, agent: Address, tab_id: u64, amount: i128) -> Result<i128, Error> {
        agent.require_auth();
        let mut tab = Self::load(&env, tab_id)?;
        if !tab.open {
            return Err(Error::TabClosed);
        }
        if agent != tab.agent {
            return Err(Error::NotAgent);
        }
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        if amount > tab.per_call_cap {
            return Err(Error::PerCallCapExceeded);
        }
        let now = env.ledger().sequence();
        if now >= tab.expiry_ledger {
            return Err(Error::TabExpired);
        }
        // Roll the daily window forward if a full day has passed.
        if now >= tab.window_start.saturating_add(LEDGERS_PER_DAY) {
            tab.window_start = now;
            tab.window_spent = 0;
        }
        if tab.window_spent + amount > tab.daily_cap {
            return Err(Error::DailyCapExceeded);
        }
        if amount > tab.balance {
            return Err(Error::InsufficientTabBalance);
        }

        tab.balance -= amount;
        tab.spent += amount;
        tab.window_spent += amount;
        Self::save(&env, tab_id, &tab);

        token::Client::new(&env, &Self::token(&env)).transfer(
            &env.current_contract_address(),
            &tab.payee,
            &amount,
        );

        env.events().publish(
            (symbol_short!("tab_pay"), tab_id),
            (agent, tab.payee.clone(), amount, tab.balance),
        );
        Ok(tab.balance)
    }

    /// Add funds to an open tab. Only the funder can top up.
    pub fn top_up(env: Env, funder: Address, tab_id: u64, amount: i128) -> Result<i128, Error> {
        funder.require_auth();
        let mut tab = Self::load(&env, tab_id)?;
        if !tab.open {
            return Err(Error::TabClosed);
        }
        if funder != tab.funder {
            return Err(Error::NotFunder);
        }
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        token::Client::new(&env, &Self::token(&env)).transfer(
            &funder,
            &env.current_contract_address(),
            &amount,
        );
        tab.balance += amount;
        tab.deposited += amount;
        Self::save(&env, tab_id, &tab);
        env.events()
            .publish((symbol_short!("tab_top"), tab_id), (funder, amount));
        Ok(tab.balance)
    }

    /// Close a tab and refund the unspent remainder to the funder.
    /// Works whether or not the tab has expired — the funder can always exit.
    pub fn revoke(env: Env, funder: Address, tab_id: u64) -> Result<i128, Error> {
        funder.require_auth();
        let mut tab = Self::load(&env, tab_id)?;
        if !tab.open {
            return Err(Error::TabClosed);
        }
        if funder != tab.funder {
            return Err(Error::NotFunder);
        }
        let refund = tab.balance;
        tab.balance = 0;
        tab.open = false;
        Self::save(&env, tab_id, &tab);
        if refund > 0 {
            token::Client::new(&env, &Self::token(&env)).transfer(
                &env.current_contract_address(),
                &tab.funder,
                &refund,
            );
        }
        env.events()
            .publish((symbol_short!("tab_shut"), tab_id), (funder, refund));
        Ok(refund)
    }

    pub fn get_tab(env: Env, tab_id: u64) -> Result<Tab, Error> {
        Self::load(&env, tab_id)
    }

    pub fn tab_count(env: Env) -> u64 {
        env.storage()
            .instance()
            .get(&DataKey::Counter)
            .unwrap_or(0)
    }

    pub fn token_id(env: Env) -> Address {
        Self::token(&env)
    }

    fn token(env: &Env) -> Address {
        env.storage().instance().get(&DataKey::Token).unwrap()
    }

    fn load(env: &Env, tab_id: u64) -> Result<Tab, Error> {
        env.storage()
            .persistent()
            .get(&DataKey::Tab(tab_id))
            .ok_or(Error::TabNotFound)
    }

    fn save(env: &Env, tab_id: u64, tab: &Tab) {
        let key = DataKey::Tab(tab_id);
        env.storage().persistent().set(&key, tab);
        // Keep tab state alive well past any sane tab lifetime.
        env.storage()
            .persistent()
            .extend_ttl(&key, 100_000, 200_000);
    }
}

#[cfg(test)]
mod test;
