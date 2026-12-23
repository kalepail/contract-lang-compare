"""How many planted bugs do Soro's other documented checks notice: both locks, generated calls and the prover?

Usage: soro_extras.py WORKDIR [CONTRACTS_DIR]   (needs soro; the prover steps also need Java 21, z3, cvc5, rustfilt and SORO_CERTORA_JAR)
CONTRACTS_DIR holds token/token.soro and escrow/escrow.soro and defaults to ../soro. Companion tests are never copied, so nothing
here is credited to a test we wrote. A `calls.test.soro` beside a contract is copied: it only makes successful calls, for `spec` to watch.
Each check must pass on the correct contract, or be reported as unusable. A check that couldn't run is an error, never a "nothing".
  audit   `soro audit`: a review line, in a function, that the correct contract doesn't have
  lock    `soro audit` against a .audit.lock saved from the correct contract
  calls   `soro test` on calls.test.soro and `soro verify --quick`: generated calls, automatic claims and `spec` clauses
  prover  `soro verify`: more generated calls, then Certora proofs of automatic and `spec` claims
  proven  `soro verify` against a .spec.lock saved from the correct contract
"""
import json, os, re, shutil, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "bugs"))
from token_bugs import BUGS as TOKEN, soro_review

WORK = Path(sys.argv[1]).resolve() / "soro-extras"
SRC = Path(sys.argv[2]).resolve() if len(sys.argv) > 2 else ROOT / "soro"
BUGS = {"token": TOKEN, "escrow": json.loads((ROOT / "bugs/escrow_bugs.json").read_text())}
CHECKS = ["compiler", "audit", "lock", "calls", "prover", "proven"]


def soro(cwd, *args):
    r = subprocess.run(["soro", *args], cwd=cwd, capture_output=True, text=True, timeout=1800)
    return r.returncode, r.stdout + r.stderr


def verdict(out):
    """What a failing test or verify run objected to. Raises if it was the tool that gave up, or a call in the driver that failed."""
    lines = [l.strip() for l in re.sub(r"\x1b\[[0-9;]*m", "", out).splitlines() if l.strip()]
    objections = [l for l in lines if re.search(r"violated (ensures|invariant)|refuted|expected (SUCCESS|FAIL), got|guarantees changed", l)]
    if not objections: raise ToolError("\n".join(lines[-6:]))
    return objections[:4]


class ToolError(Exception): pass


def check(contract, name, edits, prover):
    d = WORK / contract / re.sub(r"\W+", "-", name)
    shutil.rmtree(d, ignore_errors=True); d.mkdir(parents=True)
    file = f"{contract}.soro"
    clean = (SRC / contract / file).read_text()
    text = clean
    for old, new in edits:
        assert text.count(old) == 1, f"{name}: {text.count(old)} matches for {old!r}"
        text = text.replace(old, new)
    (d / file).write_text(text)
    calls = SRC / contract / "calls.test.soro"
    row = {"contract": contract, "bug": name}
    code, out = soro(d, "build", file, "--out", str(d / "out.wasm"))
    row["compiler"] = [] if code == 0 else [l for l in out.splitlines() if re.search(r":\d+:\d+:", l)]
    assert code == 0 or row["compiler"], out
    if code: return row
    code, out = soro(d, "audit", file)
    assert code == 0 and "static review, not proofs" in out, out
    row["audit"] = sorted(soro_review(out))
    lock = WORK / contract / "clean.audit.lock"
    if lock.exists():
        shutil.copy(lock, d / f"{contract}.audit.lock")
        code, out = soro(d, "audit", file)
        assert "static review, not proofs" in out and (code == 0 or "lock" in out), out
        row["lock"] = [] if code == 0 else [l for l in out.splitlines() if "lock" in l][-1:]
        (d / f"{contract}.audit.lock").unlink()  # So the next steps are judged without it.
    row["calls"] = []
    if calls.exists():
        shutil.copy(calls, d / f"{contract}.test.soro")
        code, out = soro(d, "test", file)
        if code: row["calls"] += verdict(out)
    code, out = soro(d, "verify", file, "--quick")
    assert (d / "target/verification").exists(), out
    if code: row["calls"] += ["--quick: " + v for v in verdict(out)]
    if prover:
        code, out = soro(d, "verify", file)
        (d / "prover.txt").write_text(out)
        assert "Certora: " in out and "not run" not in out, out
        if "zero Certora safety rules" in out: return row  # Nothing to prove: the contract has no spec and none could be inferred.
        row["prover"] = [] if code == 0 else verdict(out)
        spec = WORK / contract / "clean.spec.lock"
        if spec.exists():
            shutil.copy(spec, d / f"{contract}.spec.lock")
            code, out = soro(d, "verify", file)
            (d / "proven.txt").write_text(out)
            row["proven"] = [] if code == 0 else verdict(out)
    return row


