"""Plants one bug at a time in the token, in each language, and records what notices.

Usage: token_bugs.py LANG WORKDIR   (needs soro, blood, cargo and stellar on PATH)
Layers: the compiler, then the language's own checkers, then the judge in ../harness.
The judge is there to prove each bug is real; it's not credited to any language.
"""
import json, os, re, shutil, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TTL = {
    "rust": "    env.storage().persistent().extend_ttl(of, TTL_THRESHOLD, TTL_EXTEND_TO);\n",
    "soro": "        extend balances[user] to TTL_EXTEND_TO threshold TTL_THRESHOLD\n",
    "blood": "    soroban.Write.keep_alive(key, .Persistent, TTL_THRESHOLD, TTL_EXTEND_TO)\n",
}
# name -> {lang: [(old, new), ...]}. A language is missing when the bug can't be written in it.
BUGS = {
    "transfer never asks for a signature": {
        "rust": [("        from.require_auth();\n", "")],
        "soro": [("        auth from\n", "")],
        "blood": [("    let sender = soroban.authorize(from)\n", ""), ("debit(sender, amount)?", "debit(from, amount)?")]},
    "transfer asks the receiver to sign": {
        "rust": [("from.require_auth()", "to.require_auth()")],
        "soro": [("auth from\n", "auth to\n")],
        "blood": [("let sender = soroban.authorize(from)", "let sender = soroban.authorize(to)")]},
    "anyone can mint": {
        "rust": [("        admin.require_auth();\n", "")],
        "soro": [("        auth (read owner else trap)\n", "")],
        "blood": [("    let _ = soroban.authorize(admin())\n", "")]},
    "no overdraft check": {
        "rust": [("        if held < amount {\n            return Err(Error::InsufficientBalance);\n        }\n", "")],
        "soro": [("        check held >= amount else InsufficientBalance\n", "")],
        "blood": [("    if held.less_than(amount) { fail .InsufficientBalance }\n", "")]},
    "negative transfers allowed": {
        "rust": [("        from.require_auth();\n        if amount < 0 {\n            return Err(Error::NegativeAmount);\n        }\n", "        from.require_auth();\n")],
        # `credit` computes MAX - amount, which traps when amount is negative, so removing the check alone lets no money move.
        "soro": [("        auth from\n        check amount >= 0i128 else NegativeAmount\n", "        auth from\n"),
                 ("check held <= MAX - amount else Overflow", "check amount < 0i128 || held <= MAX - amount else Overflow")],
        "blood": [("    let sender = soroban.authorize(from)\n    if amount.is_negative() { fail .NegativeAmount }\n", "    let sender = soroban.authorize(from)\n")]},
    "sending to yourself creates money": {
        "rust": [("        set_balance(&env, &from, held.checked_sub(amount).ok_or(Error::Overflow)?);\n        credit(&env, &to, amount)?;\n",
                  "        let other = Self::balance(env.clone(), to.clone());\n        set_balance(&env, &from, held - amount);\n        set_balance(&env, &to, other.checked_add(amount).ok_or(Error::Overflow)?);\n")],
        "soro": [("        set_balance(from, held - amount)\n        credit(to, amount)\n",
                  "        let other = balance(to)\n        check other <= MAX - amount else Overflow\n        set_balance(from, held - amount)\n        set_balance(to, other + amount)\n")],
        "blood": [("    debit(sender, amount)?\n    credit(to, amount)?\n",
                   "    let other = balance(to)\n    debit(sender, amount)?\n    let next = try { other.add(amount)? } catch { soroban.Overflow {} => fail .Overflow }\n    set_balance(to, next)\n")]},
    "reading a balance writes storage": {
        "rust": [("        env.storage().persistent().get(&of).unwrap_or(0)\n", "        let held = env.storage().persistent().get(&of).unwrap_or(0);\n        env.storage().persistent().set(&of, &held);\n        held\n")],
        "soro": [("-> i128 { return read balances[of] ?? 0i128 }", "-> i128 {\n        let held = read balances[of] ?? 0i128\n        write balances[of] = held\n        return held\n    }")],
        "blood": [("        .Some(v) => soroban.I128.decode(v)\n        .None => soroban.I128.zero()\n    }\n",
                   "        .Some(v) => soroban.I128.decode(v)\n        .None => {\n            soroban.Write.put(soroban.Val.from_address(of), soroban.I128.zero().encode(), .Persistent)\n            soroban.I128.zero()\n        }\n    }\n")]},
    "balances never have their lifetime extended": {l: [(t, "")] for l, t in TTL.items()},
    "balances kept in temporary storage": {
        "rust": [("persistent().set(of", "temporary().set(of"), ("persistent().extend_ttl(of", "temporary().extend_ttl(of"), ("persistent().get(&of)", "temporary().get(&of)")],
        "soro": [("persistent balances[", "temporary balances[")],
        "blood": [("soroban.Val.from_address(of), .Persistent)", "soroban.Val.from_address(of), .Temporary)"), ("amount.encode(), .Persistent)", "amount.encode(), .Temporary)"), ("keep_alive(key, .Persistent", "keep_alive(key, .Temporary")]},
    "a balance is stored as the wrong type": {
        "rust": [("persistent().set(of, &amount)", "persistent().set(of, &(amount as u64))")],
        "soro": [("write balances[user] = amount\n", "write balances[user] = amount as u64\n")],
        "blood": [("soroban.Write.put(key, amount.encode(), .Persistent)", "soroban.Write.put(key, soroban.Val.from_u32(7), .Persistent)")]},
    "a new field reuses the admin's storage key": {
        "rust": [("        credit(&env, &to, amount)?;\n        env.storage().instance().extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);\n        #[allow(deprecated)]\n        env.events().publish((symbol_short!(\"mint\")",
                  "        credit(&env, &to, amount)?;\n        env.storage().instance().set(&symbol_short!(\"admin\"), &amount);\n        env.storage().instance().extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);\n        #[allow(deprecated)]\n        env.events().publish((symbol_short!(\"mint\")")],
        "soro": [("    instance owner: Address key 'admin'\n", "    instance owner: Address key 'admin'\n    instance last: i128 key 'admin'\n"),
                 ("        emit(topics: ['mint', to]", "        write last = amount\n        emit(topics: ['mint', to]")],
        "blood": [("priv const MINT:", "priv const LAST: soroban.Val = soroban.Val.symbol(\"admin\")\npriv const MINT:"),
                  ("    soroban.Events.publish([MINT,", "    soroban.Write.put(LAST, amount.encode(), .Instance)\n    soroban.Events.publish([MINT,")]},
    "a failed credit is ignored, so money vanishes": {
        "rust": [("        credit(&env, &to, amount)?;\n        env.storage().instance().extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);\n        #[allow(deprecated)]\n        env.events().publish((symbol_short!(\"transfer\")",
                  "        credit(&env, &to, amount);\n        env.storage().instance().extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);\n        #[allow(deprecated)]\n        env.events().publish((symbol_short!(\"transfer\")")],
        "blood": [("    debit(sender, amount)?\n    credit(to, amount)?\n", "    debit(sender, amount)?\n    credit(to, amount)\n")]},
    "the transfer event names the wrong people": {
        "rust": [("(symbol_short!(\"transfer\"), from, to)", "(symbol_short!(\"transfer\"), to, from)")],
        "soro": [("['transfer', from, to]", "['transfer', to, from]")],
        "blood": [("[TRANSFER, soroban.Val.from_address(from), soroban.Val.from_address(to)]", "[TRANSFER, soroban.Val.from_address(to), soroban.Val.from_address(from)]")]},
}


