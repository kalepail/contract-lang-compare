"""Would Rust's test snapshots notice the planted bugs, and stay quiet on harmless edits?

Usage: rust_snapshots.py WORKDIR   (needs cargo on PATH)
After every test, soroban-sdk writes the ledger, the authorizations and the last call's events to
test_snapshots/. Stellar's docs say to commit those files and look out for unexpected changes:
https://developers.stellar.org/docs/build/guides/testing/differential-tests-with-test-snapshots
Like Soro's audit lock, that compares against a version someone already approved. Unlike the lock it needs
calls to run, so this makes the calls in ../soro-best/*/calls.test.soro, checks none of them, and keeps a
snapshot after each one.
"""
import json, re, shutil, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "bugs"))
from token_bugs import BUGS as TOKEN

WORK, WORKERS = Path(sys.argv[1]).resolve() / "rust-snapshots", 4
BUGS = {"token": TOKEN, "escrow": json.loads((ROOT / "bugs/escrow_bugs.json").read_text())}
SOURCE = {"token": ROOT / "rust/token/src/lib.rs", "escrow": ROOT / "rust-agent/escrow/src/lib.rs"}

COMMON = """
extern crate std;
use super::*;
use soroban_sdk::testutils::{Address as _, Ledger as _};

const MAX: i128 = i128::MAX;

/// Runs a script once for each of its calls, stopping after that call. Each run ends in a snapshot.
struct Steps { left: u32 }
impl Steps {
    fn call<T>(&mut self, f: impl FnOnce() -> T) {
        if self.left > 0 { self.left -= 1; let _ = f(); }
    }
}
fn each_call(script: impl Fn(&mut Steps)) {
    for n in 1.. {
        let mut steps = Steps { left: n };
        script(&mut steps);
        if steps.left > 0 { return; }
    }
}
"""
WORLD = {
    "token": """
fn world() -> (Env, TokenClient<'static>, [Address; 7]) {
    let env = Env::default();
    let who = [0; 7].map(|_| Address::generate(&env)); // who[1] is the admin
    env.mock_all_auths();
    let id = env.register(Token, (who[1].clone(),));
    (env.clone(), TokenClient::new(&env, &id), who)
}
""",
    "escrow": """
use soroban_sdk::token::StellarAssetClient;
fn world(funded: &[(usize, i128)]) -> (Env, EscrowContractClient<'static>, [Address; 7]) {
    let env = Env::default();
    let who = [0; 7].map(|_| Address::generate(&env)); // who[6] is the arbiter
    env.mock_all_auths();
    let token = env.register_stellar_asset_contract_v2(Address::generate(&env)).address();
    for (i, amount) in funded { StellarAssetClient::new(&env, &token).mint(&who[*i], amount); }
    let id = env.register(EscrowContract, (token, who[6].clone()));
    (env.clone(), EscrowContractClient::new(&env, &id), who)
}
fn at(env: &Env, sequence: u32, timestamp: u64) {
    env.ledger().set_sequence_number(sequence);
    env.ledger().set_timestamp(timestamp);
}
"""}
# Scripts: mint/open/... are calls; "at" sets the ledger and "deny" removes every signature.
SCRIPTS = {
    "token": {
        "two_users": "mint 2 1000; mint 3 500; mint 2 7; mint 3 0; transfer 2 3 300; transfer 3 2 1; transfer 3 2 0; balance 2; balance 3; balance 4",
        "self_transfer": "mint 2 100; transfer 2 2 40; transfer 2 2 100; transfer 2 2 0; transfer 2 3 100; transfer 2 3 0; transfer 5 6 0; balance 2",
        "admin_pays_too": "mint 1 50; transfer 1 2 20; transfer 2 1 5; balance 1",
        "large_amounts": "mint 2 MAX; transfer 2 3 18446744073709551616; transfer 2 2 1; transfer 3 2 18446744073709551616",
        "should_fail": "mint 2 10; mint 3 MAX; mint 2 -1; mint 3 1; transfer 2 3 -1; transfer 2 3 11; transfer 2 3 1; transfer 2 2 11; transfer 4 2 1; transfer 2 4 10",
        "no_signature": "mint 2 10; deny; mint 2 1; transfer 2 3 1; balance 2"},
    "escrow": {
        "every_ending": "fund 2 1000; fund 3 1000; at 10 1000; open 2 3 100 2000; open 3 2 50 3000; open 2 3 1 1001; open 2 2 10 5000; open 3 2 20 18446744073709551615; get 0; release 0; get 0; at 20 3000; refund 1; get 1; refund 2; resolve 3 true; get 3; resolve 4 false; get 4; open 3 2 5 3001; release 5",
        "other_parties": "fund 4 MAX; at 10 1; open 4 5 170141183460469231731687303715884105726 2; open 4 5 1 2; resolve 1 true; resolve 0 false",
        "should_fail": "fund 2 1000; at 10 1000; open 2 3 0 2000; open 2 3 -5 2000; open 2 3 5 1000; open 2 3 5 999; open 2 3 5 0; open 2 3 1001 2000; get 0; release 0; refund 0; resolve 0 true; open 2 3 5 2000; open 2 3 6 2000; open 2 3 7 2000; refund 0; at 11 1999; refund 0; release 0; at 12 2000; release 0; refund 0; resolve 0 false; refund 1; release 1; refund 1; resolve 1 true; resolve 2 false; release 2; refund 2; resolve 2 false; get 3",
        "no_signature": "fund 2 1000; at 10 1000; open 2 3 5 2000; deny; open 2 3 5 2000; release 0; resolve 0 true; get 0; at 11 2000; refund 0"},
}
PEOPLE = {"mint": 1, "transfer": 2, "balance": 1, "open": 2}  # How many leading arguments are people.
TTL = "        env.storage().instance().extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);\n"
# The same edits as in soro_lock.py. "A comment" and "a doc comment" can't change what a call does, so they're left out.
SAME = {
    "token": {
        "rename a local": [("let held = Self::balance", "let had = Self::balance"), ("if held < amount", "if had < amount"), ("held.checked_sub", "had.checked_sub")],
        "inline a helper": [("let held = Self::balance(env.clone(), from.clone());", "let held: i128 = env.storage().persistent().get(&from).unwrap_or(0);")],
        "write a check another way": [("if held < amount {", "if !(held >= amount) {")],
        "renew the instance earlier": [("        from.require_auth();\n", TTL + "        from.require_auth();\n"),
                                       (TTL + "        #[allow(deprecated)]\n        env.events().publish((symbol_short!(\"transfer\")", "        #[allow(deprecated)]\n        env.events().publish((symbol_short!(\"transfer\")")]},
    "escrow": {
        "rename a local": [("let id: u64 = env", "let fresh: u64 = env"), ("&(id + 1)", "&(fresh + 1)"), ("save(&env, id, &escrow);\n        token", "save(&env, fresh, &escrow);\n        token"), ("Open { id, amount }", "Open { id: fresh, amount }"), ("Ok(id)", "Ok(fresh)")],
        "rename a field, keeping its key": [("const ARBITER: Symbol", "const JUDGE: Symbol"), ("set(&ARBITER,", "set(&JUDGE,"), ("get(&ARBITER)", "get(&JUDGE)")],
        "inline a helper": [("        let escrow = load_open(&env, id)?;\n        escrow.buyer", "        let escrow = Self::get(env.clone(), id)?;\n        if escrow.state != OPEN {\n            return Err(Error::NotOpen);\n        }\n        escrow.buyer")],
        "write a check another way": [("if escrow.state != OPEN {", "if !(escrow.state == OPEN) {")],
        "read the token id earlier": [("    save(env, id, &escrow);\n    let amount", "    let token = token(env);\n    save(env, id, &escrow);\n    let amount"), ("    token(env).transfer(&env.current", "    token.transfer(&env.current")]},
}
# Correct edits that do change what the contract does, so a review is right.
CHANGED = {
    "token": {"add a read-only function": [("    pub fn balance(", "    pub fn admin(env: Env) -> Address {\n        env.storage().instance().get(&symbol_short!(\"admin\")).unwrap()\n    }\n\n    pub fn balance(")],
              "renew for 60 days": [("TTL_EXTEND_TO: u32 = 535_680", "TTL_EXTEND_TO: u32 = 1_036_800")]},
    "escrow": {"add a read-only function": [("    pub fn get(", "    pub fn count(env: Env) -> u64 {\n        env.storage().instance().get(&NEXT_ID).unwrap_or(0)\n    }\n\n    pub fn get(")],
               "renew for 60 days": [("LIFETIME: u32 = 31 * DAY", "LIFETIME: u32 = 60 * DAY")],
               "swap two checks, and so which error comes first": [
                   ("        if amount <= 0 {\n            return Err(Error::BadAmount);\n        }\n        if deadline <= env.ledger().timestamp() {\n            return Err(Error::BadDeadline);\n        }\n",
                    "        if deadline <= env.ledger().timestamp() {\n            return Err(Error::BadDeadline);\n        }\n        if amount <= 0 {\n            return Err(Error::BadAmount);\n        }\n")]},
}


