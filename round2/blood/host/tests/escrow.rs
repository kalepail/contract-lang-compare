use soroban_sdk::{
    contract, contractimpl, symbol_short,
    testutils::{
        storage::{Instance as _, Persistent as _},
        Address as _, AuthorizedFunction, AuthorizedInvocation, Events as _, Ledger as _, MockAuth, MockAuthInvoke,
    },
    token::{StellarAssetClient, TokenClient},
    vec, Address, Env, IntoVal, Symbol, TryFromVal, Val, Vec,
};

mod escrow {
    soroban_sdk::contractimport!(file = "../build/escrow.wasm");
}
use escrow::{Client, Error, Escrow};

const MONTH: u32 = 535_680;

struct World {
    env: Env,
    id: Address,
    token: Address,
    buyer: Address,
    seller: Address,
    arbiter: Address,
}

impl World {
    fn new() -> World {
        let env = Env::default();
        env.ledger().set_timestamp(1000);
        env.mock_all_auths();
        let token = env.register_stellar_asset_contract_v2(Address::generate(&env)).address();
        let (buyer, seller, arbiter) = (Address::generate(&env), Address::generate(&env), Address::generate(&env));
        StellarAssetClient::new(&env, &token).mint(&buyer, &1_000_000);
        let id = env.register(escrow::WASM, (&token, &arbiter));
        World { env, id, token, buyer, seller, arbiter }
    }
    fn c(&self) -> Client<'_> { Client::new(&self.env, &self.id) }
    fn bal(&self, a: &Address) -> i128 { TokenClient::new(&self.env, &self.token).balance(a) }
    fn open(&self, amount: i128, deadline: u64) -> u64 { self.c().open(&self.buyer, &self.seller, &amount, &deadline) }
    fn balances(&self) -> (i128, i128, i128) { (self.bal(&self.buyer), self.bal(&self.seller), self.bal(&self.id)) }
    fn last_event(&self) -> (Vec<Val>, Val) {
        let all = self.env.events().all().filter_by_contract(&self.id);
        assert_eq!(all.events().len(), 1, "exactly one event");
        let soroban_sdk::xdr::ContractEventBody::V0(b) = &all.events()[0].body;
        let topics = Vec::from_iter(&self.env, b.topics.iter().map(|t| Val::try_from_val(&self.env, t).unwrap()));
        (topics, Val::try_from_val(&self.env, &b.data).unwrap())
    }
    fn assert_event(&self, name: &str, id: u64, amount: i128) {
        let (t, d) = self.last_event();
        assert_eq!(t.len(), 2);
        assert_eq!(Symbol::try_from_val(&self.env, &t.get(0).unwrap()).unwrap(), Symbol::new(&self.env, name));
        assert_eq!(u64::try_from_val(&self.env, &t.get(1).unwrap()).unwrap(), id);
        assert_eq!(i128::try_from_val(&self.env, &d).unwrap(), amount);
    }
}

#[test]
fn release_pays_the_seller() {
    let w = World::new();
    let id = w.open(300, 2000);
    w.assert_event("open", 0, 300);
    assert_eq!(id, 0);
    assert_eq!(w.balances(), (999_700, 0, 300));
    let want = Escrow { amount: 300, buyer: w.buyer.clone(), deadline: 2000, seller: w.seller.clone(), state: 0 };
    assert_eq!(w.c().get(&0), want);
    w.c().release(&0);
    w.assert_event("release", 0, 300);
    assert_eq!(w.balances(), (999_700, 300, 0));
    assert_eq!(w.c().get(&0), Escrow { state: 1, ..want });
    for r in [w.c().try_release(&0), w.c().try_refund(&0), w.c().try_resolve(&0, &true), w.c().try_resolve(&0, &false)] {
        assert_eq!(r, Err(Ok(Error::NotOpen)));
    }
    w.env.ledger().set_timestamp(5000);
    assert_eq!(w.c().try_refund(&0), Err(Ok(Error::NotOpen)));
    assert_eq!(w.balances(), (999_700, 300, 0));
}

