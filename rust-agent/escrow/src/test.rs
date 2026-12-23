//! Runs the native code by default, or a build: `CONTRACT_WASM=../build/escrow.wasm cargo test`.
extern crate std;
use super::*;
use soroban_sdk::{
    testutils::{
        storage::{Instance as _, Persistent as _},
        Address as _, AuthorizedFunction, AuthorizedInvocation, ContractEvents, Events as _,
        Ledger as _, MockAuth, MockAuthInvoke,
    },
    token::StellarAssetClient,
    vec, IntoVal, Val, Vec,
};

const NOW: u64 = 1_000;
const DEADLINE: u64 = 2_000;

struct World {
    env: Env,
    escrow: EscrowContractClient<'static>,
    token: TokenClient<'static>,
    arbiter: Address,
    buyer: Address,
    seller: Address,
}

/// The buyer starts with 1000 tokens.
fn setup() -> World {
    let env = Env::default();
    env.ledger().set_timestamp(NOW);
    let token = env.register_stellar_asset_contract_v2(Address::generate(&env)).address();
    let [arbiter, buyer, seller] = [0; 3].map(|_| Address::generate(&env));
    env.mock_all_auths();
    StellarAssetClient::new(&env, &token).mint(&buyer, &1000);
    let args = (token.clone(), arbiter.clone());
    let id = match std::env::var("CONTRACT_WASM") {
        Ok(path) => env.register(std::fs::read(path).unwrap().as_slice(), args),
        Err(_) => env.register(EscrowContract, args),
    };
    World {
        escrow: EscrowContractClient::new(&env, &id),
        token: TokenClient::new(&env, &token),
        env,
        arbiter,
        buyer,
        seller,
    }
}

impl World {
    fn open(&self, amount: i128) -> u64 {
        self.escrow.open(&self.buyer, &self.seller, &amount, &DEADLINE)
    }

    fn balances(&self) -> (i128, i128, i128) {
        let of = |who| self.token.balance(who);
        (of(&self.buyer), of(&self.seller), of(&self.escrow.address))
    }

    /// The escrow contract's own events from the last call.
    fn events(&self) -> ContractEvents {
        self.env.events().all().filter_by_contract(&self.escrow.address)
    }

    fn event(&self, name: &str, id: u64, amount: i128) -> Vec<(Address, Vec<Val>, Val)> {
        let env = &self.env;
        let topics = (Symbol::new(env, name), id).into_val(env);
        vec![env, (self.escrow.address.clone(), topics, amount.into_val(env))]
    }

    fn signed_by(&self, who: &Address, name: &'static str, args: impl IntoVal<Env, Vec<Val>>) {
        self.env.mock_auths(&[MockAuth {
            address: who,
            invoke: &MockAuthInvoke {
                contract: &self.escrow.address,
                fn_name: name,
                args: args.into_val(&self.env),
                sub_invokes: &[],
            },
        }]);
    }
}

#[test]
fn open_takes_the_money_and_records_the_escrow() {
    let w = setup();
    assert_eq!(w.open(300), 0);
    // The buyer signs the call and the transfer inside it, and nobody else signs anything.
    let transfer = AuthorizedInvocation {
        function: AuthorizedFunction::Contract((
            w.token.address.clone(),
            symbol_short!("transfer"),
            (&w.buyer, &w.escrow.address, 300i128).into_val(&w.env),
        )),
        sub_invocations: std::vec![],
    };
    let call = AuthorizedInvocation {
        function: AuthorizedFunction::Contract((
            w.escrow.address.clone(),
            symbol_short!("open"),
            (&w.buyer, &w.seller, 300i128, DEADLINE).into_val(&w.env),
        )),
        sub_invocations: std::vec![transfer],
    };
    assert_eq!(w.env.auths(), std::vec![(w.buyer.clone(), call)]);
    assert_eq!(w.balances(), (700, 0, 300));
    assert_eq!(w.open(200), 1);
    assert_eq!(w.events(), w.event("open", 1, 200));
    assert_eq!(w.balances(), (500, 0, 500));
    let first = Escrow {
        amount: 300,
        buyer: w.buyer.clone(),
        deadline: DEADLINE,
        seller: w.seller.clone(),
        state: 0,
    };
    assert_eq!(w.escrow.get(&0), first);
    assert_eq!(w.escrow.get(&1), Escrow { amount: 200, ..first });
}

