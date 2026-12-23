use soroban_sdk::{vec, Env, IntoVal, Symbol, TryFromVal, Val, Vec, U256};

mod calc {
    soroban_sdk::contractimport!(file = "../build/calc.wasm");
}
use calc::{Client, Error};

const LIMIT: i128 = 1 << 110;

fn exact(e: &Env, rin: i128, rout: i128, amount: i128, fee: u32) -> i128 {
    let u = |x: i128| U256::from_u128(e, x as u128);
    let ten = U256::from_u32(e, 10_000);
    let net = u(amount).mul(&U256::from_u32(e, 10_000 - fee));
    net.mul(&u(rout)).div(&u(rin).mul(&ten).add(&net)).to_u128().unwrap() as i128
}

fn setup() -> (Env, Client<'static>) {
    let env = Env::default();
    env.cost_estimate().budget().reset_unlimited();
    let id = env.register(calc::WASM, ());
    let c = Client::new(&env, &id);
    (env, c)
}

#[test]
fn quote_is_exact() {
    let (e, c) = setup();
    assert_eq!(c.quote(&1000, &1000, &100, &30), 90);
    let edges = [1, 2, 3, 9_999, 10_000, 10_001, (1i128 << 55) - 1, 1 << 55, (1 << 56) - 1, 1 << 56, (1i128 << 63) - 1, 1 << 63, (1i128 << 64) - 1, 1 << 64, (1i128 << 64) + 1, LIMIT - 1, LIMIT];
    for a in edges { for b in edges { for x in edges { for fee in [0, 1, 30, 9_999, 10_000] {
        assert_eq!(c.quote(&a, &b, &x, &fee), exact(&e, a, b, x, fee), "{a} {b} {x} {fee}");
    } } } }
    let mut s: u128 = 0x9e37_79b9_7f4a_7c15_f39c_c060_5ced_c835;
    let mut rnd = move || { s ^= s << 13; s ^= s >> 7; s ^= s << 17; s };
    for _ in 0..30_000 {
        let mut n = || { let bits = rnd() % 110 + 1; (rnd() % (1u128 << bits)) as i128 + 1 };
        let (a, b, x) = (n(), n(), n());
        let fee = (n() % 10_001) as u32;
        assert_eq!(c.quote(&a, &b, &x, &fee), exact(&e, a, b, x, fee), "{a} {b} {x} {fee}");
    }
}

#[test]
fn quote_errors() {
    let (_, c) = setup();
    for bad in [0, -1, i128::MIN, -(1i128 << 70)] {
        for other in [1, LIMIT + 1, i128::MAX, bad] {
            assert_eq!(c.try_quote(&bad, &other, &other, &30), Err(Ok(Error::BadInput)));
            assert_eq!(c.try_quote(&other, &bad, &other, &30), Err(Ok(Error::BadInput)));
            assert_eq!(c.try_quote(&other, &other, &bad, &30), Err(Ok(Error::BadInput)));
        }
    }
    for big in [LIMIT + 1, i128::MAX, 1i128 << 126] {
        assert_eq!(c.try_quote(&big, &1, &1, &0), Err(Ok(Error::TooBig)));
        assert_eq!(c.try_quote(&1, &big, &1, &10_000), Err(Ok(Error::TooBig)));
        assert_eq!(c.try_quote(&1, &1, &big, &30), Err(Ok(Error::TooBig)));
        assert_eq!(c.try_quote(&1, &1, &big, &10_001), Err(Ok(Error::BadInput)));
    }
    assert_eq!(c.try_quote(&1, &1, &1, &10_001), Err(Ok(Error::BadInput)));
    assert_eq!(c.try_quote(&1, &1, &1, &u32::MAX), Err(Ok(Error::BadInput)));
}

#[test]
fn primes_match_a_sieve() {
    let (_, c) = setup();
    let mut sieve = [true; 3001];
    let mut count = 0;
    for n in 0..=3000usize {
        if n < 2 { sieve[n] = false }
        if sieve[n] { count += 1; for m in (n * n..=3000).step_by(n) { sieve[m] = false } }
        if n < 200 || n % 97 == 0 || n == 3000 { assert_eq!(c.primes(&(n as u32)), count, "{n}") }
    }
    assert_eq!(c.primes(&10_000), 1229);
}

#[test]
fn wrong_types_fail() {
    let (e, c) = setup();
    let ok: [Val; 4] = [5i128.into_val(&e), 5i128.into_val(&e), 5i128.into_val(&e), 5u32.into_val(&e)];
    let junk: [Val; 9] = [().into_val(&e), true.into_val(&e), 5u64.into_val(&e), 5i64.into_val(&e), 5i32.into_val(&e), 5u128.into_val(&e), u128::MAX.into_val(&e),
        Symbol::new(&e, "x").into_val(&e), U256::from_u32(&e, 5).into_val(&e)];
    let call = |f: &str, a: Vec<Val>| e.try_invoke_contract::<Val, soroban_sdk::Error>(&c.address, &Symbol::new(&e, f), a);
    assert!(call("quote", Vec::from_array(&e, ok)).is_ok());
    for j in junk.iter().chain(&ok) {
        for i in 0..4 {
            let same = if i < 3 { i128::try_from_val(&e, j).is_ok() } else { u32::try_from_val(&e, j).is_ok() };
            if same { continue }
            let mut a = ok;
            a[i] = *j;
            assert!(call("quote", Vec::from_array(&e, a)).is_err());
        }
        if u32::try_from_val(&e, j).is_err() { assert!(call("primes", vec![&e, *j]).is_err()) }
    }
    for f in ["blood_alloc", "is_prime", "memory"] { assert!(call(f, vec![&e, ok[3]]).is_err()) }
}

#[test]
fn costs() {
    let (e, c) = setup();
    let show = |what: &str| { let r = e.cost_estimate().resources(); println!("{what}: cpu {} mem {}", r.instructions, r.mem_bytes) };
    c.primes(&0); show("primes 0");
    c.primes(&2000); show("primes 2000");
    c.primes(&10_000); show("primes 10000");
    c.quote(&1000, &1000, &100, &30); show("quote small");
    c.quote(&(LIMIT - 1), &(LIMIT - 3), &(LIMIT - 5), &30); show("quote big");
    c.quote(&(1 << 70), &(1 << 72), &(1 << 60), &30); show("quote mid");
}
