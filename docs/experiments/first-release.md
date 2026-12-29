# First release evidence

All 21 priority requirements have supporting evidence within the scope below. Publication remains on hold. The [six-stage order demonstration](order-events.md#replay-offline) now replays through rollback. A successful replay also reproduces earlier failures and refusals. The external agent checks used real programs with controlled model responses.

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
| R09 | Supported | The [original panels](order-events.md#independent-comparison) still show a missing result and an effect violation. The [fresh panel](order-events.md#fresh-panel) ran 16 sessions. Both positive D runs triggered and passed. Both controls stayed silent. Behavior was verified. Benefit remains unproven. |
| R10 | Supported | The operator [approved a trial and rolled it back](order-events.md#demonstration-approval-and-rollback) in the example project. The [approval](../../crates/runtime/src/pack/approval/tests.rs) and [decision tests](../../crates/runtime/src/pack/decisions/tests.rs) check the required interactive decisions and version history. |
| R11 | Supported | [Queue tests](../../crates/store/src/queue.rs) check priority, isolation and stale workers. [Interruption tests](#interruption-and-traceability) cover durable review scheduling. |
| R12 | Supported | [Fresh runs](#external-agent-runs) exercised the pinned DSH, Codex and Pi programs with controlled responses. Each executed an edit. The host checked the resulting files. |
| R17 | Supported | [Action replays](../../crates/runtime/src/access/tests/action_record.rs) cover evidence and pinning. On [RefundIssued](order-events.md#demonstration-approval-and-rollback), the pack blocked a write until a citation and caught an incompatible edit. After rollback and undo, the identical task had no pack actions or scheduled legacy check. |
| R19 | Supported | The [project policy tests](../../crates/runtime/src/access/tests/egress.rs) and [evaluation boundaries](../../crates/runtime/src/eval/environment.rs) cover local-only restrictions. Revocation stopped the packaged cloud call before transport. |
| R20 | Supported | [Fresh runs](#external-agent-runs) covered private profiles, cancellations, refusal and cleanup. [Proposal tests](../../crates/runtime/src/agents/dsh/tests.rs) and the [comparison replay](stage-comparison.md) check the original workspace and independent verification. |
| R21 | Supported | [Monitoring](../../crates/store/src/packs/tests/monitoring.rs) and [metrics](../../crates/store/src/packs/tests/metrics.rs) exercise limits, false triggers and suspension. [Recorded suspension](../../tests/replays/suspension-cart.json) leaves the pack disabled. |
| R23 | Supported | The packaged CLI answered a question, planned and waited for approval. [Session tests](../../crates/supervisor/tests/session) cover interruption and recovery. The [desktop exercise](desktop-acceptance.md) checked undo, redo and controller handoff. |
| R24 | Supported | The CLI identified an [attached example image](../../tests/fixtures/images/red.png). [MCP tests](../../crates/runtime/src/access/tests/mcp.rs) and [network checks](network.md) exercise authorization and refusal. |
| R25 | Supported | The packaged model loaded a project skill and returned the two words specified only in its body. [Skill tests](../../crates/runtime/src/access/tests/skills.rs) cover discovery and command boundaries. |
| R26 | Supported | A [read-only child](#current-commands) returned both regression names to the parent. Review preserved the diff. [Delegation tests](../../crates/runtime/src/access/tests/delegation.rs) and the [earlier run](strsim-stage.md) cover isolation and limits. |
| R27 | Supported | A personal hook blocked a read. The repository hook was ignored and its marker was absent. [Hook tests](../../crates/runtime/src/access/tests/changes/hooks.rs) cover formatting and privilege limits. |

## External agent runs

These checks started the pinned Linux programs in the [real sandbox](../../crates/sandbox/src/agent.rs) with fresh workspaces, private homes and read-only program directories. The host supplied recorded or scripted model responses over private loopback. The programs handled their own tool calls, edits and cancellations. This exercise did not contact a provider or start a local model. Earlier [signed DSH and Codex exchanges](agents.md#signed-follow-up-for-40) and the [Pi example](../../tests/fixtures/pi/cart.json) are separate evidence.

| Program | Observations |
| --- | --- |
| DSH 0.3.0-rc.4 on Node 24.24.0 | [Hooks](../../crates/runtime/src/agents/dsh/hooks/tests.rs) withheld a private read. The formatted edit passed verification in a copy. Omitting the formatter blocked acceptance. A separate cancellation test saw the first project's marker after a read, sent `session/cancel` and collected status 137 with no edits. The next turn read the same filename in a fresh copy. Neither request contained the first marker. It exited with status 0. |
| Codex 0.137.0 | The [app-server exchange](../../crates/runtime/src/agents/codex_trial.rs) and [common adapter](../../crates/runtime/src/agents/codex/tests.rs) reproduced a one-file edit and interrupted an idle request. The approved edit exited with status 0. Cancellation returned 137 without a change. A vetoed patch never requested user approval. [Tool discovery](../../crates/runtime/src/agents/dsh/tools/tests.rs) exposed the three task tools. |
| Pi 1.12.0 | The [RPC test](../../crates/runtime/src/agents/pi/tests.rs) changed only `sample.txt` after separate read and edit approvals. Its successful turn exited with status 0. Read refusal, edit refusal and cancellation each returned 137 with no changes. The project instruction marker stayed out of every request. |

All seven selected tests passed with zero ignored. The dedicated installations had identical relative paths and file digests before and after the runs. No process held any of the three executables open after collection.

To repeat the checks, prepare the [dedicated program directories](../cli.md#external-agents) and set `IEVOLVE_TEST_DSH`, `IEVOLVE_TEST_CODEX` and `IEVOLVE_TEST_PI` to their absolute Linux paths. Use only the installation steps. These selected tests need no credentials or model server.

```sh
cargo build --offline --locked -p ievolve-process
cargo test --offline --locked -p ievolve-runtime --features learning,live --lib -- \
  cancelled_dsh_context_never_reaches_the_next_project \
  hooks_hold_for_the_pinned_dsh_release \
  idle_cancellation_and_real_program_edit_use_the_common_adapter \
  app_server_replays_the_signed_edit_and_interrupts_an_idle_turn \
  hooks_hold_for_the_pinned_codex_release \
  private_codex_server_lists_the_three_task_tools_before_inference \
  pi_binary_obeys_each_veto_and_cancellation_with_offline_responses \
  --ignored --test-threads=1
```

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

## Scope and earlier outcomes

The [first panel](order-events.md#independent-comparison) lacks one final trace. The second panel violated the effect policy and blocked approval. Neither result was replaced. The [follow-up](order-events.md#follow-up-with-host-run-checks) used four new holdouts and gave every arm the same instruction to leave checks to the host. Practice still has insufficient evidence. Independent evaluation verified behavior. One win and three ties against the reference arm leave benefit unproven. The interactive approval was a demonstration confined to the example project.

Skipped checks receive no credit. The external agent runs above do not establish current provider availability, authenticated handoff from the desktop or offline model repair of a real defect. No preview or installer was published as part of these checks.
