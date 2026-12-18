use super::*;
use soroban_sdk::{testutils::Address as _, testutils::Ledger as _, token, Address, Env};

struct Fixture {
    env: Env,
    client: AgentTabClient<'static>,
    token: token::Client<'static>,
    funder: Address,
    agent: Address,
    payee: Address,
}

fn setup() -> Fixture {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let sac = env.register_stellar_asset_contract_v2(admin);
    let token_id = sac.address();
    let token_admin = token::StellarAssetClient::new(&env, &token_id);
    let token = token::Client::new(&env, &token_id);

    let funder = Address::generate(&env);
    let agent = Address::generate(&env);
    let payee = Address::generate(&env);
    token_admin.mint(&funder, &10_000);

    let contract_id = env.register(AgentTab, (token_id,));
    let client = AgentTabClient::new(&env, &contract_id);
    Fixture {
        env,
        client,
        token,
        funder,
        agent,
        payee,
    }
}

fn open(f: &Fixture) -> u64 {
    // deposit 1000, per-call cap 100, daily cap 250, far-future expiry
    f.client.open_tab(
        &f.funder,
        &f.agent,
        &f.payee,
        &1_000,
        &100,
        &250,
        &(f.env.ledger().sequence() + 100_000),
    )
}

#[test]
fn happy_path_open_pay_topup_revoke() {
    let f = setup();
    let id = open(&f);
    assert_eq!(id, 1);
    assert_eq!(f.token.balance(&f.funder), 9_000);

    let remaining = f.client.pay(&f.agent, &id, &60);
    assert_eq!(remaining, 940);
    assert_eq!(f.token.balance(&f.payee), 60);

    let remaining = f.client.top_up(&f.funder, &id, &500);
    assert_eq!(remaining, 1_440);

    let refund = f.client.revoke(&f.funder, &id);
    assert_eq!(refund, 1_440);
    assert_eq!(f.token.balance(&f.funder), 9_940);
    assert!(!f.client.get_tab(&id).open);
}

#[test]
fn per_call_cap_is_enforced() {
    let f = setup();
    let id = open(&f);
    let err = f.client.try_pay(&f.agent, &id, &101);
    assert_eq!(err, Err(Ok(Error::PerCallCapExceeded)));
}

#[test]
fn daily_cap_is_enforced_and_window_rolls() {
    let f = setup();
    let id = open(&f);
    f.client.pay(&f.agent, &id, &100);
    f.client.pay(&f.agent, &id, &100);
    // 200/250 spent today; another 100 breaks the daily cap.
    let err = f.client.try_pay(&f.agent, &id, &100);
    assert_eq!(err, Err(Ok(Error::DailyCapExceeded)));
    // 50 still fits.
    f.client.pay(&f.agent, &id, &50);
    // Next day the window resets.
    f.env
        .ledger()
        .with_mut(|li| li.sequence_number += LEDGERS_PER_DAY);
    let remaining = f.client.pay(&f.agent, &id, &100);
    assert_eq!(remaining, 650);
}

#[test]
fn only_agent_can_spend_only_funder_can_revoke() {
    let f = setup();
    let id = open(&f);
    let stranger = Address::generate(&f.env);
    assert_eq!(
        f.client.try_pay(&stranger, &id, &10),
        Err(Ok(Error::NotAgent))
    );
    // Even the funder cannot spend from the tab; only the agent can.
    assert_eq!(
        f.client.try_pay(&f.funder, &id, &10),
        Err(Ok(Error::NotAgent))
    );
    assert_eq!(
        f.client.try_revoke(&stranger, &id),
        Err(Ok(Error::NotFunder))
    );
    assert_eq!(
        f.client.try_top_up(&stranger, &id, &10),
        Err(Ok(Error::NotFunder))
    );
}

#[test]
fn expiry_stops_spending_but_not_refund() {
    let f = setup();
    let expiry = f.env.ledger().sequence() + 10;
    let id = f.client.open_tab(&f.funder, &f.agent, &f.payee, &300, &100, &250, &expiry);
    f.env.ledger().with_mut(|li| li.sequence_number = expiry);
    assert_eq!(
        f.client.try_pay(&f.agent, &id, &10),
        Err(Ok(Error::TabExpired))
    );
    let refund = f.client.revoke(&f.funder, &id);
    assert_eq!(refund, 300);
}

#[test]
fn cannot_overspend_balance_or_reuse_closed_tab() {
    let f = setup();
    let id = f.client.open_tab(
        &f.funder,
        &f.agent,
        &f.payee,
        &120,
        &100,
        &1_000,
        &(f.env.ledger().sequence() + 100_000),
    );
    f.client.pay(&f.agent, &id, &100);
    assert_eq!(
        f.client.try_pay(&f.agent, &id, &21),
        Err(Ok(Error::InsufficientTabBalance))
    );
    f.client.revoke(&f.funder, &id);
    assert_eq!(
        f.client.try_pay(&f.agent, &id, &1),
        Err(Ok(Error::TabClosed))
    );
    assert_eq!(
        f.client.try_revoke(&f.funder, &id),
        Err(Ok(Error::TabClosed))
    );
}

#[test]
fn invalid_inputs_rejected() {
    let f = setup();
    let expiry = f.env.ledger().sequence() + 100_000;
    // zero deposit
    assert_eq!(
        f.client
            .try_open_tab(&f.funder, &f.agent, &f.payee, &0, &100, &250, &expiry),
        Err(Ok(Error::InvalidAmount))
    );
    // daily cap below per-call cap
    assert_eq!(
        f.client
            .try_open_tab(&f.funder, &f.agent, &f.payee, &100, &200, &100, &expiry),
        Err(Ok(Error::InvalidCaps))
    );
    // unknown tab
    assert_eq!(f.client.try_get_tab(&999), Err(Ok(Error::TabNotFound)));
}
