//! specs/escrow.md in every language, against a model written here and a real Stellar asset contract.
mod common;
use common::*;
use soroban_sdk::testutils::{Address as _, AuthorizedFunction, AuthorizedInvocation, Events as _, Ledger as _};
use soroban_sdk::{contracttype, token, vec as vals, Address, Env, IntoVal, Symbol, Val};

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct Escrow { amount: i128, buyer: Address, deadline: u64, seller: Address, state: u32 }

const START: u64 = 1_000;
const EACH: i128 = 1_000_000;

struct World { env: Env, id: Address, token: Address, arbiter: Address, people: Vec<Address> }

fn world(lang: &str) -> World { world_of(&wasm("escrow", lang)) }

fn world_of(wasm: &[u8]) -> World {
    let env = env();
    env.ledger().set_timestamp(START);
    let token = env.register_stellar_asset_contract_v2(Address::generate(&env)).address();
    let arbiter = Address::generate(&env);
    let id = env.register(wasm, (token.clone(), arbiter.clone()));
    let people: Vec<_> = (0..3).map(|_| Address::generate(&env)).collect();
    for p in &people { token::StellarAssetClient::new(&env, &token).mint(p, &EACH) }
    World { env, id, token, arbiter, people }
}

impl World {
    fn open(&self, buyer: usize, seller: usize, n: i128, deadline: u64) -> Result<u64, Option<u32>> {
        call(&self.env, &self.id, "open", self.open_args(buyer, seller, n, deadline))
    }
    fn open_args(&self, buyer: usize, seller: usize, n: i128, deadline: u64) -> soroban_sdk::Vec<Val> {
        vals![&self.env, self.people[buyer].to_val(), self.people[seller].to_val(), n.into_val(&self.env), deadline.into_val(&self.env)]
    }
    fn on(&self, name: &str, id: u64) -> Result<(), Option<u32>> {
        call(&self.env, &self.id, name, vals![&self.env, id.into_val(&self.env)])
    }
    fn resolve(&self, id: u64, to_seller: bool) -> Result<(), Option<u32>> {
        call(&self.env, &self.id, "resolve", vals![&self.env, id.into_val(&self.env), to_seller.into()])
    }
    fn get(&self, id: u64) -> Result<Escrow, Option<u32>> {
        call(&self.env, &self.id, "get", vals![&self.env, id.into_val(&self.env)])
    }
    /// The three people, then the escrow contract itself.
    fn balances(&self) -> Vec<i128> {
        let client = token::TokenClient::new(&self.env, &self.token);
        self.people.iter().chain([&self.id]).map(|a| client.balance(a)).collect()
    }
    fn events(&self) -> String {
        let id = self.id.clone();
        format!("{:?}", self.env.events().all().filter_by_contract(&id).events().iter().map(|e| e.body.clone()).collect::<Vec<_>>())
    }
}

#[test]
fn interface_matches() { check_interface("escrow") }