def run(cmd, cwd, **env):
    r = subprocess.run(cmd, cwd=cwd, env={**os.environ, **env}, capture_output=True, text=True, shell=isinstance(cmd, str))
    return r.returncode == 0, r.stdout + r.stderr


def soro_review(audit):
    """Audit findings with the function they belong to, so one function can't hide another's."""
    assert "static review, not proofs" in audit, "soro audit did not run:\n" + audit
    entry, found = "contract", []
    for line in audit.splitlines():
        if m := re.match(r"\d+:\d+: entry (\w+)", line): entry = m[1]
        elif m := re.match(r"\s*(review .*)", line): found.append(f"{entry}: {m[1]}")
    return {f"{f} (x{found[:i].count(f) + 1})" if found[:i].count(f) else f for i, f in enumerate(found)}  # A repeat counts as new.


def blood_lint(package, src):
    """Lint findings as (rule, function, message). Findings about a whole function have no file path, so read the JSON."""
    r = subprocess.run(["blood", "lint", package, "--json"], cwd=src, capture_output=True, text=True)
    assert r.returncode == 0, "blood lint did not run:\n" + r.stdout + r.stderr
    return {f"{f['rule']}: {f['def_name']}: {f['message']}" for f in json.loads(r.stdout)["findings"]}


def judge(wasm_dir):
    ok, out = run(["cargo", "test", "--manifest-path", str(ROOT / "harness/Cargo.toml"), "--test", "token", "--no-fail-fast"],
                  ROOT, LANGS=LANG, WASM_DIR=str(wasm_dir))
    return ok, re.findall(r"^test (\w+) \.\.\. FAILED", out, re.M)


