use soroban_sdk::testutils::storage::{Instance as _, Persistent as _};
use soroban_sdk::testutils::{Address as _, AuthorizedFunction, Events as _, Ledger as _, MockAuth, MockAuthInvoke};
use soroban_sdk::{contract, contractimpl, token, vec, Address, Env, IntoVal, InvokeError, Symbol, Val, Vec};

mod escrow {
    soroban_sdk::contractimport!(file = "../build/escrow.wasm");
}
use escrow::{Client, Error, Escrow, WASM};

const LIFE: u32 = 535_680;
const NOW: u64 = 1_000;

struct T<'a> {
    env: Env,
    c: Client<'a>,
    tok: token::Client<'a>,
    buyer: Address,
    seller: Address,
    arbiter: Address,
}

fn setup<'a>() -> T<'a> {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(NOW);
    let sac = env.register_stellar_asset_contract_v2(Address::generate(&env));
    let (buyer, seller, arbiter) = (Address::generate(&env), Address::generate(&env), Address::generate(&env));
    token::StellarAssetClient::new(&env, &sac.address()).mint(&buyer, &i64::MAX.into());
    let id = env.register(WASM, (sac.address(), arbiter.clone()));
    let c = Client::new(&env, &id);
    let tok = token::Client::new(&env, &sac.address());
    T { env, c, tok, buyer, seller, arbiter }
}

impl T<'_> {
    fn bal(&self) -> (i128, i128, i128) {
        let b = |a: &Address| self.tok.balance(a);
        (i64::MAX as i128 - b(&self.buyer), b(&self.seller), b(&self.c.address))
    }
    /// The last event, if the escrow contract published it.
    fn event(&self) -> (Vec<Val>, i128) {
        let all = self.env.events().all().filter_by_contract(&self.c.address);
        let e = all.events().last().unwrap().clone();
        let soroban_sdk::xdr::ContractEventBody::V0(b) = e.body;
        assert_eq!(all.events().len(), 1);
        let topics: std::vec::Vec<Val> = b.topics.iter().map(|t| soroban_sdk::TryFromVal::try_from_val(&self.env, t).unwrap()).collect();
        let mut v = Vec::new(&self.env);
        topics.into_iter().for_each(|t| v.push_back(t));
        let data: Val = soroban_sdk::TryFromVal::try_from_val(&self.env, &b.data).unwrap();
        (v, soroban_sdk::TryFromVal::try_from_val(&self.env, &data).unwrap())
    }
    fn assert_event(&self, name: &str, id: u64, amount: i128) {
        let (topics, data) = self.event();
        let want: Vec<Val> = (Symbol::new(&self.env, name), id).into_val(&self.env);
        assert_eq!(topics, want);
        assert_eq!(data, amount);
    }
}

#[test]
fn whole_life() {
    let t = setup();
    let big = (1i128 << 60) + 7;
    assert_eq!(t.c.open(&t.buyer, &t.seller, &100, &(NOW + 1)), 0);
    t.assert_event("open", 0, 100);
    assert_eq!(t.bal(), (100, 0, 100));
    assert_eq!(t.c.open(&t.buyer, &t.seller, &big, &u64::MAX), 1);
    t.assert_event("open", 1, big);
    assert_eq!(t.c.open(&t.buyer, &t.seller, &5, &(NOW + 10)), 2);
    assert_eq!(t.c.open(&t.buyer, &t.seller, &6, &(NOW + 10)), 3);
    let want = |amount, deadline, state| Escrow { amount, buyer: t.buyer.clone(), deadline, seller: t.seller.clone(), state };
    assert_eq!(t.c.get(&0), want(100, NOW + 1, 0));
    assert_eq!(t.c.get(&1), want(big, u64::MAX, 0));

    t.c.release(&1);
    t.assert_event("release", 1, big);
    assert_eq!(t.c.get(&1), want(big, u64::MAX, 1));
    assert_eq!(t.bal(), (big + 111, big, 111));

    assert_eq!(t.c.try_refund(&0), Err(Ok(Error::TooEarly)));
    t.env.ledger().set_timestamp(NOW + 1);
    t.c.refund(&0);
    t.assert_event("refund", 0, 100);
    assert_eq!(t.c.get(&0), want(100, NOW + 1, 2));

    t.c.resolve(&2, &true);
    t.assert_event("release", 2, 5);
    t.c.resolve(&3, &false);
    t.assert_event("refund", 3, 6);
    assert_eq!((t.c.get(&2).state, t.c.get(&3).state), (1, 2));
    assert_eq!(t.bal(), (big + 5, big + 5, 0));

    for id in 0..4 {
        assert_eq!(t.c.try_release(&id), Err(Ok(Error::NotOpen)));
        assert_eq!(t.c.try_refund(&id), Err(Ok(Error::NotOpen)));
        assert_eq!(t.c.try_resolve(&id, &true), Err(Ok(Error::NotOpen)));
        assert_eq!(t.c.try_resolve(&id, &false), Err(Ok(Error::NotOpen)));
    }
    assert_eq!(t.bal(), (big + 5, big + 5, 0));
}

