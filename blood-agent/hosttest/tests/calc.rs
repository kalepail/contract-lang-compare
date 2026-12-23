use num_bigint::BigInt;
use soroban_sdk::{Env, IntoVal, InvokeError, Symbol, Val, Vec};

mod calc {
    soroban_sdk::contractimport!(file = "../build/calc.wasm");
}
use calc::{Client, Error, WASM};

fn client<'a>() -> Client<'a> {
    let env = Env::default();
    env.cost_estimate().budget().reset_unlimited();
    let id = env.register(WASM, ());
    Client::new(&env, &id)
}

fn exact(rin: i128, rout: i128, a: i128, fee: u32) -> i128 {
    let net = BigInt::from(a) * (10_000 - fee);
    let q: BigInt = (&net * BigInt::from(rout)) / (BigInt::from(rin) * 10_000 + &net);
    q.try_into().unwrap()
}

const TOP: i128 = 1 << 110;

#[test]
fn quote_is_exact() {
    let c = client();
    let mut x = 0x9e3779b97f4a7c15u128;
    let mut next = || {
        x = x.wrapping_mul(0xda942042e4dd58b5_u128).wrapping_add(0x9e3779b97f4a7c15f39cc0605cedc835);
        x ^ (x >> 64)
    };
    let mut num = |n: u128| -> i128 {
        let _ = n;
        match next() % 6 {
            0 => TOP - (next() % 3) as i128,
            1 => 1 + (next() % 3) as i128,
            2 => ((1i128 << (next() % 110)) + (next() % 3) as i128 - 1).clamp(1, TOP),
            _ => ((next() % TOP as u128) >> (next() % 110)) as i128 + 1,
        }
    };
    for i in 0..20_000u128 {
        let (a, b, d) = (num(i), num(i), num(i));
        let fee = [0, 1, 30, 9_999, 10_000, (num(i) % 10_001) as u32][(i % 6) as usize];
        assert_eq!(c.quote(&a, &b, &d, &fee), exact(a, b, d, fee), "{a} {b} {d} {fee}");
    }
    assert_eq!(c.quote(&TOP, &TOP, &TOP, &0), TOP / 2);
    assert_eq!(c.quote(&1, &TOP, &TOP, &0), exact(1, TOP, TOP, 0));
}

#[test]
fn quote_errors_in_order() {
    let c = client();
    for bad in [0, -1, i128::MIN, i64::MIN as i128] {
        assert_eq!(c.try_quote(&bad, &(TOP + 1), &1, &0), Err(Ok(Error::BadInput)));
        assert_eq!(c.try_quote(&(TOP + 1), &bad, &1, &0), Err(Ok(Error::BadInput)));
        assert_eq!(c.try_quote(&1, &(TOP + 1), &bad, &0), Err(Ok(Error::BadInput)));
    }
    for fee in [10_001, u32::MAX] {
        assert_eq!(c.try_quote(&(TOP + 1), &1, &1, &fee), Err(Ok(Error::BadInput)));
    }
    for big in [TOP + 1, i128::MAX, 1 << 111] {
        assert_eq!(c.try_quote(&big, &1, &1, &0), Err(Ok(Error::TooBig)));
        assert_eq!(c.try_quote(&1, &big, &1, &10_000), Err(Ok(Error::TooBig)));
        assert_eq!(c.try_quote(&1, &1, &big, &0), Err(Ok(Error::TooBig)));
    }
}

#[test]
fn primes_match_a_sieve() {
    let c = client();
    let mut composite = [false; 3_001];
    let mut count = 0;
    assert_eq!((c.primes(&0), c.primes(&1)), (0, 0));
    for k in 2..=3_000usize {
        if !composite[k] {
            count += 1;
            (k * k..=3_000).step_by(k).for_each(|m| composite[m] = true);
        }
        if k < 400 || k > 2_950 {
            assert_eq!(c.primes(&(k as u32)), count);
        }
    }
    assert_eq!(c.primes(&100_000), 9_592);
}

#[test]
fn wrong_types_fail() {
    let c = client();
    let e = &c.env;
    let call = |name: &str, args: &[Val]| {
        e.try_invoke_contract::<Val, InvokeError>(&c.address, &Symbol::new(e, name), Vec::from_slice(e, args))
    };
    let ok: [Val; 4] = [7i128.into_val(e), 7i128.into_val(e), 7i128.into_val(e), 7u32.into()];
    assert!(call("quote", &ok).is_ok());
    let junk: [Val; 8] = [
        ().into(), true.into(), 7i32.into(), 7u64.into_val(e), 7i64.into_val(e), 7u128.into_val(e), u128::MAX.into_val(e),
        Symbol::new(e, "a").to_val(),
    ];
    for j in junk {
        assert!(call("primes", &[j]).is_err());
        for i in 0..4 {
            let mut args = ok;
            args[i] = j;
            assert!(call("quote", &args).is_err());
        }
    }
    assert!(call("quote", &[ok[3], ok[0], ok[0], ok[3]]).is_err());
    assert!(call("quote", &[ok[0], ok[0], ok[0], ok[0]]).is_err());
    assert!(call("primes", &[ok[0]]).is_err());
}

#[test]
fn cost() {
    let c = client();
    c.quote(&(1 << 100), &(1 << 100), &(1 << 90), &30);
    println!("quote big: cpu {}", c.env.cost_estimate().resources().instructions);
    c.quote(&1_000_000, &1_000_000, &1_000, &30);
    println!("quote small: cpu {}", c.env.cost_estimate().resources().instructions);
    for n in [1, 1_000, 10_000] {
        c.primes(&n);
        println!("primes {n}: cpu {}", c.env.cost_estimate().resources().instructions);
    }
}
