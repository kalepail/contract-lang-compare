"""How many planted bugs does Rust notice with extra tools: the Scout scanner, and clippy at its strictest?

Usage: rust_extras.py WORKDIR   (needs cargo-scout-audit 0.3.19 or newer, clippy and stellar on PATH)
A bug counts as noticed when a tool reports something in a function that it doesn't report there in the
correct contract. Few projects run these, so the results are kept apart from the default compiler and clippy.
Scout keeps files in ~/.scout-audit and ~/.dylint_drivers.
"""
import collections, json, os, re, shutil, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "bugs"))
from token_bugs import BUGS as TOKEN

WORK, WORKERS = Path(sys.argv[1]).resolve() / "rust-extras", 5
STRICT = [a for lint in ("pedantic", "arithmetic_side_effects", "unwrap_used", "let_underscore_must_use") for a in ("-W", f"clippy::{lint}")]
ESCROW = json.loads((ROOT / "bugs/escrow_bugs.json").read_text())
SOURCES = {"token": (ROOT / "rust/token", TOKEN), "escrow": (ROOT / "rust-agent/escrow", ESCROW)}


def scan(worker, contract, edits):
    """Plants the edits in this worker's copy and returns each tool's findings as (rule, function) counts."""
    base = SOURCES[contract][0]
    src = WORK / f"{contract}-{worker}"
    shutil.copytree(base, src, ignore=shutil.ignore_patterns("target", "test_snapshots"), dirs_exist_ok=True)
    text = (base / "src/lib.rs").read_text()
    for old, new in edits:
        assert text.count(old) == 1, f"{text.count(old)} matches for {old!r}"
        text = text.replace(old, new)
    (src / "src/lib.rs").write_text(text)
    report = src / "report.json"
    report.unlink(missing_ok=True)
    r = subprocess.run(["cargo", "scout-audit", "-o", "raw-json", "--output-path", str(report)], cwd=src,
                       env={**os.environ, "SCOUT_OFFLINE": "1"}, capture_output=True, text=True)
    log = r.stdout + r.stderr
    assert r.returncode == 0 and "Analyzed" in log, log[-1500:]
    clippy = subprocess.run(["cargo", "clippy", "--release", "--lib", "--message-format=json", "--", *STRICT], cwd=src, capture_output=True, text=True)
    assert clippy.returncode == 0, clippy.stderr[-1500:]
    return {"scout": findings(text, report.read_text() if report.exists() else ""), "strict clippy": findings(text, clippy.stdout)}


def findings(text, output):
    lines, found = text.splitlines(), collections.Counter()
    for item in filter(str.strip, output.splitlines()):
        m = json.loads(item).get("message")
        if not isinstance(m, dict) or not m["code"] or not any(s["file_name"] == "src/lib.rs" for s in m["spans"]): continue
        at = next((s["line_start"] for s in m["spans"] if s["is_primary"]), 1)
        fns = [f[1] for l in lines[:at] if (f := re.search(r"\bfn (\w+)", l))]
        found[(m["code"]["code"], fns[-1] if fns else "-")] += 1
    return found


def run(worker, jobs):
    return [(contract, name, scan(worker, contract, edits)) for contract, name, edits in jobs]


jobs = [(c, name, by_lang["rust"]) for c, (_, bugs) in SOURCES.items() for name, by_lang in [("(no bug)", {"rust": []}), *bugs.items()]]
shutil.rmtree(WORK, ignore_errors=True)
with ThreadPoolExecutor(WORKERS) as pool:  # Jobs stay in order, so each worker mostly rebuilds one contract.
    size = -(-len(jobs) // WORKERS)
    rows = [row for part in pool.map(lambda w: run(w, jobs[w * size:(w + 1) * size]), range(WORKERS)) for row in part]
for contract in SOURCES:
    clean = next(found for c, name, found in rows if c == contract and name == "(no bug)")
    print(f"{contract}, findings on correct code: " + ", ".join(f"{tool} {sum(f.values())}" for tool, f in clean.items()))
    totals = collections.Counter()
    for c, name, found in rows:
        if c != contract or name == "(no bug)": continue
        new = {tool: [f"{rule} in {fn}" for rule, fn in found[tool] - clean[tool]] for tool in found}
        totals.update(tool for tool in new if new[tool])
        print("  " + " | ".join(f"{tool} {'NOTICED' if new[tool] else 'nothing'}" for tool in new), "|", name, "|", "; ".join(sum(new.values(), [])))
    print(f"-- {contract}: " + ", ".join(f"{tool} {totals[tool]} of {len(SOURCES[contract][1])}" for tool in clean) + "\n")