#[test]
fn errors_come_in_order_and_change_nothing() {
    let t = setup();
    for bad in [0, -1, i128::MIN] {
        assert_eq!(t.c.try_open(&t.buyer, &t.seller, &bad, &0), Err(Ok(Error::BadAmount)));
    }
    for bad in [0, NOW - 1, NOW] {
        assert_eq!(t.c.try_open(&t.buyer, &t.seller, &1, &bad), Err(Ok(Error::BadDeadline)));
    }
    assert!(t.c.try_open(&t.buyer, &t.seller, &i128::MAX, &(NOW + 1)).is_err());
    for id in [0, 1, u64::MAX] {
        assert!(matches!(t.c.try_get(&id), Err(Ok(Error::NotFound))));
        assert_eq!(t.c.try_release(&id), Err(Ok(Error::NotFound)));
        assert_eq!(t.c.try_refund(&id), Err(Ok(Error::NotFound)));
        assert_eq!(t.c.try_resolve(&id, &true), Err(Ok(Error::NotFound)));
    }
    assert_eq!(t.bal(), (0, 0, 0));
    assert_eq!(t.c.open(&t.buyer, &t.seller, &1, &(NOW + 1)), 0);
}

#[test]
fn only_the_right_party_can_authorize() {
    let t = setup();
    let (e, c) = (&t.env, &t.c.address);
    assert_eq!(t.c.open(&t.buyer, &t.seller, &9, &(NOW + 5)), 0);
    // `open` needs the buyer for the call and, below it, the token transfer.
    let auths = e.auths();
    assert_eq!(auths.len(), 1);
    assert_eq!(auths[0].0, t.buyer);
    let AuthorizedFunction::Contract((ref at, ref name, ref args)) = auths[0].1.function else { panic!() };
    assert_eq!((at, name), (c, &Symbol::new(e, "open")));
    assert_eq!(args, &(&t.buyer, &t.seller, 9i128, NOW + 5).into_val(e));
    assert_eq!(auths[0].1.sub_invocations.len(), 1);

    let call = |who: &Address, name: &'static str, args: Vec<Val>| {
        e.mock_auths(&[MockAuth { address: who, invoke: &MockAuthInvoke { contract: c, fn_name: name, args: args.clone(), sub_invokes: &[] } }]);
        e.try_invoke_contract::<(), InvokeError>(c, &Symbol::new(e, name), args).is_ok()
    };
    let one: Vec<Val> = (0u64,).into_val(e);
    let two: Vec<Val> = (0u64, true).into_val(e);
    for who in [&t.seller, &t.arbiter] {
        assert!(!call(who, "release", one.clone()));
    }
    for who in [&t.seller, &t.buyer] {
        assert!(!call(who, "resolve", two.clone()));
    }
    let unsigned: Vec<Val> = (&t.buyer, &t.seller, 9i128, NOW + 5).into_val(e);
    assert!(!call(&t.seller, "open", unsigned));
    assert_eq!((t.c.get(&0).state, t.bal()), (0, (9, 0, 9)));
    assert!(call(&t.arbiter, "resolve", two));

    e.mock_all_auths();
    assert_eq!(t.c.open(&t.buyer, &t.seller, &9, &(NOW + 5)), 1);
    assert_eq!(t.c.open(&t.buyer, &t.seller, &9, &(NOW + 5)), 2);
    let one: Vec<Val> = (1u64,).into_val(e);
    assert!(call(&t.buyer, "release", one));
    // Anyone can refund: nobody signs.
    e.ledger().set_timestamp(NOW + 5);
    e.set_auths(&[]);
    t.c.refund(&2);
    assert_eq!(e.auths().len(), 0);
    assert_eq!(t.bal(), (18, 18, 0));
}

