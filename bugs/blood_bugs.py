"""Plants the same bugs in Blood's contracts at two levels and records what stops each one.

Usage: blood_bugs.py default|best token|escrow WORKDIR
default: blood/ (token) and blood-agent/ (escrow), with the edits of token_bugs.py and escrow_bugs.json.
best:    blood-best/, whose SDK was written from specs/ before anyone looked at the bugs.

A bug is stopped if the build fails with an error in the contract itself, if lint reports something in
it that it doesn't report on correct code, or if the SDK gives no way to write it. Lint is read as
JSON and must exit 0; its findings are compared without line numbers, which any edit shifts.
"""
import json, os, re, runpy, shutil, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LEVEL, CONTRACT, WORK = sys.argv[1], sys.argv[2], Path(sys.argv[3]) / f"{sys.argv[1]}-{sys.argv[2]}"

NO_WAY = "can't be written: "
BEST = {
    "token": {
        "transfer never asks for a signature": [("let sender = from.authorize()", "let sender = from")],
        "transfer asks the receiver to sign": [("let sender = from.authorize()", "let sender = to.authorize()")],
        "anyone can mint": [("let admin = ADMIN.get().authorize()", "let admin = ADMIN.get()")],
        "no overdraft check": [(
            "    let left = try { (held ?? soroban.Amount.zero()).minus(amount)? } catch {\n"
            "        soroban.Insufficient {} => { slot.keep(); fail .InsufficientBalance }\n    }\n",
            "    let left = (held ?? soroban.Amount.zero()).minus(amount)\n")],
        "negative transfers allowed": [(
            "    let sender = from.authorize()\n    let amount = asked.amount() ?? fail .NegativeAmount\n",
            "    let sender = from.authorize()\n    let amount = asked\n")],
        "sending to yourself creates money": [(
            "    deposit(sender.permit(), withdraw(sender, amount)?, to)?\n",
            "    let other = balance(to)\n    let Funds { amount: moved } = withdraw(sender, amount)?\n"
            "    let total = other.plus(moved) ?? fail .Overflow\n    let (_, slot) = BALANCES.edit(to)\n"
            "    slot.save(sender.permit(), total)\n")],
        "reading a balance writes storage": [(
            "    BALANCES.get(of) ?? soroban.Amount.zero()\n",
            "    BALANCES.get(of) ?? {\n        BALANCES.insert(soroban.Permit.anyone(), of, soroban.Amount.zero())\n"
            "        soroban.Amount.zero()\n    }\n")],
        "balances never have their lifetime extended": [("soroban.Persistent { lifetime: MONTH }", "soroban.Persistent {}")],
        "balances kept in temporary storage": [("soroban.Persistent<", "soroban.Temporary<"), ("soroban.Persistent {", "soroban.Temporary {")],
        "a balance is stored as the wrong type": [("slot.save(by, total)", "slot.save(by, 7u32)")],
        "a new field reuses the admin's storage key": [
            ("priv const MINT:", 'priv const LAST: soroban.Instance<soroban.Amount> =\n    soroban.Instance { key: soroban.Val.symbol("admin"), lifetime: MONTH }\npriv const MINT:'),
            ("    soroban.publish([MINT,", "    LAST.set(admin.permit(), amount)\n    soroban.publish([MINT,")],
        "a failed credit is ignored, so money vanishes": [("withdraw(sender, amount)?, to)?", "withdraw(sender, amount)?, to)")],
        "the transfer event names the wrong people": [("[TRANSFER, from.to_val(), to.to_val()]", "[TRANSFER, to.to_val(), from.to_val()]")],
    },
    "escrow": {
        "release needs no signature": [("let buyer = o.e.buyer.authorize()", "let buyer = o.e.buyer")],
        "resolve needs no signature": [("ARBITER.get().authorize()", "ARBITER.get()")],
        "resolve is signed by the buyer, not the arbiter": [("ARBITER.get().authorize()", "o.e.buyer.authorize()")],
        "refund allowed one second early": NO_WAY + "the comparison is inside the SDK's `require_passed`, and a Timestamp has no arithmetic",
        "open accepts a deadline of right now": NO_WAY + "the comparison is inside the SDK's `has_passed`, the only test a Timestamp has",
        "open accepts a zero amount": [("asked.positive()", "asked.amount()")],
        "a paid escrow stays open, so it pays twice": [("state: .SellerPaid, ..e", "state: .Open, ..e"), ("state: .BuyerRefunded, ..e", "state: .Open, ..e")],
        "closed escrows aren't rejected": [(
            "    let state: u32 = soroban.Stored.from_val(f[4])\n    if state != State.Open.code() { slot.keep(); fail .NotOpen }\n", "")],
        "resolve pays the wrong side": [("if to_seller {", "if !to_seller {")],
        "the id counter never advances": [("id.next()", "id")],
        "buyer and seller are swapped when stored": [("Escrow { amount, buyer, deadline, seller, state: .Open }", "Escrow { amount, buyer: seller, deadline, seller: buyer, state: .Open }")],
        "escrow lifetime is never extended": [("soroban.Persistent { lifetime: MONTH }", "soroban.Persistent {}")],
        "escrows kept in temporary storage": [("soroban.Persistent<", "soroban.Temporary<"), ("soroban.Persistent {", "soroban.Temporary {")],
        "a refund is announced as a release": [("[REFUND, id", "[RELEASE, id")],
    },
}