#[test]
fn release_pays_the_seller() {
    let w = setup();
    w.open(300);
    w.open(200);
    w.escrow.release(&1);
    assert_eq!(w.events(), w.event("release", 1, 200));
    assert_eq!(w.balances(), (500, 200, 300));
    assert_eq!((w.escrow.get(&0).state, w.escrow.get(&1).state), (0, 1));
    // Still allowed after the deadline.
    w.env.ledger().set_timestamp(DEADLINE + 1);
    w.escrow.release(&0);
    assert_eq!(w.balances(), (500, 500, 0));
}

#[test]
fn refund_needs_the_deadline_but_no_signature() {
    let w = setup();
    w.open(300);
    w.env.set_auths(&[]);
    w.env.ledger().set_timestamp(DEADLINE - 1);
    assert_eq!(w.escrow.try_refund(&0), Err(Ok(Error::TooEarly)));
    assert_eq!(w.balances(), (700, 0, 300));
    w.env.ledger().set_timestamp(DEADLINE);
    w.escrow.refund(&0);
    assert_eq!(w.events(), w.event("refund", 0, 300));
    assert_eq!(w.balances(), (1000, 0, 0));
    assert_eq!(w.escrow.get(&0).state, 2);
}

#[test]
fn resolve_pays_either_side() {
    let w = setup();
    w.open(300);
    w.open(200);
    w.escrow.resolve(&0, &true);
    assert_eq!(w.events(), w.event("release", 0, 300));
    w.env.ledger().set_timestamp(DEADLINE);
    w.escrow.resolve(&1, &false);
    assert_eq!(w.events(), w.event("refund", 1, 200));
    assert_eq!(w.balances(), (700, 300, 0));
    assert_eq!((w.escrow.get(&0).state, w.escrow.get(&1).state), (1, 2));
}

#[test]
fn only_the_right_party_can_act() {
    let w = setup();
    w.open(300);
    w.env.set_auths(&[]);
    assert!(w.escrow.try_open(&w.buyer, &w.seller, &1, &DEADLINE).is_err());
    assert!(w.escrow.try_release(&0).is_err());
    assert!(w.escrow.try_resolve(&0, &true).is_err());
    for who in [&w.seller, &w.arbiter] {
        w.signed_by(who, "release", (0u64,));
        assert!(w.escrow.try_release(&0).is_err());
    }
    for who in [&w.seller, &w.buyer] {
        for to_seller in [true, false] {
            w.signed_by(who, "resolve", (0u64, to_seller));
            assert!(w.escrow.try_resolve(&0, &to_seller).is_err());
        }
    }
    // The arbiter's signature covers one outcome, not both.
    w.signed_by(&w.arbiter, "resolve", (0u64, false));
    assert!(w.escrow.try_resolve(&0, &true).is_err());
    assert_eq!((w.balances(), w.escrow.get(&0).state), ((700, 0, 300), 0));
    w.signed_by(&w.arbiter, "resolve", (0u64, false));
    w.escrow.resolve(&0, &false);
    w.env.mock_all_auths();
    w.open(300);
    w.signed_by(&w.buyer, "release", (1u64,));
    w.escrow.release(&1);
}

#[test]
fn open_rejects_bad_arguments_in_order() {
    let w = setup();
    for amount in [0, -1, i128::MIN] {
        for deadline in [0, NOW, DEADLINE] {
            assert_eq!(
                w.escrow.try_open(&w.buyer, &w.seller, &amount, &deadline),
                Err(Ok(Error::BadAmount))
            );
        }
    }
    for deadline in [0, NOW - 1, NOW] {
        assert_eq!(
            w.escrow.try_open(&w.buyer, &w.seller, &1, &deadline),
            Err(Ok(Error::BadDeadline))
        );
    }
    assert_eq!(w.escrow.open(&w.buyer, &w.seller, &1, &(NOW + 1)), 0);
    assert_eq!(w.escrow.open(&w.buyer, &w.seller, &1, &u64::MAX), 1);
}

#[test]
fn a_failed_payment_changes_nothing() {
    let w = setup();
    // The token's own error isn't passed off as one of this contract's.
    let failed = w.escrow.try_open(&w.buyer, &w.seller, &1001, &DEADLINE);
    assert!(matches!(failed, Err(Err(_))), "{failed:?}");
    assert_eq!(w.balances(), (1000, 0, 0));
    assert_eq!(w.escrow.try_get(&0), Err(Ok(Error::NotFound)));
    assert_eq!(w.open(1000), 0);
}