def rust_test(contract, name, script):
    lines, funded = [], []
    for step in script.split("; "):
        call, *args = step.split()
        if call == "fund": funded.append(f"({args[0]}, {args[1]})")
        elif call == "at": lines.append(f"at(&env, {args[0]}, {args[1]});")
        elif call == "deny": lines.append("env.set_auths(&[]);")
        else:
            values = [f"&who[{a}]" if i < PEOPLE.get(call, 0) else f"&{a}" for i, a in enumerate(args)]
            lines.append(f"s.call(|| c.try_{call}({', '.join(values)}));")
    world = f"world(&[{', '.join(funded)}])" if contract == "escrow" else "world()"
    return f"#[test]\nfn {name}() {{\n    each_call(|s| {{\n        let (env, c, who) = {world};\n        let _ = &env;\n        " + "\n        ".join(lines) + "\n    });\n}\n"


def snapshots(worker, contract, edits):
    """Returns every snapshot the scripts write."""
    src = WORK / f"{worker}"
    (src / "src").mkdir(parents=True, exist_ok=True)
    for f in ("Cargo.toml", "Cargo.lock"): shutil.copy(ROOT / "rust-agent/escrow" / f, src)
    shutil.copy(ROOT / "rust-toolchain.toml", src)
    text = SOURCE[contract].read_text()
    for old, new in edits:
        assert text.count(old) == 1, f"{text.count(old)} matches for {old!r}"
        text = text.replace(old, new)
    (src / "src/lib.rs").write_text(text.replace("#[cfg(test)]\nmod test;\n", "") + "\n#[cfg(test)]\nmod calls;\n")
    (src / "src/calls.rs").write_text(COMMON + WORLD[contract] + "\n".join(rust_test(contract, n, s) for n, s in SCRIPTS[contract].items()))
    out = src / "test_snapshots"
    shutil.rmtree(out, ignore_errors=True)
    r = subprocess.run(["cargo", "test", "--offline"], cwd=src, capture_output=True, text=True)
    passed = re.search(r"test result: ok\. (\d+) passed", r.stdout)
    assert passed and int(passed[1]) == len(SCRIPTS[contract]), r.stdout[-1500:] + r.stderr[-2500:]
    files = {str(p.relative_to(out)): p.read_text() for p in out.rglob("*.json")}
    calls = sum(step.split()[0] not in ("fund", "at", "deny") for s in SCRIPTS[contract].values() for step in s.split("; "))
    assert len(files) >= calls, f"only {len(files)} snapshots for {calls} calls"
    return files