def build(src, wasm):
    """Returns (compiled, complaint, checker findings)."""
    if LANG == "rust":
        ok, out = run(["stellar", "contract", "build", "--manifest-path", str(src / "Cargo.toml"), "--out-dir", str(src / "out"), "--optimize"], src)
        if ok: shutil.copy(src / "out/token.wasm", wasm)
        # On the native target, as most projects run it: SDK 30 refuses a wasm build outside the Stellar CLI.
        lint_ok, lint = run(["cargo", "clippy", "--release", "--all-targets"], src)
        assert lint_ok or not ok, "clippy did not run:\n" + lint[-800:]
        noise = re.compile(r"generated \d+ warning|build failed")
        return ok, out, sorted({l for l in re.findall(r"^(?:warning|error)(?:\[\w+\])?: (.*)$", out + lint, re.M) if not noise.search(l)})
    if LANG == "soro":
        ok, out = run(["soro", "build", "token.soro", "--out", str(wasm)], src)
        if not ok: return ok, out, []  # The audit and verify also need a contract that compiles.
        _, audit = run(["soro", "audit", "token.soro"], src)
        vok, verify = run(["soro", "verify", "token.soro", "--quick"], src)
        assert "generated calls" in verify and (vok or re.search("violated|refuted", verify)), "soro verify did not run:\n" + verify
        return ok, out, sorted(soro_review(audit) | (set() if vok else {"verify --quick: " + l for l in verify.splitlines() if re.search("violated|refuted", l)}))
    ok, out = run(["blood", "check"], src)
    if not ok: return ok, out, []
    found = blood_lint("token", src)
    ok, out = run(["sh", "build.sh", "token"], src)
    if ok: shutil.copy(src / "build/token.wasm", wasm)
    return ok, out, sorted(found)


def main():
    shutil.rmtree(WORK, ignore_errors=True)
    base = {"rust": ROOT / "rust/token", "soro": ROOT / "soro/token", "blood": ROOT / "blood"}[LANG]
    main_file = {"rust": "src/lib.rs", "soro": "token.soro", "blood": "token/token.blood"}[LANG]
    src = WORK / "src"
    shutil.copytree(base, src, ignore=shutil.ignore_patterns("target", "build", ".blood", "*.test.soro"))
    clean = (src / main_file).read_text()
    rows, baseline = [], None
    for name, edits in [("(no bug)", {LANG: []})] + list(BUGS.items()):
        if LANG not in edits:
            rows.append({"bug": name, "caught": "can't be written"}); continue
        text = clean
        for old, new in edits[LANG]:
            assert text.count(old) == 1, f"{name}: {text.count(old)} matches for {old!r}"
            text = text.replace(old, new)
        (src / main_file).write_text(text)
        wasms = WORK / "wasm"; shutil.rmtree(wasms, ignore_errors=True); wasms.mkdir()
        shutil.copy(ROOT / "build/token-rust.wasm", wasms)
        compiled, out, found = build(src, wasms / f"token-{LANG}.wasm")
        if baseline is None:
            assert compiled, "the correct contract must build:\n" + out
            baseline = found
        new = [f for f in found if f not in baseline]
        row = {"bug": name, "caught": "compiler" if not compiled else "checker" if new else "nothing", "detail": new}
        if not compiled:
            row["detail"] = [l for l in out.splitlines() if re.search(r"error|cannot|expected|collid|duplicate|:\d+:", l)][:3] or out.splitlines()[:3]
        else:
            ok, failed = judge(wasms)
            row["judge"] = "passes" if ok else ", ".join(failed) or "FAILED"
        rows.append(row)
        print(f"{row['caught']:16} | {name} | judge: {row.get('judge', '-')} | {row['detail']}", flush=True)
    (WORK / "result.json").write_text(json.dumps(rows, indent=1))


if __name__ == "__main__":
    LANG, WORK = sys.argv[1], Path(sys.argv[2]).resolve() / sys.argv[1]
    main()
