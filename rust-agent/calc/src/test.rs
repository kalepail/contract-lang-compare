//! Runs the native code by default, or a build: `CONTRACT_WASM=../build/calc.wasm cargo test`.
extern crate std;
use super::*;
use num_bigint::BigInt;
use soroban_sdk::{vec, IntoVal, Symbol, Val, Vec};

fn setup() -> (Env, CalcClient<'static>) {
    let env = Env::default();
    env.cost_estimate().budget().reset_unlimited();
    env.cost_estimate().disable_resource_limits();
    let id = match std::env::var("CONTRACT_WASM") {
        Ok(path) => env.register(std::fs::read(path).unwrap().as_slice(), ()),
        Err(_) => env.register(Calc, ()),
    };
    let calc = CalcClient::new(&env, &id);
    (env, calc)
}

fn exact(reserve_in: i128, reserve_out: i128, amount_in: i128, fee_bps: u32) -> i128 {
    let net = BigInt::from(amount_in) * (10_000 - fee_bps);
    let out: BigInt = &net * reserve_out / (BigInt::from(reserve_in) * 10_000 + &net);
    out.try_into().unwrap()
}

#[test]
fn quotes_known_values() {
    let (_, calc) = setup();
    assert_eq!(calc.quote(&1000, &1000, &100, &0), 90);
    assert_eq!(calc.quote(&1000, &1000, &100, &30), 90);
    assert_eq!(calc.quote(&1_000_000, &2_000_000, &1000, &30), 1992);
    assert_eq!(calc.quote(&1, &1, &1, &0), 0);
    assert_eq!(calc.quote(&1000, &1000, &100, &10_000), 0);
    // Exactly half, and just under.
    assert_eq!(calc.quote(&MAX, &MAX, &MAX, &0), MAX / 2);
    assert_eq!(calc.quote(&MAX, &(MAX - 1), &MAX, &0), MAX / 2 - 1);
    assert_eq!(calc.quote(&1, &MAX, &MAX, &0), MAX - 1);
}

#[test]
fn quotes_match_unlimited_precision() {
    let (_, calc) = setup();
    let edges = [1, 2, 3, 9_999, 10_000, 10_001, (1 << 63) - 1, 1 << 64, MAX / 10_000, MAX / 3, MAX - 1, MAX];
    for a in edges {
        for b in edges {
            for c in edges {
                for fee in [0, 1, 30, 9_999, 10_000] {
                    assert_eq!(calc.quote(&a, &b, &c, &fee), exact(a, b, c, fee), "{a} {b} {c} {fee}");
                }
            }
        }
    }
    // Random values of random widths.
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for _ in 0..5_000 {
        let mut amount = || {
            let wide = (next() as u128) << 64 | next() as u128;
            ((wide >> (18 + next() % 110)) as i128).max(1)
        };
        let (a, b, c) = (amount(), amount(), amount());
        let fee = (next() % 10_001) as u32;
        assert_eq!(calc.quote(&a, &b, &c, &fee), exact(a, b, c, fee), "{a} {b} {c} {fee}");
    }
}

#[test]
fn quote_rejects_bad_and_big_inputs_in_order() {
    let (_, calc) = setup();
    let bad = Err(Ok(Error::BadInput));
    for x in [0, -1, i128::MIN] {
        assert_eq!(calc.try_quote(&x, &1, &1, &0), bad);
        assert_eq!(calc.try_quote(&1, &x, &1, &0), bad);
        assert_eq!(calc.try_quote(&1, &1, &x, &0), bad);
        assert_eq!(calc.try_quote(&i128::MAX, &x, &1, &0), bad);
    }
    assert_eq!(calc.try_quote(&1, &1, &1, &10_001), bad);
    assert_eq!(calc.try_quote(&1, &1, &1, &u32::MAX), bad);
    assert_eq!(calc.try_quote(&i128::MAX, &1, &1, &10_001), bad);
    let big = Err(Ok(Error::TooBig));
    for x in [MAX + 1, i128::MAX] {
        assert_eq!(calc.try_quote(&x, &1, &1, &0), big);
        assert_eq!(calc.try_quote(&1, &x, &1, &0), big);
        assert_eq!(calc.try_quote(&1, &1, &x, &10_000), big);
    }
}

#[test]
fn counts_primes() {
    let (_, calc) = setup();
    for (n, count) in [(0, 0), (1, 0), (2, 1), (3, 2), (4, 2), (9, 4), (25, 9), (29, 10), (100, 25), (10_000, 1229)] {
        assert_eq!(calc.primes(&n), count, "{n}");
    }
    // The top of the range, where d * d no longer fits in a u32.
    assert!(is_prime(4_294_967_291) && !is_prime(u32::MAX) && !is_prime(65_521 * 65_521));
}

#[test]
fn wrong_argument_types_fail() {
    let (env, calc) = setup();
    let call = |name: &str, args: Vec<Val>| {
        env.try_invoke_contract::<Val, soroban_sdk::Error>(&calc.address, &Symbol::new(&env, name), args)
    };
    let one: Val = 1i128.into_val(&env);
    let fee: Val = 30u32.into_val(&env);
    assert!(call("quote", vec![&env, one, one, one, fee]).is_ok());
    assert!(call("quote", vec![&env, one, one, one, one]).is_err());
    assert!(call("quote", vec![&env, one, one, one]).is_err());
    for i in 0..3 {
        for wrong in [fee, 1u64.into_val(&env), 1u128.into_val(&env), 1i64.into_val(&env), ().into()] {
            let mut args = vec![&env, one, one, one, fee];
            args.set(i, wrong);
            assert!(call("quote", args).is_err());
        }
    }
    assert!(call("primes", vec![&env, fee]).is_ok());
    for wrong in [one, 7u64.into_val(&env), 7i32.into_val(&env), true.into(), ().into()] {
        assert!(call("primes", vec![&env, wrong]).is_err());
    }
}

/// Prints costs, to compare builds: add `-- --nocapture`. Only meaningful for a wasm build.
#[test]
fn costs() {
    let (env, calc) = setup();
    calc.quote(&MAX, &(MAX - 1), &(MAX - 2), &30);
    std::println!("quote big: {}", env.cost_estimate().resources().instructions);
    calc.quote(&1_000_000, &2_000_000, &1000, &30);
    std::println!("quote small: {}", env.cost_estimate().resources().instructions);
    calc.primes(&0);
    std::println!("primes(0): {}", env.cost_estimate().resources().instructions);
    calc.primes(&10_000);
    std::println!("primes(10000): {}", env.cost_estimate().resources().instructions);
}