fn model(base: u64) {
    for lang in langs() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in base..base + 20 {
            let (w, mut rng) = (world(&lang), Rng(seed));
            let mut now = START;
            let mut held = vec![EACH, EACH, EACH, 0];
            let mut escrows: Vec<(usize, usize, i128, u64, u32)> = vec![]; // buyer, seller, amount, deadline, state
            for step in 0..30 {
                let id = rng.below(escrows.len() + 1);
                let what = rng.below(6);
                let place = format!("{lang} seed {seed} step {step} op {what} id {id} now {now} {escrows:?} {held:?}");
                let open = |t: Option<&(usize, usize, i128, u64, u32)>| match t { None => Err(Some(3)), Some(e) if e.4 != 0 => Err(Some(4)), Some(e) => Ok(*e) };
                let pay = |e: &mut (usize, usize, i128, u64, u32), held: &mut Vec<i128>, to_seller: bool| {
                    held[3] -= e.2;
                    held[if to_seller { e.1 } else { e.0 }] += e.2;
                    e.4 = if to_seller { 1 } else { 2 };
                };
                match what {
                    0 | 1 => {
                        let (a, b) = (rng.below(3), rng.below(3));
                        let n = match rng.below(4) { 0 => rng.pick(&[0, -1, i128::MIN, i128::MAX, held[a], held[a] + 1]), _ => 1 + rng.below(400_000) as i128 };
                        let deadline = match rng.below(4) { 0 => rng.pick(&[0, now - 1, now]), _ => now + 1 + rng.below(20) as u64 };
                        let want = if n <= 0 { Err(Some(1)) } else if deadline <= now { Err(Some(2)) }
                            else if held[a] < n { Err(Some(10)) } else { Ok(escrows.len() as u64) };
                        // The host passes the token's own error code (10) through. A bare failure is fine too.
                        let got = w.open(a, b, n, deadline).map_err(|e| e.or(Some(10)));
                        assert_eq!(got, want, "{place}: open {a} {b} {n} {deadline}");
                        if want.is_ok() { held[a] -= n; held[3] += n; escrows.push((a, b, n, deadline, 0)); }
                        seen.insert(format!("open {:?}", want.map(|_| ())));
                    }
                    2 => {
                        let want = open(escrows.get(id)).map(|_| ());
                        assert_eq!(w.on("release", id as u64), want, "{place}");
                        if want.is_ok() { pay(&mut escrows[id], &mut held, true) }
                        seen.insert(format!("release {want:?}"));
                    }
                    3 => {
                        let want = open(escrows.get(id)).and_then(|e| if now < e.3 { Err(Some(5)) } else { Ok(()) });
                        assert_eq!(w.on("refund", id as u64), want, "{place}");
                        if want.is_ok() { pay(&mut escrows[id], &mut held, false) }
                        seen.insert(format!("refund {want:?}"));
                    }
                    4 => {
                        let (want, to_seller) = (open(escrows.get(id)).map(|_| ()), rng.below(2) == 0);
                        assert_eq!(w.resolve(id as u64, to_seller), want, "{place}");
                        if want.is_ok() { pay(&mut escrows[id], &mut held, to_seller) }
                        seen.insert(format!("resolve {want:?}"));
                    }
                    // Land exactly on a deadline half the time.
                    _ => {
                        now = match escrows.get(id) { Some(e) if e.3 > now && rng.below(2) == 0 => e.3 - rng.below(2) as u64, _ => now + rng.below(8) as u64 };
                        w.env.ledger().set_timestamp(now);
                    }
                }
                assert_eq!(w.balances(), held, "{place}");
                for (i, e) in escrows.iter().enumerate() {
                    let want = Escrow { amount: e.2, buyer: w.people[e.0].clone(), deadline: e.3, seller: w.people[e.1].clone(), state: e.4 };
                    assert_eq!(w.get(i as u64), Ok(want), "{place}");
                }
                assert_eq!(w.get(escrows.len() as u64), Err(Some(3)), "{place}");
            }
        }
        assert_eq!(seen.len(), 4 + 3 + 4 + 3, "every outcome should occur: {seen:?}");
    }
}
#[test]
fn model_a() { model(0) }
#[test]
fn model_b() { model(100) }
#[test]
fn model_c() { model(200) }
#[test]
fn model_d() { model(300) }