#[test]
fn unknown_and_closed_escrows_are_rejected() {
    let w = setup();
    w.open(1);
    for id in [1, 2, u64::MAX] {
        assert_eq!(w.escrow.try_get(&id), Err(Ok(Error::NotFound)));
        assert_eq!(w.escrow.try_release(&id), Err(Ok(Error::NotFound)));
        assert_eq!(w.escrow.try_refund(&id), Err(Ok(Error::NotFound)));
        assert_eq!(w.escrow.try_resolve(&id, &true), Err(Ok(Error::NotFound)));
    }
    w.open(1);
    w.open(1);
    w.escrow.release(&0);
    w.escrow.resolve(&1, &false);
    // NotOpen comes before TooEarly, and stays once the deadline is reached.
    for now in [NOW, DEADLINE] {
        w.env.ledger().set_timestamp(now);
        for id in [0, 1] {
            assert_eq!(w.escrow.try_release(&id), Err(Ok(Error::NotOpen)));
            assert_eq!(w.escrow.try_refund(&id), Err(Ok(Error::NotOpen)));
            assert_eq!(w.escrow.try_resolve(&id, &true), Err(Ok(Error::NotOpen)));
            assert_eq!(w.escrow.try_resolve(&id, &false), Err(Ok(Error::NotOpen)));
        }
    }
    assert_eq!(w.balances(), (998, 1, 1));
}

#[test]
fn every_write_extends_the_lifetime() {
    let w = setup();
    let ttls = |id: u64| {
        w.env.as_contract(&w.escrow.address, || {
            (w.env.storage().persistent().get_ttl(&id), w.env.storage().instance().get_ttl())
        })
    };
    let later = |ledgers| w.env.ledger().with_mut(|l| l.sequence_number += ledgers);
    w.open(1);
    assert_eq!(ttls(0), (LIFETIME, LIFETIME + DAY));
    // Within a day the instance needs no extension to outlive the new escrow.
    later(DAY - 1);
    w.open(1);
    assert_eq!(ttls(1), (LIFETIME, LIFETIME + 1));
    later(1);
    w.escrow.release(&0);
    assert_eq!(ttls(0), (LIFETIME, LIFETIME + DAY));
    // Escrow 1 was not touched, and is usable to its last ledger.
    assert_eq!(ttls(1).0, LIFETIME - 1);
    later(LIFETIME - 1);
    w.env.ledger().set_timestamp(DEADLINE);
    w.escrow.refund(&1);
    assert_eq!(ttls(1).0, LIFETIME);
}

#[test]
fn wrong_argument_types_fail() {
    let w = setup();
    w.open(1);
    w.env.ledger().set_timestamp(DEADLINE);
    let env = &w.env;
    let call = |name: &str, args: Vec<Val>| {
        env.try_invoke_contract::<Val, soroban_sdk::Error>(
            &w.escrow.address,
            &Symbol::new(env, name),
            args,
        )
    };
    let good: [Val; 4] =
        [w.buyer.to_val(), w.seller.to_val(), 1i128.into_val(env), 9_999u64.into_val(env)];
    let wrong: [Val; 6] = [
        ().into(),
        1u32.into(),
        1i64.into_val(env),
        1u128.into_val(env),
        symbol_short!("x").to_val(),
        true.into(),
    ];
    for i in 0..4 {
        for bad in wrong {
            let mut args = good;
            args[i] = bad;
            assert!(call("open", Vec::from_array(env, args)).is_err());
        }
    }
    for bad in wrong {
        for name in ["get", "release", "refund"] {
            assert!(call(name, vec![env, bad]).is_err());
        }
        assert!(call("resolve", vec![env, bad, true.into()]).is_err());
    }
    let id: Val = 0u64.into_val(env);
    for bad in [().into(), 1u32.into(), id, w.buyer.to_val()] {
        assert!(call("resolve", vec![env, id, bad]).is_err());
    }
    assert!(call("refund", vec![env]).is_err());
    assert_eq!((w.balances(), w.escrow.get(&0).state), ((999, 0, 1), 0));
    assert!(call("open", Vec::from_array(env, good)).is_ok());
    assert!(call("resolve", vec![env, id, true.into()]).is_ok());
}

/// Prints costs, to compare builds: add `-- --nocapture`. Only meaningful for a wasm build.
#[test]
fn costs() {
    let w = setup();
    let cost = |name| {
        let c = w.env.cost_estimate();
        let r = c.resources();
        std::println!("{name}: {} instructions, {} written, fee {}", r.instructions, r.write_bytes, c.fee().total);
    };
    w.open(1);
    w.open(1);
    cost("open");
    w.escrow.get(&0);
    cost("get");
    w.escrow.release(&0);
    cost("release");
    w.escrow.resolve(&1, &false);
    cost("resolve");
}
