"""Plants one bug at a time in the escrow an agent wrote, and records what notices.

Usage: escrow_bugs.py LANG WORKDIR
Layers: compiler, the language's own checkers, the agent's own tests, then the judge in ../harness.
"""
import json, os, re, shutil, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LANG, WORK = sys.argv[1], Path(sys.argv[2]).resolve() / ("escrow-" + sys.argv[1])
BUGS = json.loads((ROOT / "bugs/escrow_bugs.json").read_text())


def run(cmd, cwd, **env):
    r = subprocess.run(cmd, cwd=cwd, env={**os.environ, **env}, capture_output=True, text=True, timeout=300)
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


def build(src, wasm):
    if LANG == "rust":
        ok, out = run(["stellar", "contract", "build", "--manifest-path", "Cargo.toml", "--out-dir", "out", "--optimize"], src)
        if ok: shutil.copy(src / "out/escrow.wasm", wasm)
        # On the native target, as most projects run it: SDK 30 refuses a wasm build outside the Stellar CLI.
        lint_ok, lint = run(["cargo", "clippy", "--release", "--all-targets"], src)
        assert lint_ok or not ok, "clippy did not run:\n" + lint[-800:]
        noise = re.compile(r"generated \d+ warning|build failed")
        return ok, out, {l for l in re.findall(r"^(?:warning|error)(?:\[\w+\])?: (.*)$", out + lint, re.M) if not noise.search(l)}
    if LANG == "soro":
        ok, out = run(["soro", "build", "escrow.soro", "--out", str(wasm)], src)
        if not ok: return ok, out, set()
        _, audit = run(["soro", "audit", "escrow.soro"], src)
        return ok, out, soro_review(audit)
    ok, out = run(["blood", "check"], src)
    if not ok: return ok, out, set()
    found = blood_lint("escrow", src)
    ok, out = run(["sh", "build.sh", "escrow"], src)
    if ok: shutil.copy(src / "build/escrow.wasm", wasm)
    return ok, out, found


def own_tests(src):
    if LANG == "rust": return run(["cargo", "test"], src)
    if LANG == "soro": return run(["soro", "test", "escrow.soro"], src)
    return run(["sh", "own-tests.sh"], src)


def judge(wasms):
    _, out = run(["cargo", "test", "--manifest-path", str(ROOT / "harness/Cargo.toml"), "--test", "escrow", "--no-fail-fast"],
                 ROOT, LANGS=LANG, WASM_DIR=str(wasms))
    assert "test result" in out, out
    return re.findall(r"^test (\w+) \.\.\. FAILED", out, re.M)


def main():
    shutil.rmtree(WORK, ignore_errors=True)
    base = {"rust": ROOT / "rust-agent/escrow", "soro": ROOT / "soro/escrow", "blood": ROOT / "blood-agent"}[LANG]
    file = {"rust": "src/lib.rs", "soro": "escrow.soro", "blood": "escrow/escrow.blood"}[LANG]
    src = WORK / "src"
    shutil.copytree(base, src, ignore=shutil.ignore_patterns("target", "build", ".blood", "test_snapshots"))
    clean = (src / file).read_text()
    rows, baseline = [], None
    for name, by_lang in [("(no bug)", {LANG: []})] + list(BUGS.items()):
        text = clean
        for old, new in by_lang[LANG]:
            assert text.count(old) == 1, f"{name}: {text.count(old)} matches for {old!r}"
            text = text.replace(old, new)
        (src / file).write_text(text)
        wasms = WORK / "wasm"; shutil.rmtree(wasms, ignore_errors=True); wasms.mkdir()
        ok, out, found = build(src, wasms / f"escrow-{LANG}.wasm")
        if baseline is None:
            assert ok, "the correct contract must build:\n" + out
            baseline = found
        row = {"bug": name, "compiler": not ok, "checker": sorted(found - baseline)}
        if ok:
            row["own_tests"] = not own_tests(src)[0]
            row["judge"] = judge(wasms)
        else:
            row["why"] = [l for l in out.splitlines() if re.search(r"error|rejected|:\d+:", l)][:2]
        rows.append(row)
        mark = lambda b: "CAUGHT" if b else "missed"
        print(f"compiler {mark(not ok)} | checker {mark(row['checker'])} | own tests {mark(row.get('own_tests')) if ok else '-'} | judge {mark(row.get('judge')) if ok else '-'} | {name} | {row.get('why') or row['checker']}", flush=True)
    (WORK / "result.json").write_text(json.dumps(rows, indent=1))


main()