#[test]
fn refund_from_the_exact_second() {
    let w = World::new();
    assert_eq!(w.open(300, 2000), 0);
    w.env.ledger().set_timestamp(1999);
    assert_eq!(w.c().try_refund(&0), Err(Ok(Error::TooEarly)));
    w.env.ledger().set_timestamp(2000);
    w.env.set_auths(&[]); // nobody signs
    w.c().refund(&0);
    assert!(w.env.auths().is_empty());
    assert_eq!(w.balances(), (1_000_000, 0, 0));
    assert_eq!(w.c().get(&0).state, 2);
}

#[test]
fn refund_event_and_release_after_deadline() {
    let w = World::new();
    w.open(5, 2000);
    w.open(7, 2000);
    w.env.ledger().set_timestamp(9000);
    w.c().refund(&0);
    w.assert_event("refund", 0, 5);
    w.c().release(&1);
    w.assert_event("release", 1, 7);
    assert_eq!(w.balances(), (999_993, 7, 0));
}

#[test]
fn resolve_both_ways() {
    let w = World::new();
    w.open(10, 2000);
    w.open(20, 2000);
    w.open(30, 1001);
    w.c().resolve(&1, &true);
    w.assert_event("release", 1, 20);
    assert_eq!((w.c().get(&0).state, w.c().get(&1).state), (0, 1));
    w.c().resolve(&0, &false);
    w.assert_event("refund", 0, 10);
    assert_eq!(w.c().get(&0).state, 2);
    w.env.ledger().set_timestamp(3000);
    w.c().resolve(&2, &true);
    assert_eq!(w.balances(), (999_950, 50, 0));
}

#[test]
fn errors_in_order_and_no_ids_used_up() {
    let w = World::new();
    let c = w.c();
    for amount in [0, -1, i128::MIN, -(1i128 << 60)] {
        assert_eq!(c.try_open(&w.buyer, &w.seller, &amount, &2000), Err(Ok(Error::BadAmount)));
        assert_eq!(c.try_open(&w.buyer, &w.seller, &amount, &0), Err(Ok(Error::BadAmount)));
    }
    for deadline in [0, 999, 1000] {
        assert_eq!(c.try_open(&w.buyer, &w.seller, &1, &deadline), Err(Ok(Error::BadDeadline)));
    }
    assert!(c.try_open(&w.buyer, &w.seller, &1_000_001, &2000).is_err()); // too few tokens
    assert!(c.try_open(&w.buyer, &w.seller, &i128::MAX, &2000).is_err());
    assert_eq!(w.balances(), (1_000_000, 0, 0));
    assert_eq!(c.try_get(&0), Err(Ok(Error::NotFound)));
    for id in [0, 1, 1 << 56, u64::MAX] {
        assert_eq!(c.try_get(&id), Err(Ok(Error::NotFound)));
        assert_eq!(c.try_release(&id), Err(Ok(Error::NotFound)));
        assert_eq!(c.try_refund(&id), Err(Ok(Error::NotFound)));
        assert_eq!(c.try_resolve(&id, &true), Err(Ok(Error::NotFound)));
    }
    assert_eq!(w.open(1, 1001), 0);
    assert_eq!(w.open(1, u64::MAX), 1);
    assert_eq!(c.get(&1).deadline, u64::MAX);
    assert_eq!(c.try_refund(&1), Err(Ok(Error::TooEarly)));
    for i in 2..12 { assert_eq!(w.open(i as i128, 2000 + i), i) }
    for i in 2..12 { assert_eq!((c.get(&i).amount, c.get(&i).deadline), (i as i128, 2000 + i)) }
}

#[test]
fn large_amounts() {
    let w = World::new();
    let big = Address::generate(&w.env);
    StellarAssetClient::new(&w.env, &w.token).mint(&big, &(i64::MAX as i128));
    w.c().open(&big, &w.seller, &(i64::MAX as i128), &2000);
    w.assert_event("open", 0, i64::MAX as i128);
    assert_eq!(w.c().get(&0).amount, i64::MAX as i128);
    w.c().release(&0);
    assert_eq!(w.bal(&w.seller), i64::MAX as i128);
}