def bugs():
    if CONTRACT == "token":
        planted = runpy.run_path(str(ROOT / "bugs/token_bugs.py"))["BUGS"]
    else:
        planted = json.loads((ROOT / "bugs/escrow_bugs.json").read_text())
    if LEVEL == "best":
        assert set(BEST[CONTRACT]) == set(planted), "a bug is missing"
        return {name: BEST[CONTRACT][name] for name in planted}
    return {name: by_lang["blood"] for name, by_lang in planted.items()}


def run(cmd, cwd, **env):
    r = subprocess.run(cmd, cwd=cwd, env={**os.environ, **env}, capture_output=True, text=True, timeout=600)
    return r.returncode, r.stdout, r.stderr


def lint(src):
    code, out, err = run(["blood", "lint", CONTRACT, "--json"], src)
    assert code == 0, f"lint did not run: {out}{err}"
    report = json.loads(out)
    assert report["count"] == len(report["findings"]), "lint's report is incomplete"
    return {f"{f['rule']}: {f['def_name']}: {f['message']}" for f in report["findings"]}


def judge(wasms):
    _, out, err = run(["cargo", "test", "--offline", "--manifest-path", str(ROOT / "harness/Cargo.toml"), "--test", CONTRACT, "--no-fail-fast"],
                      ROOT, LANGS="blood", WASM_DIR=str(wasms))
    assert "test result" in out, out + err
    return sorted(re.findall(r"^test (\w+) \.\.\. FAILED", out, re.M))


def main():
    base = ROOT / ("blood-best" if LEVEL == "best" else {"token": "blood", "escrow": "blood-agent"}[CONTRACT])
    shutil.rmtree(WORK, ignore_errors=True)
    src = WORK / "src"
    shutil.copytree(base, src, ignore=shutil.ignore_patterns("target", "build"))
    file = src / CONTRACT / f"{CONTRACT}.blood"
    clean, baseline, rows = file.read_text(), None, []
    for name, edits in [("(no bug)", [])] + list(bugs().items()):
        if isinstance(edits, str):
            rows.append({"bug": name, "stopped_by": "sdk", "detail": [edits]})
        else:
            text = clean
            for old, new in edits:
                assert text.count(old) == 1, f"{name}: {text.count(old)} matches for {old!r}"
                text = text.replace(old, new)
            file.write_text(text)
            code, out, err = run(["blood", "check"], src)
            row = {"bug": name, "stopped_by": None, "detail": []}
            if code:
                errors = re.findall(r"rejected (\w+):? (.*)", out + err)
                assert errors and f"at {CONTRACT}/{CONTRACT}.blood" in out + err, f"{name}: not refused in the contract:\n{out}{err}"
                row |= {"stopped_by": "compiler", "detail": [f"{rule}: {text[:200]}" for rule, text in errors]}
            else:
                found = lint(src)
                if baseline is None: baseline = found; row["findings_on_correct_code"] = sorted(found)
                if new := sorted(found - baseline): row |= {"stopped_by": "lint", "detail": new}
                code, out, err = run(["sh", "build.sh", CONTRACT], src)
                assert code == 0, f"{name}: passes the check but doesn't build:\n{out}{err}"
                wasms = WORK / "wasm"; shutil.rmtree(wasms, ignore_errors=True); wasms.mkdir()
                shutil.copy(src / f"build/{CONTRACT}.wasm", wasms / f"{CONTRACT}-blood.wasm")
                for reference in (ROOT / "build").glob("*-rust.wasm"): shutil.copy(reference, wasms)
                row["judge_fails"] = judge(wasms)
                assert bool(row["judge_fails"]) == bool(edits), f"{name}: the judge disagrees: {row['judge_fails']}"
            rows.append(row)
        row = rows[-1]
        print(f"{row['stopped_by'] or '-':9}| {name} | {(row['detail'] or [''])[0][:150]} | judge fails: {len(row.get('judge_fails', []))}", flush=True)
    planted = rows[1:]
    print(f"stopped {sum(bool(r['stopped_by']) for r in planted)} of {len(planted)}")
    (WORK / "result.json").write_text(json.dumps(rows, indent=1))


main()
