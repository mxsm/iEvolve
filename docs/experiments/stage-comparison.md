# One Jaro repair with three agents

On 2026-12-27 UTC, iEvolve, DSH and Codex each got one attempt at [rapidfuzz/strsim-rs #49](https://github.com/rapidfuzz/strsim-rs/issues/49). Only iEvolve passed. One example shows how the checks work. It cannot rank agents. Neither failure was retried.

| Run | Model | Requests | Total tokens | Seconds | Outcome |
| --- | --- | ---: | ---: | ---: | --- |
| [iEvolve 0.1.0](../../tests/replays/strsim-comparison/ievolve.json) | gpt-6.1-terra | 6 | 26,555 | 96.100 | Passed all 109 tests |
| [DSH 0.3.0-rc.4](../../tests/replays/strsim-comparison/dsh.json) | deepseek-flash | 1 | unknown | 34.551 | Failed before an edit |
| [Codex 0.137.0](../../tests/replays/strsim-comparison/codex.json) | gpt-5.4-mini | 4 | 25,262 | 57.982 | Failed 9 of 109 tests |

The controller was [ed5523f](https://github.com/mxsm/iEvolve/commit/ed5523f5561815d13eeebf33f95b4706665bd3fe). Model names are the requested identifiers. Backend revision numbers are unknown. Elapsed time covers CLI startup through exit, including interactive review. Token totals use reported input plus output. Providers may count these differently.

## What counted as a fix

The [task](../../tests/replays/strsim-comparison/task.json) fixed the file hashes, goal, limits and two commands before any attempt. Each project started with the same five [MIT-licensed fixture files](../../tests/fixtures/strsim) from the [earlier experiment](real-task.md), without Git history or a solution. Each run had 420 seconds and eight model requests. We used `--max-turns` for the built-in runner and `--max-requests` for each external agent. All three used the same Rust 1.95.0 toolchain for verification.

1. Only the body of `generic_jaro` in `src/lib.rs` could change. The integrity check required an edit and verified the manifest, license, regression, integration tests and embedded unit tests. The replay also enforces the function boundary.
2. All 109 tests had to pass offline within 120 seconds. Before the runs, both regressions failed at 0.6833333333333332. Jaro and Jaro-Winkler must give 0.6 for both argument orders and the Unicode cases.

iEvolve compared the matched elements in sequence order. DSH stopped with `model_request_failed` on its first model request. The cause is unknown. It produced no changes and the live checks never started. Codex made two edits in one turn. It compared indices, so the two new regressions passed while seven unit tests, one integration test and one doctest failed. The host rejected the proposal and left the original project intact.

## Did a new session use memory?

In a separate CLI invocation for each project, we confirmed a rule with `ievolve remember`. An inline comment should explain the factor of one half using the words “paired differences”. The goal and checks omitted those words. The fresh sessions included the rule in their initial context. Only iEvolve applied it. Codex omitted the comment. DSH produced no code to inspect. The isolation test reopens the memory store and checks that an identical project in a different directory recalls nothing.

## Replay offline

Use the [sandbox prerequisites](../getting-started.md) and set `IEVOLVE_TEST_RUST_TOOLCHAIN` to an installed Linux Rust toolchain. With dependencies cached, run from the repository root.

```sh
cargo build --offline -p ievolve-process
cargo test --offline -p ievolve-runtime --lib real_task::comparison -- --include-ignored --test-threads=1
```

The [replay](../../crates/runtime/src/access/tests/real_task/comparison.rs) needs no accounts, agents or model server. Each record refers to the same task by SHA-256. It replaces whole lines starting at the one-based `first_line` in the preceding revision and verifies every resulting digest. The replay runs the original checks on fresh sandbox copies. The `checks` field records live observations. The `replay` field reports the independent offline evaluation, including 107 passes and two failures on DSH’s unchanged files. The provider error is a recorded stop reason. The replay makes no attempt to reproduce a service failure.