jobs = [(c, title, name, edits) for c in SOURCE for title, group in [
    ("", {"(no edit)": [], "(no edit, again)": []}), ("bugs", {n: b["rust"] for n, b in BUGS[c].items()}),
    ("edits that change nothing", SAME[c]), ("correct changes", CHANGED[c])] for name, edits in group.items()]
shutil.rmtree(WORK, ignore_errors=True)
size = -(-len(jobs) // WORKERS)
snapshots(0, *[(c, e) for c, _, _, e in jobs][0])
for w in range(1, WORKERS): shutil.copytree(WORK / "0", WORK / str(w))  # So the dependencies compile once.
with ThreadPoolExecutor(WORKERS) as pool:
    parts = pool.map(lambda w: [snapshots(w, c, e) for c, _, _, e in jobs[w * size:(w + 1) * size]], range(WORKERS))
    results = list(zip(jobs, (files for part in parts for files in part)))
for c in SOURCE:
    clean = next(files for (k, _, name, _), files in results if k == c and name == "(no edit)")
    print(f"{c}: {len(clean)} snapshots")
    for title in ("", "bugs", "edits that change nothing", "correct changes"):
        rows = [(name, sorted(f for f in files.keys() | clean.keys() if files.get(f) != clean.get(f))) for (k, t, name, _), files in results if (k, t) == (c, title)]
        for name, changed in rows: print(f"  {'CHANGED' if changed else 'same   '} | {name} | {len(changed)} files")
        if title: print(f"-- {c}, {title}: snapshots changed for {sum(bool(ch) for _, ch in rows)} of {len(rows)}")
        else: assert not any(ch for _, ch in rows), "snapshots differ without any edit"
    print()