#[test]
fn the_right_signatures() {
    let w = World::new();
    w.open(300, 2000);
    let call = |c: &Address, f: &str, args: Vec<Val>| AuthorizedFunction::Contract((c.clone(), Symbol::new(&w.env, f), args));
    let e = &w.env;
    assert_eq!(
        e.auths(),
        std::vec![(w.buyer.clone(), AuthorizedInvocation {
            function: call(&w.id, "open", (&w.buyer, &w.seller, 300i128, 2000u64).into_val(e)),
            sub_invocations: std::vec![AuthorizedInvocation {
                function: call(&w.token, "transfer", (&w.buyer, &w.id, 300i128).into_val(e)),
                sub_invocations: std::vec![],
            }],
        })]
    );
    w.open(1, 2000);
    w.c().release(&0);
    assert_eq!(e.auths(), std::vec![(w.buyer.clone(), AuthorizedInvocation {
        function: call(&w.id, "release", (0u64,).into_val(e)), sub_invocations: std::vec![] })]);
    w.c().resolve(&1, &false);
    assert_eq!(e.auths(), std::vec![(w.arbiter.clone(), AuthorizedInvocation {
        function: call(&w.id, "resolve", (1u64, false).into_val(e)), sub_invocations: std::vec![] })]);
}

#[test]
fn the_wrong_signatures() {
    let w = World::new();
    w.open(300, 2000);
    let e = &w.env;
    // Everyone but the right person signs.
    for who in [&w.seller, &w.arbiter, &Address::generate(e)] {
        let inv = MockAuthInvoke { contract: &w.id, fn_name: "release", args: (0u64,).into_val(e), sub_invokes: &[] };
        assert!(w.c().mock_auths(&[MockAuth { address: who, invoke: &inv }]).try_release(&0).is_err());
    }
    for who in [&w.seller, &w.buyer, &Address::generate(e)] {
        for to_seller in [true, false] {
            let inv = MockAuthInvoke { contract: &w.id, fn_name: "resolve", args: (0u64, to_seller).into_val(e), sub_invokes: &[] };
            assert!(w.c().mock_auths(&[MockAuth { address: who, invoke: &inv }]).try_resolve(&0, &to_seller).is_err());
        }
    }
    for who in [&w.seller, &w.arbiter] {
        let args: Vec<Val> = (&w.buyer, &w.seller, 5i128, 2000u64).into_val(e);
        let t: Vec<Val> = (&w.buyer, &w.id, 5i128).into_val(e);
        let sub = [MockAuthInvoke { contract: &w.token, fn_name: "transfer", args: t, sub_invokes: &[] }];
        let inv = MockAuthInvoke { contract: &w.id, fn_name: "open", args, sub_invokes: &sub };
        assert!(w.c().mock_auths(&[MockAuth { address: who, invoke: &inv }]).try_open(&w.buyer, &w.seller, &5, &2000).is_err());
        assert!(w.c().mock_auths(&[MockAuth { address: &w.buyer, invoke: &inv }]).try_open(&w.buyer, &w.seller, &5, &2000).is_ok());
    }
    e.set_auths(&[]);
    assert!(w.c().try_release(&0).is_err());
    assert!(w.c().try_resolve(&0, &true).is_err());
    assert_eq!(w.c().get(&0).state, 0);
    assert_eq!(w.bal(&w.id), 310);
}