#[test]
fn lifetimes() {
    let t = setup();
    let ttl = |id: u64| {
        t.env.as_contract(&t.c.address, || {
            let s = t.env.storage();
            (s.persistent().get_ttl(&id), s.instance().get_ttl())
        })
    };
    t.c.open(&t.buyer, &t.seller, &1, &(NOW + 1));
    assert_eq!(ttl(0), (LIFE, LIFE));
    t.env.ledger().with_mut(|l| l.sequence_number += 1_000);
    t.c.open(&t.buyer, &t.seller, &1, &(NOW + 1));
    assert_eq!((ttl(0), ttl(1)), ((LIFE - 1_000, LIFE), (LIFE, LIFE)));
    t.env.ledger().with_mut(|l| l.sequence_number += 1_000);
    t.c.release(&0);
    assert_eq!(ttl(0), (LIFE, LIFE));
    t.env.ledger().with_mut(|l| {
        l.sequence_number += LIFE - 1_001;
        l.timestamp += 1;
    });
    t.c.refund(&1);
    assert_eq!(ttl(1), (LIFE, LIFE));
}

#[test]
fn wrong_types_fail() {
    let t = setup();
    let e = &t.env;
    t.c.open(&t.buyer, &t.seller, &1, &(NOW + 1));
    let (b, s) = (t.buyer.to_val(), t.seller.to_val());
    let ok: [Val; 4] = [b, s, 5i128.into_val(e), (NOW + 9).into_val(e)];
    let junk: [Val; 14] = [
        ().into(), true.into(), 1u32.into(), 1i32.into(), 1i64.into_val(e), 1u64.into_val(e), u64::MAX.into_val(e),
        i64::MIN.into_val(e), 1i128.into_val(e), i128::MAX.into_val(e), 1u128.into_val(e), Symbol::new(e, "a").to_val(),
        vec![e, 1u32].into_val(e), b,
    ];
    let call = |name: &str, args: &[Val]| {
        e.try_invoke_contract::<Val, InvokeError>(&t.c.address, &Symbol::new(e, name), Vec::from_slice(e, args)).map(|r| r.unwrap())
    };
    let good = |name: &str, i: usize, tag: u64| match (name, i) {
        ("open", 0 | 1) => tag == 77,
        ("open", 2) => tag == 11 || tag == 69,
        ("resolve", 1) => tag == 1,
        _ => tag == 6 || tag == 64,
    };
    for j in junk {
        let tag = j.get_payload() & 0xff;
        for i in 0..4 {
            let mut args = ok;
            args[i] = j;
            if !good("open", i, tag) {
                let r = call("open", &args);
                assert!(matches!(r, Err(Err(InvokeError::Abort)) | Err(Ok(InvokeError::Abort))), "open {i} {tag} {r:?}");
            }
        }
        for name in ["release", "refund", "get", "resolve"] {
            let args: std::vec::Vec<Val> = if name == "resolve" { std::vec![j, true.into()] } else { std::vec![j] };
            if !good(name, 0, tag) {
                assert!(matches!(call(name, &args), Err(Ok(InvokeError::Abort) | Err(InvokeError::Abort))), "{name} {tag}");
            }
        }
        if !good("resolve", 1, tag) {
            assert!(call("resolve", &[0u64.into_val(e), j]).is_err(), "resolve {tag}");
        }
    }
    assert!(call("release", &[]).is_err());
    assert!(call("release", &[0u64.into_val(e), 0u64.into_val(e)]).is_err());
    assert_eq!((t.c.get(&0).state, t.c.open(&t.buyer, &t.seller, &1, &(NOW + 1))), (0, 1));
}

