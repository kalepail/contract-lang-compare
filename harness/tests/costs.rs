//! What each call costs, as the host meters it. Prints a table; asserts nothing.
//! LANGS=rusttemplate,rusttuned,soro,blood cargo test --test costs -- --nocapture
mod common;
use common::*;
use soroban_sdk::testutils::{Address as _, Ledger as _};
use soroban_sdk::{token::StellarAssetClient, vec as vals, Address, Env, IntoVal, Val};

type Rows = Vec<(&'static str, i64, i64)>;

fn note(env: &Env, rows: &mut Rows, what: &'static str) {
    let r = env.cost_estimate().resources();
    rows.push((what, r.instructions, r.mem_bytes));
}

fn token(lang: &str) -> Rows {
    let env = env();
    let id = env.register(wasm("token", lang).as_slice(), (Address::generate(&env),));
    let (a, b) = (Address::generate(&env).to_val(), Address::generate(&env).to_val());
    let mut rows = vec![];
    let send = |n: i128| call::<()>(&env, &id, "transfer", vals![&env, a, b, n.into_val(&env)]).unwrap();
    call::<()>(&env, &id, "mint", vals![&env, a, 1000i128.into_val(&env)]).unwrap();
    note(&env, &mut rows, "mint");
    send(10);
    send(10);
    note(&env, &mut rows, "transfer");
    call::<i128>(&env, &id, "balance", vals![&env, a]).unwrap();
    note(&env, &mut rows, "balance");
    rows
}

fn escrow(lang: &str) -> Rows {
    let env = env();
    env.ledger().set_timestamp(1000);
    let token = env.register_stellar_asset_contract_v2(Address::generate(&env)).address();
    let id = env.register(wasm("escrow", lang).as_slice(), (token.clone(), Address::generate(&env)));
    let (a, b) = (Address::generate(&env), Address::generate(&env));
    StellarAssetClient::new(&env, &token).mint(&a, &1_000_000);
    let mut rows = vec![];
    let n = |n: u64| -> Val { n.into_val(&env) };
    for _ in 0..4 {
        call::<u64>(&env, &id, "open", vals![&env, a.to_val(), b.to_val(), 500i128.into_val(&env), n(1100)]).unwrap();
    }
    note(&env, &mut rows, "open");
    call::<()>(&env, &id, "release", vals![&env, n(0)]).unwrap();
    call::<()>(&env, &id, "release", vals![&env, n(1)]).unwrap();
    note(&env, &mut rows, "release");
    call::<()>(&env, &id, "resolve", vals![&env, n(2), true.into()]).unwrap();
    note(&env, &mut rows, "resolve");
    env.ledger().set_timestamp(1100);
    call::<()>(&env, &id, "refund", vals![&env, n(3)]).unwrap();
    note(&env, &mut rows, "refund");
    call::<Val>(&env, &id, "get", vals![&env, n(3)]).unwrap();
    note(&env, &mut rows, "get");
    rows
}

fn calc(lang: &str) -> Rows {
    let env = env();
    let id = env.register(wasm("calc", lang).as_slice(), ());
    let mut rows = vec![];
    let wide = |n: i128| -> Val { n.into_val(&env) };
    call::<i128>(&env, &id, "quote", vals![&env, wide(5_000_000), wide(9_000_000), wide(1000), 30u32.into()]).unwrap();
    note(&env, &mut rows, "quote (small)");
    call::<i128>(&env, &id, "quote", vals![&env, wide(1 << 109), wide(1 << 108), wide(1 << 100), 30u32.into()]).unwrap();
    note(&env, &mut rows, "quote (wide)");
    for (n, name) in [(100u32, "primes(100)"), (2000, "primes(2000)")] {
        call::<u32>(&env, &id, "primes", vals![&env, n.into()]).unwrap();
        note(&env, &mut rows, name);
    }
    rows
}

#[test]
fn costs() {
    let langs = langs();
    let only = std::env::var("CONTRACTS").unwrap_or("token,escrow,calc".into());
    for (contract, run) in [("token", token as fn(&str) -> Rows), ("escrow", escrow), ("calc", calc)] {
        if !only.contains(contract) { continue }
        let all: Vec<Rows> = langs.iter().map(|l| run(l)).collect();
        let row = |name: &str, cells: Vec<String>| println!("{name:16}{}", cells.iter().map(|c| format!("{c:>12}")).collect::<String>());
        row(&format!("\n{contract}"), langs.clone());
        row("wasm bytes", langs.iter().map(|l| wasm(contract, l).len().to_string()).collect());
        for i in 0..all[0].len() {
            row(&format!("{} cpu", all[0][i].0), all.iter().map(|r| r[i].1.to_string()).collect());
            row("  memory", all.iter().map(|r| r[i].2.to_string()).collect());
        }
    }
}
