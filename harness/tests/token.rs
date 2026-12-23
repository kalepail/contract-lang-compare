//! specs/token: the token in every language, against a model written here.
mod common;
use common::*;
use soroban_sdk::testutils::{Address as _, AuthorizedFunction, AuthorizedInvocation, Events as _};
use soroban_sdk::{vec as vals, Address, Env, IntoVal, Symbol, Val};

struct World { env: Env, id: Address, people: Vec<Address>, admin: Address }

fn world(lang: &str) -> World { world_of(&wasm("token", lang)) }

fn world_of(wasm: &[u8]) -> World {
    let env = env();
    let admin = Address::generate(&env);
    let id = env.register(wasm, (admin.clone(),));
    let people = (0..3).map(|_| Address::generate(&env)).collect();
    World { env, id, people, admin }
}

impl World {
    fn mint(&self, to: usize, n: i128) -> Result<(), Option<u32>> {
        call(&self.env, &self.id, "mint", vals![&self.env, self.people[to].to_val(), n.into_val(&self.env)])
    }
    fn transfer(&self, from: usize, to: usize, n: i128) -> Result<(), Option<u32>> {
        call(&self.env, &self.id, "transfer", vals![&self.env, self.people[from].to_val(), self.people[to].to_val(), n.into_val(&self.env)])
    }
    fn balances(&self) -> Vec<i128> {
        self.people.iter().map(|p| call(&self.env, &self.id, "balance", vals![&self.env, p.to_val()]).unwrap()).collect()
    }
    fn events(&self) -> String {
        format!("{:?}", self.env.events().all().events().iter().map(|e| e.body.clone()).collect::<Vec<_>>())
    }
}

#[test]
fn interface_matches() { check_interface("token") }

#[test]
fn events_match_rust() {
    let run = |wasm: &[u8]| {
        let w = world_of(wasm);
        w.mint(0, 1 << 100).unwrap();
        let first = w.events();
        w.transfer(0, 1, 5).unwrap();
        (first, w.events())
    };
    let want = run(&reference("token"));
    assert!(want.1.contains("transfer"));
    for lang in langs() { assert_eq!(run(&wasm("token", &lang)), want, "{lang}") }
}

#[test]
fn asks_the_right_person_to_sign_everything() {
    for lang in langs() {
        let w = world(&lang);
        let env = &w.env;
        let signed = |who: &Address, name: &str, args: soroban_sdk::Vec<Val>| {
            let function = AuthorizedFunction::Contract((w.id.clone(), Symbol::new(env, name), args));
            vec![(who.clone(), AuthorizedInvocation { function, sub_invocations: vec![] })]
        };
        let (a, b, n) = (w.people[0].to_val(), w.people[1].to_val(), 5i128.into_val(env));
        w.mint(0, 5).unwrap();
        assert_eq!(env.auths(), signed(&w.admin, "mint", vals![env, a, n]), "{lang}");
        w.transfer(0, 1, 5).unwrap();
        assert_eq!(env.auths(), signed(&w.people[0], "transfer", vals![env, a, b, n]), "{lang}");
    }
}

#[test]
fn balances_are_stored_for_a_month() {
    for lang in langs() {
        let w = world(&lang);
        w.mint(0, 100).unwrap();
        w.transfer(0, 1, 5).unwrap();
        let lives = lifetimes(&w.env, &w.id);
        assert_eq!(lives.len(), 3, "{lang}: {lives:?}");
        assert!(lives.iter().all(|l| l.1 >= 518_400), "{lang}: {lives:?}");
    }
}

#[test]
fn reading_a_balance_writes_nothing() {
    for lang in langs() {
        let w = world(&lang);
        w.mint(0, 100).unwrap();
        w.balances();
        assert_eq!(w.env.cost_estimate().resources().write_entries, 0, "{lang}");
        assert_eq!(lifetimes(&w.env, &w.id).len(), 2, "{lang}");
    }
}

#[test]
fn nobody_moves_money_without_signing() {
    for lang in langs() {
        let w = world(&lang);
        w.mint(0, 100).unwrap();
        w.env.set_auths(&[]);
        assert_eq!(w.transfer(0, 1, 1), Err(None), "{lang}");
        assert_eq!(w.mint(1, 1), Err(None), "{lang}");
        assert_eq!(w.balances(), [100, 0, 0], "{lang}");
    }
}

#[test]
fn wrong_types_fail() {
    for lang in langs() {
        let w = world(&lang);
        w.mint(0, 100).unwrap();
        let who = w.people[0].to_val();
        let bad: [Val; 5] = [7u32.into(), 7u64.into_val(&w.env), true.into(), ().into(), Symbol::new(&w.env, "hi").to_val()];
        for v in bad {
            assert!(call::<i128>(&w.env, &w.id, "balance", vals![&w.env, v]).is_err(), "{lang} balance took {v:?}");
            assert!(call::<()>(&w.env, &w.id, "transfer", vals![&w.env, who, who, v]).is_err(), "{lang} transfer took {v:?}");
        }
    }
}

/// Mostly boundary amounts: that's where encoding, carries and signs go wrong.
fn amount(rng: &mut Rng, balances: &[i128]) -> i128 {
    let held = rng.pick(balances);
    let near = [0, i128::MAX, i128::MIN, 1 << 55, (1 << 55) - 1, -(1 << 55), 1 << 64, u64::MAX as i128, held, i128::MAX - held];
    match rng.below(4) {
        0 => ((rng.next() as i128) << 64) | rng.next() as i128,
        1 => rng.below(1000) as i128,
        _ => rng.pick(&near).wrapping_add(rng.below(3) as i128 - 1),
    }
}

fn model(base: u64) {
    for lang in langs() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in base..base + 25 {
            let (w, mut rng, mut held) = (world(&lang), Rng(seed), vec![0i128; 3]);
            for step in 0..25 {
                let (a, b, mint) = (rng.below(3), rng.below(3), rng.below(3) == 0);
                let n = amount(&mut rng, &held);
                let mut next = held.clone();
                let want = (|| {
                    if n < 0 { return Err(Some(1)) }
                    if !mint {
                        if next[a] < n { return Err(Some(2)) }
                        next[a] -= n;
                    }
                    let to = if mint { a } else { b };
                    next[to] = next[to].checked_add(n).ok_or(Some(3))?;
                    Ok(())
                })();
                let got = if mint { w.mint(a, n) } else { w.transfer(a, b, n) };
                assert_eq!(got, want, "{lang} seed {seed} step {step} mint {mint} {a}->{b} {n} held {held:?}");
                if want.is_ok() { held = next }
                assert_eq!(w.balances(), held, "{lang} seed {seed} step {step}");
                seen.insert(want);
            }
        }
        assert_eq!(seen.len(), 4, "every outcome should occur: {seen:?}");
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