#[test]
fn wrong_types_fail() {
    let w = World::new();
    w.open(300, 2000);
    w.env.ledger().set_timestamp(3000);
    let e = &w.env;
    let (b, s): (Val, Val) = (w.buyer.to_val(), w.seller.to_val());
    let bad = |f: &str, args: Vec<Val>| {
        let r = e.try_invoke_contract::<Val, soroban_sdk::Error>(&w.id, &Symbol::new(e, f), args);
        assert!(r.is_err(), "{f}");
    };
    let junk: std::vec::Vec<Val> = std::vec![
        ().into_val(e), true.into_val(e), 0u32.into_val(e), 1i32.into_val(e), 0i64.into_val(e), 0u128.into_val(e),
        u128::MAX.into_val(e), i64::MAX.into_val(e), symbol_short!("x").into_val(e), Symbol::new(e, "a_longer_symbol").into_val(e),
        soroban_sdk::String::from_str(e, "0").into_val(e), Vec::<Val>::new(e).into_val(e), b,
        soroban_sdk::Bytes::new(e).into_val(e), soroban_sdk::U256::from_u32(e, 1).into_val(e), 0i128.into_val(e), 9000u64.into_val(e), 0u64.into_val(e), u64::MAX.into_val(e),
    ];
    let is = |v: &Val, t: &str| -> bool { match t {
        "u64" => u64::try_from_val(e, v).is_ok(), "i128" => i128::try_from_val(e, v).is_ok(),
        "bool" => bool::try_from_val(e, v).is_ok(), _ => Address::try_from_val(e, v).is_ok() } };
    for j in &junk {
        if !is(j, "u64") {
            for f in ["release", "refund", "get"] { bad(f, vec![e, *j]) }
            bad("resolve", vec![e, *j, true.into_val(e)]);
            bad("open", vec![e, b, s, 5i128.into_val(e), *j]);
        }
        if !is(j, "bool") { bad("resolve", vec![e, 0u64.into_val(e), *j]) }
        if !is(j, "i128") { bad("open", vec![e, b, s, *j, 9000u64.into_val(e)]) }
        if !is(j, "address") {
            bad("open", vec![e, *j, s, 5i128.into_val(e), 9000u64.into_val(e)]);
            bad("open", vec![e, b, *j, 5i128.into_val(e), 9000u64.into_val(e)]);
        }
    }
    bad("release", vec![e]);
    bad("release", vec![e, 0u64.into_val(e), 0u64.into_val(e)]);
    for f in ["open_escrow", "blood_alloc", "blood_free", "memory", "_start"] { bad(f, vec![e, 0u64.into_val(e)]) }
    assert_eq!(w.c().get(&0).state, 0);
    assert_eq!(w.open(5, 9000), 1);
}

#[test]
fn storage_lives_for_a_month() {
    let w = World::new();
    w.open(300, 2000);
    let ttl = |id: u64| w.env.as_contract(&w.id, || w.env.storage().persistent().get_ttl(&id));
    let own = || w.env.as_contract(&w.id, || w.env.storage().instance().get_ttl());
    assert_eq!((ttl(0), own()), (MONTH, MONTH));
    w.env.ledger().with_mut(|l| l.sequence_number += 300_000);
    w.open(300, 2000);
    assert_eq!((ttl(0), ttl(1), own()), (MONTH - 300_000, MONTH, MONTH));
    w.c().release(&0);
    assert_eq!((ttl(0), own()), (MONTH, MONTH));
    w.open(1, 2000);
    w.env.ledger().with_mut(|l| l.sequence_number += 10_000);
    w.c().resolve(&2, &false); // written again within a day: at least 30 days are left
    assert!(ttl(2) >= MONTH - 17_280 && own() >= MONTH - 17_280);
    w.env.ledger().with_mut(|l| l.sequence_number += MONTH - 10_001);
    assert_eq!(w.c().get(&1).amount, 300);
    w.c().release(&1);
    assert_eq!(w.balances(), (999_400, 600, 0));
}

#[test]
fn the_same_person_on_both_sides() {
    let w = World::new();
    w.c().open(&w.buyer, &w.buyer, &10, &2000);
    w.c().release(&0);
    assert_eq!((w.bal(&w.buyer), w.bal(&w.id), w.c().get(&0).state), (1_000_000, 0, 1));
}

// A token that tries to spend an escrow twice, and one that reports failure by returning false.
#[contract]
struct Evil;
#[contractimpl]
impl Evil {
    pub fn arm(e: Env, escrow: Address) { e.storage().instance().set(&0u32, &escrow) }
    pub fn transfer(e: Env, _from: Address, _to: Address, _amount: i128) {
        if let Some(a) = e.storage().instance().get::<_, Address>(&0u32) {
            Client::new(&e, &a).refund(&0);
        }
    }
}
#[contract]
struct Liar;
#[contractimpl]
impl Liar {
    pub fn transfer(_e: Env, _from: Address, _to: Address, _amount: i128) -> bool { false }
}

#[test]
fn bad_tokens() {
    let w = World::new();
    let evil = w.env.register(Evil, ());
    let id = w.env.register(escrow::WASM, (&evil, &w.arbiter));
    let c = Client::new(&w.env, &id);
    c.open(&w.buyer, &w.seller, &10, &1001);
    w.env.ledger().set_timestamp(3000);
    EvilClient::new(&w.env, &evil).arm(&id);
    assert!(c.try_release(&0).is_err());
    assert_eq!(c.get(&0).state, 0);
    let liar = w.env.register(Liar, ());
    let id = w.env.register(escrow::WASM, (&liar, &w.arbiter));
    assert!(Client::new(&w.env, &id).try_open(&w.buyer, &w.seller, &10, &9000).is_err());
}