def main():
    shutil.rmtree(WORK, ignore_errors=True)
    prover = bool(os.environ.get("SORO_CERTORA_JAR"))
    # The escrow's calls deploy ../token. Copied once, before the workers start, so none reads a half-written file.
    shutil.copytree(ROOT / "soro/token", WORK / "escrow/token", ignore=shutil.ignore_patterns("*.test.soro"))
    for contract in BUGS:
        d = WORK / contract / "baseline"; d.mkdir(parents=True)
        shutil.copy(SRC / contract / f"{contract}.soro", d)
        code, out = soro(d, "audit", f"{contract}.soro", "--lock"); assert code == 0, out
        shutil.copy(d / f"{contract}.audit.lock", WORK / contract / "clean.audit.lock")
        if prover and "\n    spec {" not in (SRC / contract / f"{contract}.soro").read_text():  # A written spec takes the place of a saved one.
            code, out = soro(d, "verify", f"{contract}.soro", "--lock")
            if code == 0: shutil.copy(d / f"{contract}.spec.lock", WORK / contract / "clean.spec.lock")
            else: print(f"{contract}: no proof baseline: {out.strip().splitlines()[-1]}")
    jobs = [(c, n, b["soro"], prover) for c, bugs in reversed(BUGS.items()) for n, b in [("(no bug)", {"soro": []}), *bugs.items()] if "soro" in b]

    def attempt(job):  # One tool failure must be reported, not hide the other results.
        try: row = check(*job)
        except (AssertionError, ToolError, subprocess.TimeoutExpired) as e: row = {"contract": job[0], "bug": job[1], "error": f"{type(e).__name__}: {e}"[-1500:]}
        with open(WORK / "rows.jsonl", "a") as f: f.write(json.dumps(row) + "\n")
        return row

    with ThreadPoolExecutor(3 if prover else 6) as pool: rows = list(pool.map(attempt, jobs))
    errors = [r for r in rows if "error" in r]
    baselines = {r["contract"]: r for r in rows if r["bug"] == "(no bug)"}
    rows = [r for r in rows if r["bug"] != "(no bug)"]
    for contract, bugs in BUGS.items():
        clean = baselines[contract]
        print(f"\n{contract}: findings on correct code: " + ", ".join(f"{c} {len(clean[c])}" for c in CHECKS if c in clean) + "".join(f"\n   {c}: {clean[c]}" for c in CHECKS[3:] if clean.get(c)))
        total = {c: 0 for c in CHECKS}
        for row in rows:
            if row["contract"] != contract or "error" in row: continue
            new = {c: [f for f in row[c] if f not in clean.get(c, [])] for c in CHECKS if c in row and not (c in CHECKS[3:] and clean.get(c))}
            row["new"] = new
            for c in new: total[c] += bool(new[c])
            print("  " + " | ".join(f"{c} {'NOTICED' if new.get(c) else 'nothing' if c in new else '-'}" for c in CHECKS), "|", row["bug"], "|", {c: v for c, v in new.items() if v and c != "lock"})
        print(f"-- {contract}: of {len(bugs)}, " + ", ".join(f"{c} {n}" for c, n in total.items()))
    (WORK / "result.json").write_text(json.dumps({"clean": baselines, "rows": rows}, indent=1))
    for r in errors: print(f"\nERROR, not a result: {r['contract']} | {r['bug']}\n{r['error']}")
    if errors: sys.exit(1)


main()
