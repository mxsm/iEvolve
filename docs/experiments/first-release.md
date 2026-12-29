# First release evidence

**Publication blocked.** Of the 21 priority requirements, 16 have supporting results, one demonstration failed and four have insufficient evidence. The six-stage order demonstration remains incomplete. A passing replay means the recorded outcome was reproduced, including a failure or a refusal. It does not turn that outcome into a successful repair.

## Requirement checks

| ID | Result | What was checked |
| --- | --- | --- |
| R01 | Supported | The [packaged native session](#packaged-cli) read an unfamiliar Rust example and repaired it with learning off. No external agent was on the execution path. |
| R02 | Supported | The session survived two process restarts. [Recovery tests](../../crates/runtime/src/access/tests/kills.rs) check the file before accepting a pending action and preserve intervening user edits. |
| R03 | Supported | [Sandbox tests](../../crates/sandbox/src/tests.rs) and [permission checks](../../crates/runtime/src/access/tests/egress.rs) exercise isolation and revocation. The example protected its tests and license. A cost limit stopped a separate request before dispatch. |
| R04 | Supported | Two regressions failed before the fix. A [pinned check](../../tests/fixtures/strsim-check.txt) protected the tests. Independent verification passed 109 tests. The [verification replay](../../crates/runtime/src/access/tests/changes/verification.rs) preserves both failure and repair. |
| R05 | Supported | [Memory tests](../../crates/runtime/src/access/tests/memory.rs) and the [recall experiment](memory.md) cover scope, reopening, correction, confirmation, provenance and deletion. |
| R06 | Supported | [Data minimization](#data-minimization) checked collection, redaction, separation, encryption and expiry. A question and repair completed with evidence collection off. |
| R07 | Supported | The [order review](order-events.md#the-miss-and-the-repair) cites the correction. [Review tests](../../crates/store/src/retrospective.rs) keep unsupported explanations tentative. |
| R08 | Supported | [Practice](strsim-stage.md) uses a disposable copy. The [order candidate](order-events.md#practice-had-insufficient-evidence) stayed inactive after insufficient practice evidence. |
| R09 | Demonstration failed | One comparison had a missing run. A separate full comparison breached the effect policy. [Both results](order-events.md#independent-comparison) blocked approval. Benefit remains unproven. |
| R10 | Insufficient evidence | [Interactive approval](../../crates/runtime/src/pack/approval/tests.rs) and [rollback tests](../../crates/runtime/src/pack/decisions/tests.rs) passed. The demonstration could not approve or restore a version. |
| R11 | Supported | [Queue tests](../../crates/store/src/queue.rs) check priority, isolation and stale workers. [Interruption tests](#interruption-and-traceability) cover durable review scheduling. |
| R12 | Insufficient evidence | [DSH and Codex trials](agents.md), [a Pi recording](../../tests/fixtures/pi/cart.json) and adapter tests exist. The current build lacks fresh end-to-end turns with the three installed agents. |
| R17 | Insufficient evidence | [Cart recordings](../../crates/runtime/src/access/tests/action_record.rs) exercise actions, evidence, pinning and rollback. The required new order task with and without an approved pack is missing. |
| R19 | Supported | The [project policy tests](../../crates/runtime/src/access/tests/egress.rs) and [evaluation boundaries](../../crates/runtime/src/eval/environment.rs) cover local-only restrictions. Revocation stopped the packaged cloud call before transport. |
| R20 | Insufficient evidence | [Adapter isolation tests](../../crates/runtime/src/agents) and the [earlier comparison](stage-comparison.md) exercise separate workspaces, cancellation and verification. Fresh checks of all three dedicated installations and cleanup are missing. |
| R21 | Supported | [Monitoring](../../crates/store/src/packs/tests/monitoring.rs) and [metrics](../../crates/store/src/packs/tests/metrics.rs) exercise limits, false triggers and suspension. [Recorded suspension](../../tests/replays/suspension-cart.json) leaves the pack disabled. |
| R23 | Supported | The packaged CLI answered a question, planned and waited for approval. [Session tests](../../crates/supervisor/tests/session) cover interruption and recovery. The [desktop exercise](desktop-acceptance.md) checked undo, redo and controller handoff. |
| R24 | Supported | The CLI identified an [attached example image](../../tests/fixtures/images/red.png). [MCP tests](../../crates/runtime/src/access/tests/mcp.rs) and [network checks](network.md) exercise authorization and refusal. |
| R25 | Supported | The packaged model loaded a project skill and returned the two words specified only in its body. [Skill tests](../../crates/runtime/src/access/tests/skills.rs) cover discovery and command boundaries. |
| R26 | Supported | A [read-only child](#current-commands) returned both regression names to the parent. Review preserved the diff. [Delegation tests](../../crates/runtime/src/access/tests/delegation.rs) and the [earlier run](strsim-stage.md) cover isolation and limits. |
| R27 | Supported | A personal hook blocked a read. The repository hook was ignored and its marker was absent. [Hook tests](../../crates/runtime/src/access/tests/changes/hooks.rs) cover formatting and privilege limits. |

## Packaged CLI

### Current commands

The Windows release build at `247cb5b` included learning, the CLI, its process companion and the three Linux helpers. Each helper matched the bytes embedded in the CLI. Only system directories were on the executable search path. The [strsim example](real-task.md) and state directory were new. Learning, evidence collection and background cloud use remained off. Only OpenAI received a project grant.

The initial independent test run passed 107 tests and failed the two transposition regressions. In a single session, `ievolve exec --json` investigated the scores. A separate process ran `ievolve exec resume ID --plan --json` and waited. The source digest was still unchanged. On the next resume the operator declined evidence collection and confirmed the saved plan interactively. The command used `--approve-plan`, three write restrictions and the [pinned check](../../tests/fixtures/strsim-check.txt). Only `src/lib.rs` changed. A separate copy ran `cargo test --offline --no-fail-fast` with a new target directory. All 88 unit tests, eight original integration tests, two regressions and 11 documentation tests passed.

| Exercise | Metered requests | Observation |
| --- | ---: | --- |
| Investigation, plan and repair | 15 | Two restarts preserved the session. The source and test guards passed. |
| Read-only delegation | 4 | The parent called only `delegate`. A separate child session supplied `jaro_counts_both_transpositions` and `winkler_counts_both_transpositions`. Both match the [test file](../../tests/fixtures/strsim/tests/regression.rs). |
| Read-only review | 1 | `ievolve review --json` reported no actionable findings. The source digest and changed file list stayed unchanged. |
| Attached PNG | 1 | `exec -i` identified the red image. |
| Project skill | 2 | The model called `load_skill` and returned the two words specified only in the body. |
| Personal hook | 2 | A user hook refused a read of `notes.txt`. A notice reported the ignored repository hook. Its marker file was absent. |

The repair and review used `gpt-6.1-terra` at medium effort. Delegation used `gpt-6.3-astra` at maximum effort. The remaining three checks used `gpt-6-luna` at medium effort. The 25 usage receipts matched 25 transport attempts. After `egress local`, a cloud request stopped with `project_consent_required` and the count stayed at 25.

### Earlier build

The desktop packaging build at `08fba49` used the earlier `run` and `resume` commands. Its independent repair check also passed 109 tests. Review, image, skill and hook checks produced the expected results. One of two image transport attempts had no usage receipt. A separate delegation hit its cost limit before dispatch and has insufficient evidence. The child result above comes from a different task on the refactored CLI. Neither exercise used a published archive.

## Data minimization

[Marked output](../../crates/runtime/src/access/tests/evidence.rs) contains a synthetic token and a private value supplied as the configured secret. The checks inspect saved evidence, the review prompt, reviews, memory, proposals, a [comparison report](../../crates/runtime/src/eval/run/report/tests.rs) and an [exported recording](../../crates/runtime/src/access/tests.rs). The ordinary output remains legible. A redacted check cannot supply a command. A journal-only marker never enters the review prompt. The [holdout tests](../../crates/runtime/src/access/tests/eval_holdout.rs) use separate markers for the goal, source, test, reference and check output. These results cover the tested patterns. Arbitrary private prose is not automatically detectable.

[Journal tests](../../crates/store/src/journal/tests.rs) check encrypted round trips. [Expiry tests](../../crates/store/src/tests/expiry.rs) verify cleanup, interrupted removal, an upgrade and live session protection. Recovery logs expire separately from retained memory and evidence.

## Interruption and traceability

Each exercise terminates 100 child processes started by the test in temporary stores. The tests reopen the store after termination. All three checks passed, including the four timing windows around enqueue and rollback.

| Boundary | Required invariant |
| --- | --- |
| [Patch and command publication](../../crates/runtime/src/access/tests/kills.rs) | A single durable outcome and no blind rewrite, including ambiguous completion. |
| [Review enqueue](../../crates/store/src/tests/interrupt.rs) | No partial assignment, duplicate job, second result or revival of a retired job. |
| [Version switch](../../crates/store/src/packs/interruption.rs) | The selected version agrees with the decision history, actor, report revision, approval and evidence. |

With the [real sandbox](../getting-started.md) ready and dependencies cached, the extended checks can be selected explicitly.

```sh
cargo build --offline -p ievolve-process
cargo test --offline -p ievolve-store --features learning --lib release_hundred_ -- --ignored --test-threads=1
cargo test --offline -p ievolve-runtime --features learning --lib hundred_random_process_kills -- --ignored --test-threads=1
cargo test --offline -p ievolve-runtime --features learning --lib -- orders:: real_task:: --include-ignored --test-threads=1
```

## What remains

The first order comparison has insufficient evidence. The separate panel failed behavior verification despite two wins and two ties. The interactive demonstration stopped before a decision. No new-event trial or post-rollback control ran. The six stages cannot be replayed end to end. Fresh end-to-end turns with the three external agents are also missing. Skipped tests and unavailable runs receive no credit. No offline model repair is claimed.
