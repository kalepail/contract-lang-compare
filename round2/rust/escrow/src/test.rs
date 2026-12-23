use super::*;
use soroban_sdk::testutils::storage::{Instance as _, Persistent as _};
use soroban_sdk::testutils::{Address as _, Events as _, Ledger as _, MockAuth, MockAuthInvoke};
use soroban_sdk::token::StellarAssetClient;
use soroban_sdk::{vec, Event as _, IntoVal, Val, Vec};

extern crate std;

const NOW: u64 = 1_000;
const DEADLINE: u64 = 2_000;

struct Setup<'a> {
    env: Env,
    escrow: EscrowContractClient<'a>,
    token: TokenClient<'a>,
    buyer: Address,
    seller: Address,
    arbiter: Address,
}

/// Runs the native contract, or the built wasm file when `WASM` is set.
fn setup() -> Setup<'static> {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(NOW);
    let token = env.register_stellar_asset_contract_v2(Address::generate(&env)).address();
    let (buyer, seller, arbiter) =
        (Address::generate(&env), Address::generate(&env), Address::generate(&env));
    let args = (token.clone(), arbiter.clone());
    let id = if std::env::var("WASM").is_ok() {
        let wasm = std::fs::read("../build/escrow.wasm").unwrap();
        env.register(wasm.as_slice(), args)
    } else {
        env.register(EscrowContract, args)
    };
    StellarAssetClient::new(&env, &token).mint(&buyer, &1_000);
    let escrow = EscrowContractClient::new(&env, &id);
    Setup { token: TokenClient::new(&env, &token), escrow, buyer, seller, arbiter, env }
}

impl Setup<'_> {
    fn open(&self, amount: i128) -> u64 {
        self.escrow.open(&self.buyer, &self.seller, &amount, &DEADLINE)
    }

    /// Balances of the buyer, the seller and the contract.
    fn balances(&self) -> (i128, i128, i128) {
        let of = |who| self.token.balance(who);
        (of(&self.buyer), of(&self.seller), of(&self.escrow.address))
    }

    /// Whether the call works when only `signer` signs exactly this call.
    fn works_signed_by(&self, signer: &Address, name: &str, args: Vec<Val>) -> bool {
        let invoke =
            MockAuthInvoke { contract: &self.escrow.address, fn_name: name, args: args.clone(), sub_invokes: &[] };
        self.env.mock_auths(&[MockAuth { address: signer, invoke: &invoke }]);
        self.env
            .try_invoke_contract::<(), Error>(&self.escrow.address, &Symbol::new(&self.env, name), args)
            .is_ok()
    }
}

#[test]
fn open_takes_the_money_and_records_the_escrow() {
    let s = setup();
    assert_eq!(s.open(300), 0);
    assert_eq!(
        s.env.events().all().filter_by_contract(&s.escrow.address),
        [Open { id: 0, amount: 300 }.to_xdr(&s.env, &s.escrow.address)]
    );
    assert_eq!(s.balances(), (700, 0, 300));
    assert_eq!(
        s.escrow.get(&0),
        Escrow {
            amount: 300,
            buyer: s.buyer.clone(),
            deadline: DEADLINE,
            seller: s.seller.clone(),
            state: 0
        }
    );
    assert_eq!(s.open(1), 1);
    assert_eq!(s.open(1), 2);
}

#[test]
fn events_have_the_specified_shape() {
    let s = setup();
    s.open(300);
    let topics: Vec<Val> = (symbol_short!("open"), 0u64).into_val(&s.env);
    let event = (s.escrow.address.clone(), topics, 300i128.into_val(&s.env));
    assert_eq!(s.env.events().all().filter_by_contract(&s.escrow.address), vec![&s.env, event]);
}