#[test]
fn costs() {
    let w = World::new();
    let show = |what: &str| {
        let r = w.env.cost_estimate().resources();
        println!("{what}: cpu {} mem {} reads {} writes {}", r.instructions, r.mem_bytes, r.disk_read_entries + r.memory_read_entries, r.write_entries);
    };
    w.open(300, 2000);
    show("open");
    w.open(300, 2000);
    w.open(300, 2000);
    show("open again");
    w.c().get(&0);
    show("get");
    w.c().release(&0);
    show("release");
    w.c().resolve(&1, &true);
    show("resolve");
    w.env.ledger().set_timestamp(3000);
    w.c().refund(&2);
    show("refund");
}

// Random actions against a plain model.
#[test]
fn matches_a_model() {
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut rnd = move |n: u64| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x % n };
    for _ in 0..20 {
        let w = World::new();
        let who = [w.buyer.clone(), w.seller.clone(), Address::generate(&w.env)];
        let mut bal = [1_000_000i128, 0, 0];
        let mut all: std::vec::Vec<(usize, usize, i128, u64, u32)> = std::vec![];
        let mut now = 1000u64;
        for _ in 0..60 {
            let id = rnd(all.len() as u64 + 1);
            let e = all.get(id as usize).copied();
            let open_err = |e: Option<(usize, usize, i128, u64, u32)>| match e { None => Some(Error::NotFound), Some(e) if e.4 != 0 => Some(Error::NotOpen), _ => None };
            let mut pay = |all: &mut std::vec::Vec<(usize, usize, i128, u64, u32)>, to_seller: bool| {
                let e = &mut all[id as usize];
                bal[if to_seller { e.1 } else { e.0 }] += e.2;
                e.4 = if to_seller { 1 } else { 2 };
            };
            match rnd(6) {
                0 | 1 => {
                    let (b, s) = (rnd(3) as usize, rnd(3) as usize);
                    let (amount, deadline) = (rnd(300_000) as i128 - 10_000, now - 20 + rnd(200));
                    let r = w.c().try_open(&who[b], &who[s], &amount, &deadline);
                    if amount <= 0 { assert_eq!(r, Err(Ok(Error::BadAmount))) }
                    else if deadline <= now { assert_eq!(r, Err(Ok(Error::BadDeadline))) }
                    else if bal[b] < amount { assert!(r.is_err()) }
                    else { assert_eq!(r, Ok(Ok(all.len() as u64))); bal[b] -= amount; all.push((b, s, amount, deadline, 0)) }
                }
                2 => { let r = w.c().try_release(&id); match open_err(e) { Some(x) => assert_eq!(r, Err(Ok(x))), None => { assert_eq!(r, Ok(Ok(()))); pay(&mut all, true) } } }
                3 => { let to = rnd(2) == 0; let r = w.c().try_resolve(&id, &to); match open_err(e) { Some(x) => assert_eq!(r, Err(Ok(x))), None => { assert_eq!(r, Ok(Ok(()))); pay(&mut all, to) } } }
                4 => { let r = w.c().try_refund(&id); match open_err(e) { Some(x) => assert_eq!(r, Err(Ok(x))),
                        None if now < e.unwrap().3 => assert_eq!(r, Err(Ok(Error::TooEarly))),
                        None => { assert_eq!(r, Ok(Ok(()))); pay(&mut all, false) } } }
                _ => { now += rnd(60); w.env.ledger().set_timestamp(now) }
            }
            for i in 0..3 { assert_eq!(w.bal(&who[i]), bal[i]) }
            assert_eq!(w.bal(&w.id), all.iter().filter(|e| e.4 == 0).map(|e| e.2).sum::<i128>());
            for (i, e) in all.iter().enumerate() {
                assert_eq!(w.c().get(&(i as u64)), Escrow { amount: e.2, buyer: who[e.0].clone(), deadline: e.3, seller: who[e.1].clone(), state: e.4 });
            }
        }
    }
}