/// A token that misbehaves: it re-enters, answers `false`, or fails.
#[contract]
struct BadToken;
#[contractimpl]
impl BadToken {
    pub fn transfer(e: Env, from: Address, to: Address, amount: i128) -> Val {
        match amount {
            1 => false.into(),
            2 => panic!(),
            3 => {
                let me = if e.storage().instance().has(&0u32) { from } else { to };
                let _ = e.try_invoke_contract::<Val, InvokeError>(&me, &Symbol::new(&e, "release"), (0u64,).into_val(&e));
                ().into()
            }
            _ => ().into(),
        }
    }
}

#[test]
fn a_bad_token_cannot_break_the_books() {
    let t = setup();
    let e = &t.env;
    let bad = e.register(BadToken, ());
    let c = Client::new(e, &e.register(WASM, (bad.clone(), t.arbiter.clone())));
    assert!(c.try_open(&t.buyer, &t.seller, &1, &(NOW + 1)).is_err());
    assert!(c.try_open(&t.buyer, &t.seller, &2, &(NOW + 1)).is_err());
    assert_eq!(c.open(&t.buyer, &t.seller, &3, &(NOW + 1)), 0);
    e.as_contract(&bad, || e.storage().instance().set(&0u32, &0u32));
    c.release(&0);
    assert_eq!(c.get(&0).state, 1);
    assert_eq!(c.try_release(&0), Err(Ok(Error::NotOpen)));
}

#[test]
fn cost() {
    let t = setup();
    let show = |what: &str| {
        let r = t.env.cost_estimate().resources();
        println!("{what}: cpu {} mem {} write {}", r.instructions, r.mem_bytes, r.write_bytes);
    };
    t.c.open(&t.buyer, &t.seller, &(1 << 60), &(NOW + 1));
    show("open");
    t.c.open(&t.buyer, &t.seller, &100, &(NOW + 1));
    show("open small");
    t.c.release(&0);
    show("release");
    t.c.resolve(&1, &true);
    show("resolve small");
    t.c.get(&0);
    show("get");
}

#[test]
fn small_numbers_may_arrive_as_objects() {
    let t = setup();
    t.env.mock_all_auths_allowing_non_root_auth();
    let e = &t.env;
    let odd = e.register(std::fs::read("tests/odd_caller.wasm").unwrap().as_slice(), ());
    let sym = |s: &str| Symbol::new(e, s);
    let open = |n: u32| {
        let args: Vec<Val> = (&t.c.address, sym("open"), &t.buyer, &t.seller, n).into_val(e);
        e.try_invoke_contract::<u64, InvokeError>(&odd, &sym("open"), args)
    };
    let by_id = |name: &str, id: u32| {
        let args: Vec<Val> = (&t.c.address, sym(name), id).into_val(e);
        e.try_invoke_contract::<Val, InvokeError>(&odd, &sym("by_id"), args).is_ok()
    };
    assert!(open(0).is_err());
    assert_eq!(open(7), Ok(Ok(0)));
    assert_eq!(t.c.get(&0).amount, 7);
    assert_eq!(t.c.get(&0).deadline, 5_000);
    assert!(!by_id("get", 1));
    assert!(by_id("get", 0) && by_id("release", 0) && !by_id("release", 0));
    assert_eq!((t.c.get(&0).state, t.bal()), (1, (7, 7, 0)));
}
