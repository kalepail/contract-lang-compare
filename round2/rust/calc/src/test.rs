use super::*;
use soroban_sdk::{Address, IntoVal, Symbol, Val, Vec};

extern crate std;

/// Runs the native contract, or the built wasm file when `WASM` is set.
fn setup() -> CalcClient<'static> {
    let env = Env::default();
    env.cost_estimate().budget().reset_unlimited();
    let id: Address = if std::env::var("WASM").is_ok() {
        env.register(std::fs::read("../build/calc.wasm").unwrap().as_slice(), ())
    } else {
        env.register(Calc, ())
    };
    CalcClient::new(&env, &id)
}

const TOP: i128 = 1 << 110;

#[test]
fn quotes_by_hand() {
    let calc = setup();
    assert_eq!(calc.quote(&1_000, &1_000, &100, &0), 90); // 100_000 / 1_100
    assert_eq!(calc.quote(&1_000, &1_000, &100, &30), 90); // 99.7 * 1_000 / 1_099.7 = 90.66
    assert_eq!(calc.quote(&1, &1, &1, &0), 0);
    assert_eq!(calc.quote(&1, &3, &2, &0), 2); // exactly 2
    assert_eq!(calc.quote(&1, &TOP, &1, &10_000), 0);
    assert_eq!(calc.quote(&TOP, &TOP, &TOP, &0), TOP / 2);
    assert_eq!(calc.quote(&1, &TOP, &TOP, &0), TOP - 1);
}

#[test]
fn bad_input_comes_before_too_big() {
    let calc = setup();
    let over = TOP + 1;
    for (i, o, a, fee) in [(0, 1, 1, 0), (1, 0, 1, 0), (1, 1, 0, 0), (-1, over, over, 0), (over, over, i128::MIN, 0), (over, 1, 1, 10_001), (1, 1, 1, u32::MAX)] {
        assert_eq!(calc.try_quote(&i, &o, &a, &fee), Err(Ok(Error::BadInput)));
    }
    for (i, o, a) in [(over, 1, 1), (1, over, 1), (1, 1, over), (i128::MAX, i128::MAX, i128::MAX)] {
        assert_eq!(calc.try_quote(&i, &o, &a, &10_000), Err(Ok(Error::TooBig)));
    }
}

/// `a * b` as (high, low) halves of 256 bits, by schoolbook multiplication on 64-bit limbs.
fn wide_mul(a: u128, b: u128) -> (u128, u128) {
    let mask = u64::MAX as u128;
    let (a1, a0, b1, b0) = (a >> 64, a & mask, b >> 64, b & mask);
    let (ll, lh, hl, hh) = (a0 * b0, a0 * b1, a1 * b0, a1 * b1);
    let mid = (ll >> 64) + (lh & mask) + (hl & mask);
    (hh + (lh >> 64) + (hl >> 64) + (mid >> 64), (mid << 64) | (ll & mask))
}

/// Checks the definition of floor division: `q * d <= n < (q + 1) * d`, without 256-bit host math.
#[test]
fn random_quotes_are_exact_floors() {
    let calc = setup();
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut wide = 0;
    for _ in 0..3_000 {
        let mut sized = || {
            let bits = next() % 111;
            ((((next() as u128) << 64 | next() as u128) & ((1 << bits) - 1)) + 1) as i128
        };
        let (i, o, a) = (sized(), sized(), sized());
        let fee = (next() % 10_001) as u32;
        let q = calc.quote(&i, &o, &a, &fee) as u128;
        let net = a as u128 * (10_000 - fee) as u128;
        let d = i as u128 * 10_000 + net;
        let n = wide_mul(net, o as u128);
        assert!(wide_mul(q, d) <= n && n < wide_mul(q + 1, d), "{i} {o} {a} {fee}");
        wide += (n.0 > 0) as u32;
    }
    assert!(wide > 500);
}

#[test]
fn counts_primes() {
    let calc = setup();
    for (n, count) in [(0, 0), (1, 0), (2, 1), (3, 2), (4, 2), (9, 4), (25, 9), (100, 25), (1_000, 168), (10_000, 1_229)] {
        assert_eq!(calc.primes(&n), count, "{n}");
    }
}

#[test]
fn wrong_argument_types_fail() {
    let calc = setup();
    let env = &calc.env;
    let calls: [(&str, Vec<Val>); 4] = [
        ("primes", (10u64,).into_val(env)),
        ("primes", (10i32,).into_val(env)),
        ("quote", (1u32, 1i128, 1i128, 0u32).into_val(env)),
        ("quote", (1i128, 1i128, 1i128, 0i128).into_val(env)),
    ];
    for (name, args) in calls {
        let name = Symbol::new(env, name);
        assert!(env.try_invoke_contract::<Val, Error>(&calc.address, &name, args).is_err());
    }
}

#[test]
#[ignore = "prints costs; run with WASM=1 --nocapture"]
fn costs() {
    let calc = setup();
    let report = |name: &str| {
        let r = calc.env.cost_estimate().resources();
        std::println!("{name}: {} instructions, {} bytes memory", r.instructions, r.mem_bytes);
    };
    calc.quote(&TOP, &TOP, &TOP, &30);
    report("quote, wide");
    calc.quote(&1_000_000, &1_000_000, &1_000, &30);
    report("quote, small");
    calc.primes(&0);
    report("primes(0)");
    calc.primes(&10_000);
    report("primes(10000)");
}
