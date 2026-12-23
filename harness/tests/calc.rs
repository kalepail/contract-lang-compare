//! specs/calc.md in every language, against big-integer arithmetic.
mod common;
use common::*;
use num_bigint::BigInt;
use soroban_sdk::{vec as vals, Address, Env, IntoVal, Symbol, Val};

const MAX: i128 = 1 << 110;

fn world(lang: &str) -> (Env, Address) {
    let env = env();
    let id = env.register(wasm("calc", lang).as_slice(), ());
    (env, id)
}
fn quote(w: &(Env, Address), a: i128, b: i128, n: i128, fee: u32) -> Result<i128, Option<u32>> {
    call(&w.0, &w.1, "quote", vals![&w.0, a.into_val(&w.0), b.into_val(&w.0), n.into_val(&w.0), fee.into()])
}

#[test]
fn interface_matches() { check_interface("calc") }

fn exact(base: u64) {
    for lang in langs() {
        let (w, mut rng) = (world(&lang), Rng(base));
        let mut seen = std::collections::BTreeMap::new();
        for _ in 0..600 {
            let n = |rng: &mut Rng| match rng.below(8) {
                0 => rng.pick(&[0, -1, i128::MIN, i128::MAX, MAX + 1]),
                1 | 2 => rng.pick(&[1, 2, MAX, MAX - 1, 1 << 55, (1 << 55) - 1, 1 << 64]),
                _ => (((rng.next() as i128) << 64 | rng.next() as i128) & (MAX - 1)) >> rng.below(110),
            };
            let (a, b, x) = (n(&mut rng), n(&mut rng), n(&mut rng));
            let fee = rng.pick(&[0, 1, 30, 30, 30, 9_999, 10_000, 10_001, u32::MAX]);
            let want = if a <= 0 || b <= 0 || x <= 0 || fee > 10_000 { Err(Some(1)) }
                else if a > MAX || b > MAX || x > MAX { Err(Some(2)) }
                else {
                    let net = BigInt::from(x) * (10_000 - fee);
                    Ok(i128::try_from(&net * b / (BigInt::from(a) * 10_000 + &net)).unwrap())
                };
            assert_eq!(quote(&w, a, b, x, fee), want, "{lang} quote({a}, {b}, {x}, {fee})");
            *seen.entry(want.map(|_| ())).or_insert(0) += 1;
        }
        assert_eq!(seen.len(), 3, "{seen:?}");
    }
}
#[test]
fn quote_is_exact_a() { exact(1) }
#[test]
fn quote_is_exact_b() { exact(2) }
#[test]
fn quote_is_exact_c() { exact(3) }

#[test]
fn primes_count() {
    for lang in langs() {
        let (env, id) = world(&lang);
        for n in (0..60u32).chain([97, 121, 541, 1000]) {
            let want = (2..=n).filter(|k| (2..*k).all(|d| k % d != 0)).count() as u32;
            assert_eq!(call(&env, &id, "primes", vals![&env, n.into()]), Ok(want), "{lang} primes({n})");
        }
    }
}

#[test]
fn wrong_types_fail() {
    for lang in langs() {
        let w = world(&lang);
        let env = &w.0;
        let good: [Val; 4] = [1000i128.into_val(env), 1000i128.into_val(env), 10i128.into_val(env), 30u32.into()];
        let run = |args: [Val; 4]| call::<i128>(env, &w.1, "quote", soroban_sdk::Vec::from_array(env, args));
        assert_eq!(run(good), Ok(9));
        let bad: [Val; 5] = [7i32.into(), 7u64.into_val(env), true.into(), ().into(), Symbol::new(env, "hi").to_val()];
        for v in bad {
            for i in 0..4 {
                let mut args = good;
                args[i] = v;
                assert!(run(args).is_err(), "{lang} quote argument {i} took {v:?}");
            }
            assert!(call::<u32>(env, &w.1, "primes", vals![env, v]).is_err(), "{lang} primes took {v:?}");
        }
    }
}