#[test]
fn release_pays_the_seller_before_or_after_the_deadline() {
    let s = setup();
    s.open(300);
    s.open(50);
    s.escrow.release(&0);
    assert_eq!(
        s.env.events().all().filter_by_contract(&s.escrow.address),
        [Release { id: 0, amount: 300 }.to_xdr(&s.env, &s.escrow.address)]
    );
    assert_eq!(s.balances(), (650, 300, 50));
    assert_eq!((s.escrow.get(&0).state, s.escrow.get(&1).state), (1, 0));
    s.env.ledger().set_timestamp(DEADLINE + 1);
    s.escrow.release(&1);
    assert_eq!(s.balances(), (650, 350, 0));
}

#[test]
fn refund_needs_the_deadline_but_no_signature() {
    let s = setup();
    s.open(300);
    s.env.set_auths(&[]);
    s.env.ledger().set_timestamp(DEADLINE - 1);
    assert_eq!(s.escrow.try_refund(&0), Err(Ok(Error::TooEarly)));
    assert_eq!((s.balances(), s.escrow.get(&0).state), ((700, 0, 300), 0));
    s.env.ledger().set_timestamp(DEADLINE);
    s.escrow.refund(&0);
    assert_eq!(
        s.env.events().all().filter_by_contract(&s.escrow.address),
        [Refund { id: 0, amount: 300 }.to_xdr(&s.env, &s.escrow.address)]
    );
    assert_eq!((s.balances(), s.escrow.get(&0).state), ((1_000, 0, 0), 2));
}

#[test]
fn resolve_pays_either_side() {
    let s = setup();
    s.open(300);
    s.open(50);
    s.escrow.resolve(&0, &true);
    assert_eq!(
        s.env.events().all().filter_by_contract(&s.escrow.address),
        [Release { id: 0, amount: 300 }.to_xdr(&s.env, &s.escrow.address)]
    );
    s.escrow.resolve(&1, &false);
    assert_eq!(
        s.env.events().all().filter_by_contract(&s.escrow.address),
        [Refund { id: 1, amount: 50 }.to_xdr(&s.env, &s.escrow.address)]
    );
    assert_eq!(s.balances(), (700, 300, 0));
    assert_eq!((s.escrow.get(&0).state, s.escrow.get(&1).state), (1, 2));
}

#[test]
fn an_escrow_pays_out_once() {
    let s = setup();
    s.open(300);
    s.open(300); // money in the contract that a second payout could steal
    s.escrow.release(&0);
    s.env.ledger().set_timestamp(DEADLINE);
    assert_eq!(s.escrow.try_release(&0), Err(Ok(Error::NotOpen)));
    assert_eq!(s.escrow.try_refund(&0), Err(Ok(Error::NotOpen)));
    assert_eq!(s.escrow.try_resolve(&0, &false), Err(Ok(Error::NotOpen)));
    assert_eq!(s.balances(), (400, 300, 300));
}

#[test]
fn unknown_ids_are_not_found() {
    let s = setup();
    s.open(300);
    for id in [1, u64::MAX] {
        assert_eq!(s.escrow.try_release(&id), Err(Ok(Error::NotFound)));
        assert_eq!(s.escrow.try_refund(&id), Err(Ok(Error::NotFound)));
        assert_eq!(s.escrow.try_resolve(&id, &true), Err(Ok(Error::NotFound)));
        assert_eq!(s.escrow.try_get(&id), Err(Ok(Error::NotFound)));
    }
}

#[test]
fn a_failed_open_changes_nothing() {
    let s = setup();
    let open = |amount: i128, deadline: u64| s.escrow.try_open(&s.buyer, &s.seller, &amount, &deadline);
    assert_eq!(open(0, NOW), Err(Ok(Error::BadAmount)));
    assert_eq!(open(i128::MIN, DEADLINE), Err(Ok(Error::BadAmount)));
    assert_eq!(open(1, NOW), Err(Ok(Error::BadDeadline)));
    assert_eq!(open(1, 0), Err(Ok(Error::BadDeadline)));
    assert!(open(1_001, DEADLINE).is_err()); // more than the buyer has
    assert_eq!(s.balances(), (1_000, 0, 0));
    assert_eq!(open(1, NOW + 1), Ok(Ok(0)));
}

