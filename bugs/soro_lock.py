"""Does Soro's audit lock notice the planted bugs, and stay quiet on correct edits?

Usage: soro_lock.py WORKDIR   (needs soro on PATH)
The lock is made from the correct contract, so this assumes someone reviewed that baseline.
"""
import json, shutil, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "bugs"))
from token_bugs import BUGS as TOKEN

WORK = Path(sys.argv[1]).resolve() / "soro-lock"
BUGS = {"token": TOKEN, "escrow": json.loads((ROOT / "bugs/escrow_bugs.json").read_text())}
CREDIT = "        credit(to, amount)\n        extend instance to TTL_EXTEND_TO threshold TTL_THRESHOLD\n        emit(topics: ['{}'"
# Edits that change nothing a caller or the ledger can see.
SAME = {
    "token": {
        "add a comment": [("    const TTL_THRESHOLD", "    // hello\n    const TTL_THRESHOLD")],
        "rename a local": [("let held = balance(user)\n", "let had = balance(user)\n"), ("check held <= MAX", "check had <= MAX"), ("set_balance(user, held + amount)", "set_balance(user, had + amount)")],
        "rename a helper": [("    fn credit(", "    fn give(")] + [(CREDIT.format(e), CREDIT.format(e).replace("credit", "give")) for e in ("mint", "transfer")],
        "inline a helper": [("        let held = balance(from)\n", "        let held = read balances[from] ?? 0i128\n")],
        "write a check another way": [("check held >= amount else", "check !(held < amount) else")],
        "renew the instance earlier": [("        auth from\n        check amount", "        extend instance to TTL_EXTEND_TO threshold TTL_THRESHOLD\n        auth from\n        check amount"),
                                       (CREDIT.format("transfer"), "        credit(to, amount)\n        emit(topics: ['transfer'")],
    },
    "escrow": {
        "add a comment": [("    const OPEN = 0\n", "    // hello\n    const OPEN = 0\n")],
        "reword a doc comment": [("The amount isn't positive", "Amount must be positive")],
        "rename a local": [("let id = read next_id", "let fresh = read next_id"), ("write next_id = id + 1u64", "write next_id = fresh + 1u64"),
                           ("save(id, Escrow(amount", "save(fresh, Escrow(amount"), ("emit Opened(id", "emit Opened(fresh"), ("        return id\n", "        return fresh\n")],
        "rename a helper": [("settle(id, escrow, RELEASED", "pay_out(id, escrow, RELEASED"), ("settle(id, escrow, REFUNDED", "pay_out(id, escrow, REFUNDED"), ("fn settle(", "fn pay_out(")],
        "rename a field, keeping its key": [("instance judge:", "instance arbiter_id:"), ("write judge =", "write arbiter_id ="), ("auth (read judge", "auth (read arbiter_id")],
        "inline a helper": [("        let escrow = open_escrow(id)\n        auth escrow.buyer", "        let escrow = read escrows[id] else NotFound\n        check escrow.state == OPEN else NotOpen\n        auth escrow.buyer")],
        "write a check another way": [("check escrow.state == OPEN else", "check !(escrow.state != OPEN) else")],
        "read the token id earlier": [("        save(id, Escrow(state: state, ..escrow))\n        call Token(read token_id else trap)", "        let token = read token_id else trap\n        save(id, Escrow(state: state, ..escrow))\n        call Token(token)")],
    },
}
# Correct edits that do change what the contract does, so the lock should ask for a review.
CHANGED = {
    "token": {"add a read-only function": [("    fn set_balance(", "    pub view fn admin() -> Address { return read owner else trap }\n\n    fn set_balance(")],
              "renew for 60 days": [("TTL_EXTEND_TO = 535_680", "TTL_EXTEND_TO = 1_036_800")]},
    "escrow": {"add a read-only function": [("    view fn open_escrow", "    pub view fn count() -> u64 { return read next_id ?? 0u64 }\n\n    view fn open_escrow")],
               "renew for 60 days": [("const TTL = 535_680", "const TTL = 1_036_800")],
               "swap two checks, and so which error comes first": [("        check amount > 0i128 else BadAmount\n        check deadline > ledger_timestamp else BadDeadline\n", "        check deadline > ledger_timestamp else BadDeadline\n        check amount > 0i128 else BadAmount\n")]},
}


def soro(cwd, *args):
    r = subprocess.run(["soro", *args], cwd=cwd, capture_output=True, text=True)
    return r.returncode == 0, r.stdout + r.stderr


shutil.rmtree(WORK, ignore_errors=True)
for contract in BUGS:
    d = WORK / contract; d.mkdir(parents=True)
    file = d / f"{contract}.soro"
    clean = (ROOT / f"soro/{contract}/{contract}.soro").read_text()
    file.write_text(clean)
    assert soro(d, "audit", file.name, "--lock")[0] and soro(d, "audit", file.name)[0], "the correct contract must pass"
    bugs = {name: by_lang.get("soro") for name, by_lang in BUGS[contract].items()}
    for title, edits in [("bugs", bugs), ("edits that change nothing", SAME[contract]), ("correct changes", CHANGED[contract])]:
        stopped = built = 0
        for name, changes in edits.items():
            if changes is None: print("can't be written |", name); continue
            text = clean
            for old, new in changes:
                assert text.count(old) == 1, f"{name}: {text.count(old)} matches for {old!r}"
                text = text.replace(old, new)
            file.write_text(text)
            ok, out = soro(d, "check", file.name)
            if not ok:
                assert title == "bugs", out
                print("compiler refuses |", name); continue
            built += 1
            ok, out = soro(d, "audit", file.name)
            assert ok or "static effects changed" in out, "the audit did not run:\n" + out
            stopped += not ok
            print("lock quiet       |" if ok else "lock FAILS       |", name)
        print(f"-- {contract}, {title}: the lock failed on {stopped} of the {built} that compile\n")
