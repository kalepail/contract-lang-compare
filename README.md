# Blood vs Soro vs Rust for Stellar contracts

Measured on 2026-12-23, protocol 30. Three contracts: a token, an escrow that calls a token, and pure
math (`specs/`). AI agents wrote the escrow and the math from the same specs, one per language, in two
rounds. They never saw the tests that judged them. The token was written beforehand, as their example.

[Soro 1d7b383](https://github.com/tomerweller/sorolang/tree/1d7b3837d2c1a002d2a12e24428389f3194da441),
[Blood 0.0.19](https://github.com/anomalyco/blood) (then rerun on 0.0.20), soroban-sdk 30.1.0 on Rust 1.100.1.

**This is an experiment. Don't deploy these contracts with real money.** Nothing here has been audited, and
`bugs/` breaks the contracts on purpose. Claude wrote the contracts, the tests and this README.

Each language was measured twice: as its docs set it up, and with everything it offers used well.

## Bugs stopped before any test runs

One bug at a time was planted in a correct contract. "Stopped" means a compile error, a construct the
language doesn't have, or a finding in that function that its tools don't report on correct code.

| | Rust | Soro | Blood |
|---|---|---|---|
| Token, 13 bugs: as the docs set it up | 2 | 8 | 5 |
| Token: everything used | 6 | 12 | 8 |
| Escrow, 14 bugs: as the docs set it up | 2 | 3 | 2 |
| Escrow: everything used | 4 | 9 | 8 |
| What "everything" adds | Scout, and clippy's strict lints | rules written in the contract, checked by calls and the Certora prover | a stricter SDK, written for this test |
| Needs a prover | none | 2 of the escrow's 9 | none |
| What it costs | 12 and 26 findings on the correct token and escrow | 124 to 240 more lines a contract, a local Java and prover setup, 2 to 4 minutes a run | a 780-line SDK, 3 to 4% larger wasm |

- The Soro rules and the Blood SDK were written from `specs/` by agents that report not having read `bugs/` first.
  The Blood SDK was hashed before its author did. Both authors knew that planted bugs were coming.
- Most of Blood's gain is the SDK's. 14 of its 16 catches use types that a Rust library could offer too, but
  soroban-sdk doesn't. Two of them, the deadline bugs, count only because the SDK leaves no way to write them.
- Rust has provers as well (Certora, Kani, Komet). They weren't run, and neither were OpenZeppelin's detectors.
- The agents' own tests caught all 14 escrow bugs in every language.

## Changes noticed in a version someone already approved

| | Rust: committed test snapshots | Soro: audit lock |
|---|---|---|
| Token bugs, of 13 | 13 | 13 (4 of them don't compile, or can't be written) |
| Escrow bugs, of 14 | 14 | 10 |
| False alarms on edits that change nothing | 0 of 9 | 4 of 14 |
| Needs | calls to run | nothing |

Neither can say whether a first draft is right. The snapshot test makes the calls in `soro-best/*/calls.test.soro`
and checks no results. Nothing similar turned up for Blood.

## Agents

| | Rust | Soro | Blood |
|---|---|---|---|
| Hidden tests passed, both rounds | 15/15, 15/15 | 15/15, 15/15 | 15/15, 15/15 |
| Output tokens, round 1 / round 2 | 30k / 31k | 22k / 31k | 104k / 37k |
| Minutes, round 1 / round 2 | 6.4 / 11.6 | 3.0 / 4.5 | 15.8 / 9.3 |

In round 1 Blood's agent also had to extend a small SDK. In round 2 it got the finished one in `blood-best/`,
which was designed with these specs in view. The machine was busy in round 2, so its minutes run high.

## Costs

| | Rust, official template | Rust, tuned | Soro | Blood |
|---|---|---|---|---|
| Escrow wasm, smallest | 5,707 B | 5,136 B | 3,271 B | 5,607 B |
| Token wasm, smallest | 2,029 B | 2,043 B | 1,571 B | 3,750 B |
| First `open` on testnet, round 2 | – | 2.87 XLM | 1.93 XLM | 3.60 XLM |
| Later `open` on testnet | – | 0.026 XLM | 0.026 XLM | 0.026 XLM |
| Rebuild / test after an edit | – | 0.58 s / 1.3 s | 0.02 s / 0.03 s | 0.42 s / 1.2 s |

CPU instructions per call, the lowest of each language's versions that passed:

| | Rust, official template | Rust, tuned | Soro | Blood |
|---|---|---|---|---|
| token transfer | 346,794 | 217,469 | 229,666 | 232,435 |
| escrow open | 588,354 | 442,625 | 435,659 | 421,271 |
| escrow release | 582,240 | 426,952 | 427,039 | 415,450 |
| escrow get | 355,750 | 220,120 | 202,480 | 178,952 |
| quote, small numbers | 285,727 | 160,345 | 107,698 | 102,202 |
| quote, wide numbers | 294,680 | 169,650 | 140,945 | 109,153 |
| primes(2000) | 1,857,154 | 1,374,952 | 3,638,664 | 1,334,274 |

- Most of the first `open` is about a month of rent on the contract's code. Rent follows the code's size once loaded,
  not the file size. Testnet prices rose about 12% in two hours, so only fees measured together compare.
- Rust's official template sets `opt-level = "z"`, as do 34 of the 35 popular Stellar repos we checked. It keeps
  rustc's 1 MiB stack, which adds about 123,000 instructions (37 stroops) and 0.98 MB to every call. 74 of 75 active
  mainnet contracts we read have it. [Stellar's docs](https://developers.stellar.org/docs/build/guides/fees/resource-limits)
  show how to shrink it:
  `CARGO_BUILD_RUSTFLAGS="-C link-arg=-zstack-size=65536" stellar contract build --optimize`.
  "Tuned" means `opt-level = 3` and a 16 KiB stack, the fastest of the 12 combinations in `rust-settings.sh`.
- Soro has no loop statement. Loops are callbacks that compile to ordinary loops, yet counting primes still cost it 2.6
  times as much as Rust.

## What to know before trusting these numbers

- Two runs per language with one model, on small and clear specs. All six passed, so correctness didn't separate them,
  and small gaps in tokens or minutes mean little.
- Soro is ten days old, with one author, no release, no audit and no license for the project as a whole.
  [An open pull request](https://github.com/tomerweller/sorolang/pull/304) lists 25 security findings. It says 6 are Soro's own, none rated
  critical or high, and most of the rest came with the Rust projects it ported. Its fixes aren't in the version tested here.
- Blood is MIT-licensed. It calls itself early pre-alpha, and [says](https://github.com/anomalyco/blood/blob/v0.0.20/.github/SECURITY.md)
  its ownership checker "still accepts some unsafe programs". Version 0.0.20, which fixes memory-safety bugs in that
  checker, came out as this was finished. On it, the same planted bugs were stopped, CPU costs were identical and wasm
  sizes were within 4 bytes. The agent runs, edit times and testnet fees are from 0.0.19, and so is the wasm in `build/`.

## Running it

The judge needs only Rust. It runs the wasm files in `build/` in the real Soroban host:

    cargo test --manifest-path harness/Cargo.toml
    LANGS=rusttemplate,rusttuned,soro,blood cargo test --manifest-path harness/Cargo.toml --test costs -- --nocapture

These rebuild the contracts, so they need the languages too. Each takes a folder to work in:

    python3 -I bugs/token_bugs.py soro /tmp/compare       # or rust, blood: as the docs set it up
    python3 -I bugs/escrow_bugs.py soro /tmp/compare      # or rust, blood
    python3 -I bugs/rust_extras.py /tmp/compare           # Scout and strict clippy
    python3 -I bugs/soro_extras.py /tmp/compare soro-best # rules in the contract; see the script for the prover
    python3 -I bugs/blood_bugs.py best token /tmp/compare # or best escrow: the stricter SDK
    python3 -I bugs/soro_lock.py /tmp/compare             # the audit lock
    python3 -I bugs/rust_snapshots.py /tmp/compare        # committed test snapshots
    ./rust-settings.sh /tmp/compare                       # 12 build settings
    python3 -I timing.py /tmp/compare                     # seconds per edit

- Rust: `stellar` (Stellar CLI). `rust-toolchain.toml` fetches the compiler, clippy and the wasm target.
- Soro: it has no release, so clone the commit above and run `cargo build --release --locked`. Rust 1.99 works; 1.93 doesn't.
- Blood: `blood` 0.0.20, which the `package.lock` files pin (for another version, run `blood pkg update` in each folder), Binaryen (`wasm-opt`, `wasm-metadce`) and LLVM's `wasm-ld`. Set `SOROBAN_WASM_LD` if it isn't on PATH.

## What's here

- `specs/`: what each agent was asked to build.
- `rust-agent/`, `blood-agent/`, `soro/escrow` and `soro/calc`: what the agents wrote in round 1.
- `round2/`: what they wrote in round 2. To build the Blood ones, copy them into `blood-best/`. A rebuilt escrow can differ from
  the one in `build/` by a few bytes, because Blood gives it a generated id.
- `rust/`, `blood/` and `soro/token`: written beforehand. They are the reference contracts, the first Blood SDK and the token examples.
- `soro-best/`, `blood-best/`: the contracts with rules written in, and on the stricter SDK.
- `harness/`: the judge. The agents never saw it.
- `build/`: the measured wasm, as `<contract>-<version>.wasm`. `build-rust.sh` says what each Rust version is; `soro2` and the like are round 2.

## License

[Apache-2.0](LICENSE), for everything written for this repo. The wasm in `build/` also contains compiled code from
soroban-sdk (Apache-2.0) and Blood ([MIT](build/BLOOD-LICENSE.txt)). The `soro` files were built with Soro's compiler;
Soro has no license for the project as a whole.