#[test]
fn asks_the_right_person_to_sign_everything() {
    for lang in langs() {
        let w = world(&lang);
        let (env, late) = (&w.env, START + 50);
        let signed = |who: &Address, contract: &Address, name: &str, args: soroban_sdk::Vec<Val>, sub: Vec<AuthorizedInvocation>| {
            (who.clone(), AuthorizedInvocation { function: AuthorizedFunction::Contract((contract.clone(), Symbol::new(env, name), args)), sub_invocations: sub })
        };
        let pay_in = vals![env, w.people[0].to_val(), w.id.to_val(), 9i128.into_val(env)];
        for i in 0..4u64 {
            w.open(0, 1, 9, late).unwrap();
            let sub = signed(&w.people[0], &w.token, "transfer", pay_in.clone(), vec![]).1;
            assert_eq!(env.auths(), vec![signed(&w.people[0], &w.id, "open", w.open_args(0, 1, 9, late), vec![sub])], "{lang} open {i}");
        }
        let one = |id: u64| vals![env, id.into_val(env)];
        w.on("release", 0).unwrap();
        assert_eq!(env.auths(), vec![signed(&w.people[0], &w.id, "release", one(0), vec![])], "{lang} release");
        w.resolve(1, true).unwrap();
        assert_eq!(env.auths(), vec![signed(&w.arbiter, &w.id, "resolve", vals![env, 1u64.into_val(env), true.into()], vec![])], "{lang} resolve");
        env.ledger().set_timestamp(late);
        w.on("refund", 2).unwrap();
        assert_eq!(env.auths(), vec![], "{lang} refund");

        env.set_auths(&[]);
        let before = w.balances();
        assert_eq!(w.open(0, 1, 9, late + 9), Err(None), "{lang}");
        assert_eq!(w.on("release", 3), Err(None), "{lang}");
        assert_eq!(w.resolve(3, true), Err(None), "{lang}");
        assert_eq!(w.balances(), before, "{lang}");
        assert_eq!(w.on("refund", 3), Ok(()), "{lang} refund needs no signature");
    }
}

#[test]
fn events_match_rust() {
    let run = |wasm: &[u8]| {
        let w = world_of(wasm);
        let mut out = vec![];
        for n in [5i128, 6, 7, 8] { w.open(0, 1, n, START + 9).unwrap(); out.push(w.events()); }
        w.on("release", 0).unwrap(); out.push(w.events());
        w.resolve(1, true).unwrap(); out.push(w.events());
        w.resolve(2, false).unwrap(); out.push(w.events());
        w.env.ledger().set_timestamp(START + 9);
        w.on("refund", 3).unwrap(); out.push(w.events());
        out
    };
    let want = run(&reference("escrow"));
    assert!(want[7].contains("refund"), "{want:?}");
    for lang in langs() { assert_eq!(run(&wasm("escrow", &lang)), want, "{lang}") }
}

#[test]
fn escrows_are_stored_for_a_month() {
    for lang in langs() {
        let w = world(&lang);
        w.open(0, 1, 5, START + 9).unwrap();
        for paid in [false, true] {
            if paid {
                // Two weeks later: under 31 days remain, and writing must top it up again.
                w.env.ledger().with_mut(|l| l.sequence_number += 240_000);
                w.on("release", 0).unwrap();
            }
            let lives = lifetimes(&w.env, &w.id);
            // If nothing is stored beside the instance, the escrows are in the instance.
            let alone = lives.len() == 1;
            for (_, left) in lives.iter().filter(|l| alone || !l.0) {
                assert!(*left >= 518_400, "{lang} paid {paid}: only {left} ledgers left");
            }
        }
    }
}

#[test]
fn wrong_types_fail() {
    for lang in langs() {
        let w = world(&lang);
        let env = &w.env;
        w.open(0, 1, 5, START + 9).unwrap();
        w.open(0, 1, 5, START + 9).unwrap();
        env.ledger().set_timestamp(START + 9);
        let bad: Vec<Val> = vec![1u32.into(), 1i32.into(), 1i64.into_val(env), true.into(), ().into(), Symbol::new(env, "hi").to_val()];
        for v in bad {
            for name in ["release", "refund", "get"] {
                assert!(call::<Val>(env, &w.id, name, vals![env, v]).is_err(), "{lang} {name} took {v:?}");
            }
            assert!(call::<Val>(env, &w.id, "resolve", vals![env, v, true.into()]).is_err(), "{lang} resolve took id {v:?}");
            if !v.is_true() {
                assert!(call::<Val>(env, &w.id, "resolve", vals![env, 1u64.into_val(env), v]).is_err(), "{lang} resolve took to_seller {v:?}");
            }
            for i in 0..4 {
                let mut args = w.open_args(0, 1, 5, START + 99);
                args.set(i, v);
                assert!(call::<Val>(env, &w.id, "open", args).is_err(), "{lang} open argument {i} took {v:?}");
            }
        }
        assert_eq!(w.balances(), [EACH - 10, EACH, EACH, 10], "{lang}");
    }
}
