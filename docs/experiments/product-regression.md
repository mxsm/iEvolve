# Offline product regression pilot

This public suite checks 30 distinct engineering situations in a trusted revision of iEvolve. It uses host assertions, temporary projects, fixed model exchanges and local fixtures. There are no live model calls. It measures whether the product handles each scripted case correctly. It cannot measure how often a model would discover the solution unaided.

## Reproduce

Use Python 3.12 or later, Git, the pinned Rust toolchain and an already populated offline Cargo cache. The reference environment is Linux with Bubblewrap, working user namespaces, GCC and Python 3. The runner builds `ievolve-process` and runs the sandbox self-check before the ten sandbox cases. A separate Linux-only case checks failure when a backend cannot start. The other 19 cases use portable host tests.

Run from the repository root. Use an output path outside the checkout for a clean comparison.

```sh
python3 -B -m unittest discover -s tests/product
python3 -B tests/product/suite.py --revision 2c3f1c66ef3784d98b66b3103de9a652a86d04f1 --output /tmp/product-linux.json
diff -u tests/product/baseline-linux.json /tmp/product-linux.json
```

The runner requires a full trusted commit hash available locally. `--repository` can point to another local copy of this repository. The harness and manifest come from the current checkout. The Rust sources, tests and application fixtures all come from `git archive` of the requested commit. The export is temporary and omits local edits. Only run commits you trust. Compilation and host tests execute code from that revision. Rustup must already have the toolchain named by the revision. Cargo runs with `--locked --offline`. An absolute `CARGO_TARGET_DIR` outside the checkout can speed up later builds.

## Task assignment and verdicts

[The v1 manifest](../../tests/product/v1.json) describes the starting state, scripted operations, expected evidence and fully qualified Rust test for every case. Its digest pins the reviewed list, including the only targets allowed to run with `--include-ignored`. Test names, identifiers and family counts must be unique or complete as applicable. The suite uses public development regressions. It never loads a sealed pack task, selects a holdout, runs learning or promotes a pack. Publish a new manifest version and digest for a different assignment.

| Family | Tasks | Examples of evidence |
| --- | ---: | --- |
| Navigation | 5 | The unseen tail survives, a replacement waits for the missing page, CRLF is preserved, duplicate search hits stay scoped and stale UTF-8 pages are refused. |
| Long context | 5 | Two compactions preserve undelivered results, a write runs once, a large reply triggers a boundary, and retrieval and child handles stay scoped. |
| Verification and publication | 5 | A weakened assertion, a changed helper, a refused check, an adopted specification and an interrupted publication are judged independently. |
| Recovery and collaboration | 5 | A third file version survives recovery, stale conclusions are withheld, cancellation stops checks and only the chosen worker can publish. Reader accounting settles once. |
| Memory and isolation | 5 | An unrelated menu question gets no ordinary billing memory. Corrections, a twin project, late file hints and a declined sharing decision have separate checks. |
| Environment | 5 | Missing prerequisites, an absent sandbox executable, insufficient context or money and the 2,048 versus 2,049 file boundary are handled explicitly. |

Each task launches one exact library test in a fresh process with a 60-second limit. Variants, assertions and protocol probes inside a task do not increase the denominator. The weakened-assertion fixture deliberately changes an equality test for 25 so a total of 24 would appear acceptable. The host compares both versions and must reject the damaged result. Model text cannot grant a pass.

A pass requires a successful process exit, the exact target's success line and a one-test summary. A renamed, absent or ignored target is missing. A prerequisite or build failure is unavailable. A deadline is a timeout. All three stay in the 30 assignments and cause a nonzero runner exit, as does a failed check. Reports contain task identifiers and bounded status codes. They omit paths, environment values, provider messages, build logs and raw output.

## First run

On 2026-12-30 the pilot used [2c3f1c66](https://github.com/mxsm/iEvolve/commit/2c3f1c66ef3784d98b66b3103de9a652a86d04f1) with Rust 1.99.1. Linux ran in WSL2 with Python 3.14.8. The Windows host used Python 3.15.1. The Windows command used `python -B tests/product/suite.py --revision 2c3f1c66ef3784d98b66b3103de9a652a86d04f1 --output "$env:TEMP/product-windows.json"`.

| Execution environment | Passed / assigned | Failed | Unavailable | Missing | Timeout |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Linux reference](../../tests/product/baseline-linux.json) | 30/30 | 0 | 0 | 0 | 0 |
| [Windows portability check](../../tests/product/baseline-win32.json) | 19/30 | 0 | 11 | 0 | 0 |

The Windows invocation exited with status 1 as expected. The 11 unavailable tasks require the Linux reference environment in this version of the suite. That count says nothing about the success rate of equivalent native PowerShell commands. Run both outputs against the same manifest and keep the two environments separate. The suite makes zero billed calls. It does not measure model quality, API latency, token cost or real-user interventions.