#[test]
fn only_the_named_party_can_act() {
    let s = setup();
    s.open(300);
    let release: Vec<Val> = (0u64,).into_val(&s.env);
    let resolve: Vec<Val> = (0u64, true).into_val(&s.env);
    for wrong in [&s.seller, &s.arbiter] {
        assert!(!s.works_signed_by(wrong, "release", release.clone()));
    }
    for wrong in [&s.seller, &s.buyer] {
        assert!(!s.works_signed_by(wrong, "resolve", resolve.clone()));
    }
    assert_eq!((s.balances(), s.escrow.get(&0).state), ((700, 0, 300), 0));
    assert!(s.works_signed_by(&s.arbiter, "resolve", resolve));
    s.env.mock_all_auths();
    s.open(300);
    assert!(s.works_signed_by(&s.buyer, "release", (1u64,).into_val(&s.env)));

    // Opening moves the buyer's money, so the seller's signature is no use.
    let open: Vec<Val> = (&s.buyer, &s.seller, 1i128, DEADLINE).into_val(&s.env);
    assert!(!s.works_signed_by(&s.seller, "open", open));
}

/// Naming the contract itself as buyer would record an escrow that nobody paid for.
#[test]
fn the_contract_cannot_be_the_buyer() {
    let s = setup();
    s.open(300);
    s.env.set_auths(&[]);
    assert!(s.escrow.try_open(&s.escrow.address, &s.seller, &300, &DEADLINE).is_err());
}

#[test]
fn wrong_argument_types_fail() {
    let s = setup();
    s.open(300);
    let calls: [(&str, Vec<Val>); 6] = [
        ("open", (&s.buyer, &s.seller, 1u32, DEADLINE).into_val(&s.env)),
        ("open", (&s.buyer, &s.seller, 1i128, 2_000i128).into_val(&s.env)),
        ("open", (1u32, &s.seller, 1i128, DEADLINE).into_val(&s.env)),
        ("release", (0u32,).into_val(&s.env)),
        ("resolve", (0u64, 1u32).into_val(&s.env)),
        ("resolve", (0u64, ()).into_val(&s.env)),
    ];
    for (name, args) in calls {
        let name = Symbol::new(&s.env, name);
        assert!(s.env.try_invoke_contract::<Val, Error>(&s.escrow.address, &name, args).is_err());
    }
    assert_eq!((s.balances(), s.escrow.get(&0).state), ((700, 0, 300), 0));
}

#[test]
fn every_write_extends_the_lifetime() {
    let s = setup();
    let ttl = |id: u64| s.env.as_contract(&s.escrow.address, || s.env.storage().persistent().get_ttl(&id));
    let instance_ttl = || s.env.as_contract(&s.escrow.address, || s.env.storage().instance().get_ttl());
    s.open(300);
    assert_eq!((ttl(0), instance_ttl()), (TTL, TTL));
    s.env.ledger().set_sequence_number(1_000);
    s.open(1);
    s.escrow.release(&0);
    assert_eq!((ttl(0), ttl(1), instance_ttl()), (TTL, TTL, TTL));
    // Still payable on the last ledger of its life.
    s.env.ledger().set_sequence_number(1_000 + TTL);
    s.env.ledger().set_timestamp(DEADLINE);
    assert_eq!(s.escrow.get(&1).state, 0);
}

#[test]
#[ignore = "prints costs; run with WASM=1 --nocapture"]
fn costs() {
    let s = setup();
    let report = |name: &str| {
        let r = s.env.cost_estimate().resources();
        std::println!("{name}: {} instructions, {} bytes memory, {} bytes written", r.instructions, r.mem_bytes, r.write_bytes);
    };
    s.open(300);
    s.open(300);
    report("open");
    s.escrow.release(&0);
    report("release");
    s.escrow.resolve(&1, &false);
    report("resolve");
    s.escrow.get(&1);
    report("get");
}
