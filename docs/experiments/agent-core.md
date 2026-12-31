# Agent core reliability review

[Tracking issue #502](https://github.com/mxsm/iEvolve/issues/502) covered 25 changes in dependency order. The [integrated tree](https://github.com/mxsm/iEvolve/commit/bbf2192af4a9d84ddcc528e6abfd082125ae48bf) includes all 25 squash merges. See the [CLI guide](../cli.md) for current behavior. Each linked PR includes its own verification and compatibility notes.

The host now protects unseen file content, keeps pending results through compaction and compares changed tests against the original requirements. Two measured optimizations reached the runtime. Memory cue lookup streams candidate fields in one query, and the scheduler starts another independent read when a worker becomes free. The retrieval ranking, declaration map and staging cache decisions are recorded below.

## What the final tree reproduced

The runs below used Rust 1.99.1 on 2026-12-30. Windows included the desktop crate. Linux ran under WSL2 with Bubblewrap and excluded that crate. The workspace and sandbox counts overlap. A row counts test executions for the listed configuration. Only the v1 row counts product tasks.

| Check | Windows | Linux |
| --- | ---: | ---: |
| Workspace with `--no-default-features` | 1,087 passed, 127 ignored | 1,065 passed, 147 ignored |
| Workspace with `--features learning` | 1,486 passed, 162 ignored | 1,464 passed, 182 ignored |
| Host integration | 21 native sandbox and 7 dual-verification tests passed | 452 runtime and 55 sandbox tests passed |
| Product v1 | [19/30 passed, 11 unavailable](../../tests/product/integrated-win32.json) | [30/30 passed](../../tests/product/integrated-linux.json) |

The Windows range test reconstructed all 522 Rust files under `crates/` at [c8949c2](https://github.com/mxsm/iEvolve/commit/c8949c268560b7f814ffe745f79ce113f28a465a) in 1,809 pages. It reconstructed all 580 files in the integrated checkout in 2,081 pages. Single legacy reads truncated 453 and 509 files respectively. The test compared the numbered text for each entire file.

On both platforms the v1 task IDs, verdicts and reasons matched the [first run](product-regression.md#first-run). Only the revision changed in each report. Windows returned status 1. Ten sandbox tasks and one Linux-specific host task require Linux, and all eleven remain in the denominator. A separate [two-revision check](product-regression.md#two-revisions-of-memory-cue-lookup) covered the memory query change with three attempts per task and arm. Both arms passed 90 of 90.

Clippy passed for all workspace targets with warnings denied, with and without learning on both hosts. The TypeScript generator still printed warnings about ignored Serde attributes. The generated binding check passed. Formatting, crate boundaries, the CLI version check and all four cargo-deny categories passed. The dependency audit reported non-blocking warnings, including duplicate versions. The 19 Python tests passed on both platforms. They check the retained v1 reports and recompute both 180-attempt summaries.

The Windows release executable built with `--no-bundle`. UI type checking, 286 unit tests and 10 packaging script tests passed. Two Edge runs each checked keyboard operation in two languages, captured 264 screenshots and ran 456 accessibility scans. There was no reviewed screenshot baseline. The slowest observed frame across the 5,000-row diff and 1,000-entry conversation was 18.7 ms.

**The original Chinese first switch exceeded the target.** See the [follow-up for #588](../../ievolve-app/VERIFICATION.md#first-switch-to-the-order-conversation) for the diagnosis, fix and fresh measurements. The sample page `/session/order` was the first switch in each language. The [desktop test](../../ievolve-app/ui/tests/performance.mjs) reports the 100 ms target separately from its functional assertions. These timings use the development server. The second pass includes 80 ms between switches.

| Local run | Chinese first / repeat | English first / repeat |
| --- | ---: | ---: |
| During workspace checks | 154.9 / 45.0 ms | 107.6 / 41.3 ms |
| After compilation | 134.0 / 38.4 ms | 93.3 / 15.1 ms |

### Reproduce the results

Use a trusted checkout of the integrated commit with dependencies already available. The extra report files and Python assertions are in this review commit. Run Cargo from the repository root. Add `--exclude ievolve-app` after `--workspace` on Linux. The last two commands use the Linux [toolchain setup](../../AGENTS.md) and the real process helper.

```sh
cargo test --locked --offline --workspace --no-default-features --no-fail-fast -- --test-threads=4
cargo test --locked --offline --workspace --features learning --no-fail-fast -- --test-threads=4
cargo clippy --locked --offline --workspace --all-targets -- -D warnings
cargo clippy --locked --offline --workspace --all-targets --features learning -- -D warnings
cargo build --locked --offline -p ievolve-process
cargo test --locked --offline -p ievolve-sandbox -p ievolve-runtime --lib --no-fail-fast -- --include-ignored --skip offline_cart_question --skip selected_registry --skip docker --test-threads=4
```

On Windows, point `IEVOLVE_TEST_GIT` at the Git installation, `IEVOLVE_TEST_NODE` at the Node directory and `IEVOLVE_TEST_RUST_TOOLCHAIN` at the result of `rustc --print sysroot`. Build `ievolve-process` first. Set `IEVOLVE_RANGE_CORPUS` to the root of each checkout or archive containing `crates/`. The Windows sandbox selection omits the public network test. The Linux selection omits the Ollama, registry and Docker cases.

```sh
cargo test --locked --offline -p ievolve-sandbox --lib windows:: -- --include-ignored --skip outbound_public --test-threads=3
cargo test --locked --offline -p ievolve-runtime --lib verification::dual:: -- --ignored --test-threads=2
cargo test --locked --offline -p ievolve-tools --lib tests::range::reconstruct_reference_sources -- --exact --ignored --nocapture
```

For Windows UI checks, use [the desktop instructions](../../ievolve-app/README.md) with `npm --prefix ievolve-app/ui run test:desktop` and `npm --prefix ievolve-app/ui exec -- tauri build --no-bundle -- --locked`. Recheck the stored reports from this review with `python -B -m unittest discover -s tests/product`.

Use a new output path for each [product run](product-regression.md). On Windows use `python` and a writable path under `$env:TEMP`.

```sh
python3 -B tests/product/suite.py --revision bbf2192af4a9d84ddcc528e6abfd082125ae48bf --output /tmp/integrated-linux.json
diff -u tests/product/integrated-linux.json /tmp/integrated-linux.json
```

## Limits of the evidence

The offline suite uses fixed exchanges and independent host checks. It leaves unobserved costs and diagnostics unknown and keeps unavailable tasks in the denominator. These runs involved no paid provider traffic and provide no model ranking. The suite reads no sealed learning tasks.

During [#584](https://github.com/mxsm/iEvolve/pull/584) a Linux test of background reader shutdown reported `session_busy` while reopening its parent. The focused repetitions, full rerun and integrated checks passed. The cause remains unconfirmed.

The merges used local checks without waiting for remote CI. This review did not run an installer or the interactive packaged-window test.

## P0 · Data integrity and verification

| Issue · PR | Delivered | Boundary or decision |
| --- | --- | --- |
| [#503](https://github.com/mxsm/iEvolve/issues/503) · [#530](https://github.com/mxsm/iEvolve/pull/530) | Whole-file replacement requires complete, delivered bytes of the current file. A targeted edit can preserve an unseen suffix. | The first read and a replacement in the same reply cannot establish coverage. |
| [#504](https://github.com/mxsm/iEvolve/issues/504) · [#533](https://github.com/mxsm/iEvolve/pull/533) | Page complete lines with `read_range` and a revision. Combine only delivered ranges. | New versions start a new coverage set. Older sessions retain their definitions. |
| [#505](https://github.com/mxsm/iEvolve/issues/505) · [#535](https://github.com/mxsm/iEvolve/pull/535) | Scope literal searches by directory and extension. Keep context, cursors and incomplete scans distinct. | Search results do not authorize editing. |
| [#506](https://github.com/mxsm/iEvolve/issues/506) · [#537](https://github.com/mxsm/iEvolve/pull/537) | Keep unsent calls and results through automatic compaction. Use `read_result` for bounded local follow-up. | References expire after ten minutes and stay in one invocation. Essential input that cannot fit stops the run. |
| [#507](https://github.com/mxsm/iEvolve/issues/507) · [#541](https://github.com/mxsm/iEvolve/pull/541) | Run the candidate against the original and proposed judging inputs when relevant tests change. | Weakening a test alone cannot establish success. Both views consume the same deadline. |
| [#508](https://github.com/mxsm/iEvolve/issues/508) · [#544](https://github.com/mxsm/iEvolve/pull/544) | Distinguish independently checked revised specifications from the original requirements. | The original observation remains available. Unrecognized custom runners need review. |
| [#510](https://github.com/mxsm/iEvolve/issues/510) · [#545](https://github.com/mxsm/iEvolve/pull/545) | Record an approved file list and individual publication receipts for native, delegated and external changes. | Reconcile with disk after an interruption. Replacement is atomic per file. Never replay a batch to reconstruct its status. |
| [#511](https://github.com/mxsm/iEvolve/issues/511) · [#548](https://github.com/mxsm/iEvolve/pull/548) | Watch cancellation and the deadline through external verification, recovery and both judging views. | A stopped or skipped check cannot produce fresh success evidence. |

## P1 · Control and observability

| Issue · PR | Delivered | Boundary or decision |
| --- | --- | --- |
| [#512](https://github.com/mxsm/iEvolve/issues/512) · [#555](https://github.com/mxsm/iEvolve/pull/555) | Give plan steps stable IDs and track requirement evidence separately from titles. | Research references cannot certify a check. |
| [#513](https://github.com/mxsm/iEvolve/issues/513) · [#558](https://github.com/mxsm/iEvolve/pull/558) | Require topic matches for ordinary scoped memories and budget the actual assembled request. | Pinned, due and project-wide items have separate rules. Recall can be empty. |
| [#514](https://github.com/mxsm/iEvolve/issues/514) · [#561](https://github.com/mxsm/iEvolve/pull/561) | Distinguish selection, delivery, citation and checked use in `/memory used`. | A simulated citation is insufficient evidence of a changed outcome. |
| [#515](https://github.com/mxsm/iEvolve/issues/515) · [#564](https://github.com/mxsm/iEvolve/pull/564) | Measure queue, worker and approval durations with the session clock. | Concurrent spans overlap. Use wall time to measure a run. |
| [#516](https://github.com/mxsm/iEvolve/issues/516) · [#567](https://github.com/mxsm/iEvolve/pull/567) | Share typed, bounded worker progress across CLI, reconnect and desktop. | Only host receipts can supply a verification result. |
| [#517](https://github.com/mxsm/iEvolve/issues/517) · [#570](https://github.com/mxsm/iEvolve/pull/570) | Use `ievolve sandbox preflight` to explain tool availability, filtering and scan or snapshot limits. | Preflight runs no project check and grants no verified status. |
| [#518](https://github.com/mxsm/iEvolve/issues/518) · [#573](https://github.com/mxsm/iEvolve/pull/573) | Keep up to four background readers and 64 handles per parent run. Share budgets and check workspace freshness. | A stale child cannot publish edits. Child usage already contributes to the parent ledger. |
| [#519](https://github.com/mxsm/iEvolve/issues/519) · [#575](https://github.com/mxsm/iEvolve/pull/575) | Pause pending actions with F7 or the desktop control and resume with a current owner token. | Pause preserves the deadline and queued steering. Work already in progress can finish. |
| [#520](https://github.com/mxsm/iEvolve/issues/520) · [#577](https://github.com/mxsm/iEvolve/pull/577) | Show the best attainable significance threshold for distinct planned pairs before evaluation and on resume. | Retries do not add independent pairs. The floor provides no evidence of benefit. |
| [#521](https://github.com/mxsm/iEvolve/issues/521) · [#579](https://github.com/mxsm/iEvolve/pull/579) | Bound approved MCP listings by time, size and concurrency. Keep the responsive peers available. | Malformed or slow servers can be omitted. Explicit inspection has a separate deadline. |

## P2 · Evaluation and scaling

| Issue · PR | Delivered | Boundary or decision |
| --- | --- | --- |
| [#522](https://github.com/mxsm/iEvolve/issues/522) · [#580](https://github.com/mxsm/iEvolve/pull/580) | Freeze a public [30-task suite](product-regression.md) across six families. | Missing, unavailable and timed-out observations stay in the denominator. No sealed pack holdouts are read. |
| [#523](https://github.com/mxsm/iEvolve/issues/523) · [#581](https://github.com/mxsm/iEvolve/pull/581) | Assign three attempts per arm and task with a seeded schedule and paired bootstrap. | The first control used identical code. It validates the protocol, with unknown telemetry left unscored. |
| [#524](https://github.com/mxsm/iEvolve/issues/524) · [#582](https://github.com/mxsm/iEvolve/pull/582) | Stream memory cue candidates using a single database projection. [Keep the change](memory.md). | At 10,000 entries and three hits the statement count fell from 20,009 to 9 on the measured fixture. |
| [#525](https://github.com/mxsm/iEvolve/issues/525) · [#583](https://github.com/mxsm/iEvolve/pull/583) | Measure bilingual lexical retrieval and character overlap on [142 public probes](memory.md). | Keep existing ranking. Fusion increased unrelated results and the learned embedding backend was unavailable. |
| [#526](https://github.com/mxsm/iEvolve/issues/526) · [#584](https://github.com/mxsm/iEvolve/pull/584) | Compare nine [declaration lookups](symbol-navigation.md) against scoped search. | Keep the map in tests. Both routes completed 9/9 and one prefix stressor produced all saved calls. |
| [#527](https://github.com/mxsm/iEvolve/issues/527) · [#585](https://github.com/mxsm/iEvolve/pull/585) | Refill up to four independent text reads. [Keep rolling admission](read-scheduling.md). | Mixed delays improved on both hosts. Uniform delays showed little difference and ordered result bytes matched. |
| [#528](https://github.com/mxsm/iEvolve/issues/528) · [#586](https://github.com/mxsm/iEvolve/pull/586) | Evaluate a single read-only copy of [approved staging inputs](staging-reuse.md). | Keep fresh staging. A cache hit transferred the same bytes and the larger Linux fixture was slower on all three warm runs. |

## Existing provider work

Routing, metering and restoration were already tracked by [#481](https://github.com/mxsm/iEvolve/issues/481), [#482](https://github.com/mxsm/iEvolve/issues/482) and [#483](https://github.com/mxsm/iEvolve/issues/483). [#492](https://github.com/mxsm/iEvolve/issues/492) covers the [desktop provider matrix](native-desktop.md). See [#549](https://github.com/mxsm/iEvolve/pull/549) for the original provider coverage.
