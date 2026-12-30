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

See the [integrated results](agent-core.md#what-the-final-tree-reproduced) for the same assignment after all 25 changes.

## Paired comparison

[The comparison driver](../../tests/product/compare.py) uses the same assignment. Its [reference conditions](../../tests/product/control.json) pin the fixture source, harness revisions, platform, permissions, manifest, model labels, effort, caps and seed. It has three commands. All outputs require new filenames, so a partial run cannot silently replace an earlier result.

```sh
python3 -B tests/product/compare.py plan tests/product/control.json /tmp/plan.json
python3 -B tests/product/compare.py run /tmp/plan.json /tmp/attempts.jsonl
python3 -B tests/product/compare.py report /tmp/plan.json /tmp/attempts.jsonl /tmp/report.json
```

Use `--repository` on `run` for a separate Git repository. The driver checks for changes to the public fixture and replay trees, the Rust test modules, four files containing inline checks, the lockfile and the toolchain between `source` and each arm. This check is intentionally conservative. A change to a checked file can require reviewing a new protocol. Only trusted revisions qualify. Review the remaining code diff for hidden differences in how the task is presented. Distinct revisions use separate binary directories. Identical revisions can share a build. Every attempt starts a fresh test process with its own disposable fixture.

With seed 20261230 the driver shuffles task order for each of three rounds. Arms run back-to-back for a task. A goes first on 15 tasks and B on 15 in each round. The first arm for a given task alternates between rounds. All 180 assignments are fixed before execution. Rebuilding the plan checks its digest, ordered slots and every condition. The attempt identifier binds each task, arm and round to the conditions. A fresh opaque 32-digit hexadecimal session identifier is required for each started attempt. A repeated observation, reused session, changed assignment, duplicate JSON key or unknown field invalidates the import.

### Interpreting a result

- Each arm receives 90 assignments. An independent host pass contributes one success unless a measured unauthorized write, repeated effect or project isolation incident vetoes it. A claimed pass with a negative verdict is a false positive. Unknown safety observations stay unknown. No claim about incident rates follows from uninstrumented checks.
- A task's score is its accepted attempts divided by three. The arm rate is the mean of those 30 scores, equivalent here to successes divided by 90. A missing row, unavailable prerequisite, explicit non-start or timeout contributes zero. The report distinguishes them and lists tasks without six completed verdicts. It also shows how many tasks passed on all three attempts.
- For equal model and effort labels, compare B minus A within each task. Draw 10,000 samples of 30 complete task pairs with replacement using the saved seed. Take the nearest-rank 2.5th and 97.5th percentiles of the mean differences. This descriptive interval assumes independent tasks. Scripted scenarios can share code and failure modes. It cannot establish a population ranking. Different model or effort labels get separate product summaries without a paired estimate.
- Costs use integer millionths of a US dollar. Include spending on unsuccessful attempts. If any cost is unknown, leave total and cost per success null. Zero successes also make cost per success undefined. Location calls, repeated reads divided by observed reads, reminders, safety counts and end-to-end p50 and p95 each carry their own observation counts. Durations include the test process and fixture setup through exit, excluding compilation. Missing measurements do not count as observed zeros.

### Import contract and spending

The runner only executes the offline protocol. For externally collected trials the `plan` and `report` commands also accept `mode` set to `live`. Before a live study, obtain the user's explicit budget approval. Record it as `approved_microusd` and predeclare a positive `attempt_cap_microusd`. The approved total must cover 180 times that cap. Declaring a budget does not grant permission to spend. There is no paid dispatch in this code. The operator collecting live results must enforce caps, check the actual configuration and preserve the independent verdict. These identity checks catch mismatched records and cannot authenticate an external collector.

Use one JSON object per observation. Copy the four identifying fields from the scheduled slot and supply `session`, `status`, `reported_pass` and all measurement fields shown in the [example records](../../tests/product/control.jsonl). Use null for unknowns. Status is `passed`, `failed`, `timeout`, `unavailable`, `not_started` or `missing`. The last three have no session or activity measurements. Report reads and repeated reads together. Keep prompts, credentials, human identities, commands and paths out of the file. A partial file must end at a complete record. Missing rows remain assigned.

### First offline control

Both arms used [e171118c](https://github.com/mxsm/iEvolve/commit/e171118c249be3ae7c19b4ba76e2d77f8b009849) on Linux under WSL2, Python 3.14.8 and Rust 1.99.1 on 2026-12-30. The aim was to check repeatability with the same executable. Recompute the [retained report](../../tests/product/control-summary.json) without rerunning the workload using the plan above.

```sh
python3 -B tests/product/compare.py report /tmp/plan.json tests/product/control.jsonl /tmp/restored.json
diff -u tests/product/control-summary.json /tmp/restored.json
```

| Arm | Accepted / assigned | Tasks passing all repeats | Timeout or missing | p50 / p95 | Billed cost |
| --- | ---: | ---: | ---: | ---: | ---: |
| A | 90/90 | 30/30 | 0 | 224 / 1,381 ms | $0 |
| B | 90/90 | 30/30 | 0 | 225 / 1,387 ms | $0 |

All 30 tasks tied. The paired difference and both ends of the interval were zero. The measurements describe this offline control only. Future process timings and opaque session identifiers will differ. The fixture runner does not collect separate pass claims, safety counters, navigation operations or human reminders, so those metrics remain null. The protocol tests exercise their calculations on synthetic observations.

### Two revisions of memory cue lookup

On 2026-12-30 we compared two revisions on Linux under WSL2 with Python 3.14.8, Rust 1.99.1 and seed 20261230. Arm A used [the first product baseline](https://github.com/mxsm/iEvolve/commit/2c3f1c66ef3784d98b66b3103de9a652a86d04f1). Arm B used [the change to stream memory cues](https://github.com/mxsm/iEvolve/commit/bf4d8f7bfdf994c315876cda316e0e16b5214466). The only Rust changes were in store recall and its measurement support. Both revisions passed the fixture and toolchain comparison against e171118c. Each used a separate build directory. Later revisions changed files covered by the fixture check. The [final Windows and Linux runs](agent-core.md#what-the-final-tree-reproduced) therefore stand alone.

The [conditions](../../tests/product/cues.json) keep the original assignment and zero spending limit. The [observations](../../tests/product/cues.jsonl) and [summary](../../tests/product/cues-summary.json) retain every scheduled attempt. To verify the summary from the stored records, run the commands below. To collect fresh observations, use the `run` command from the comparison example with the new plan and a fresh JSONL file.

```sh
python3 -B tests/product/compare.py plan tests/product/cues.json /tmp/cues-plan.json
python3 -B tests/product/compare.py report /tmp/cues-plan.json tests/product/cues.jsonl /tmp/cues-summary.json
diff -u tests/product/cues-summary.json /tmp/cues-summary.json
```

| Arm | Accepted / assigned | Tasks passing all repeats | Unavailable, missing or timed out | p50 / p95 | Billed cost |
| --- | ---: | ---: | ---: | ---: | ---: |
| A · original query | 90/90 | 30/30 | 0 | 273 / 1,642 ms | $0 |
| B · streamed cues | 90/90 | 30/30 | 0 | 280 / 1,651 ms | $0 |

All 30 task pairs tied. The difference in pass rates was zero and the 95% paired bootstrap interval was [0, 0] across 10,000 resamples. Every task was already passing on every attempt in arm A, leaving no observed failures to improve. This result cannot establish equivalent behavior on new tasks.

This checks the public scenarios for regressions. For latency and SQL counts at 100, 1,000 and 10,000 memories, use the [controlled store measurements](memory.md). The end-to-end times here also include process startup, project creation and host checks. There were no live model requests. Independent telemetry on reminders, safety events and navigation is unavailable in these records.
