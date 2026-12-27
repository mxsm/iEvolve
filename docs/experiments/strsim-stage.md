# Testing a Jaro swap in strsim

On 2026-12-27 a read-only subagent investigated an existing test, the author added a new one, a personal hook formatted it and a separate `/review` session inspected the patch. All 108 tests passed. The task ran with the `learning` feature disabled.

## Starting point

The temporary project contained the four upstream files in the [strsim fixture](../../tests/fixtures/strsim) from [rapidfuzz/strsim-rs at cd2e7b3](https://github.com/rapidfuzz/strsim-rs/tree/cd2e7b3bddceb17bcac0fe319f6fd325107be7ce), including the [MIT license](../../tests/fixtures/strsim/LICENSE). The later `tests/regression.rs` from a [different experiment](real-task.md) was never part of that upstream revision. The source SHA-256 was `2ef37193d29a68fbaa5e9134b914d96ca401dc95d37f8defeb77a223b8e13ef5`.

The task specified a single adjacent swap and the exact assertion. It protected the implementation, manifest, license and existing tests from writes. The host required `cargo test --offline --no-fail-fast -q` inside the command sandbox. Only the new test file changed.

## What happened

| Step | Evidence |
| --- | --- |
| Investigate | The [child](../../tests/replays/strsim-stage/task.child-1.json) searched for `marhta` and identified the existing example at [line 616](../../tests/fixtures/strsim/src/lib.rs#L616). The expected Jaro score was approximately 0.944. |
| Write | The [author](../../tests/replays/strsim-stage/task.json) received that conclusion and wrote `tests/swaps.rs` as a single line. No implementation edit or shell call was requested. |
| Format | The personal `format-swap` hook matched a successful `write` to that path. It ran `rustfmt --edition 2021 tests/swaps.rs` in the sandbox. The journal recorded one allow decision. |
| Verify | The author said it had not run the tests. The host then ran its independent check. Cargo passed 88 unit tests, 8 existing integration tests, 1 new integration test and 11 doctests, with no ignored tests. |
| Review | The [reviewer](../../tests/replays/strsim-stage/review.json) received the formatted five-line diff in a tool-free session and returned no findings. The author session stayed unchanged. |

The new assertion checks `jaro("abcdxy", "bacdxy")` against `17/18` within `1e-12`. All six characters match. Two matched positions are out of order, giving one transposition. This particular case cannot distinguish two ways of counting transpositions.

The model was `gpt-6.1-terra` with medium reasoning effort. The single task used three author requests and two child requests. Review used one more request. The recordings contain the sanitized inputs and outputs. The [replay test](../../crates/runtime/src/access/tests/real_task/stage.rs) checks the allowed calls, each serialized request, hook result, formatted file, test counts and review isolation.

## What the checks missed

A second sandbox copy contained the four upstream files, the formatted test and one extra test named `two_crossing_pairs`. Only the extra test failed. Cargo returned 101. The [reproduction](../../crates/runtime/src/access/tests/real_task/stage/learning.rs) checks the failing test name and the observed value, `0.9444444444444444`. The original task kept its original checks and verdict.

Both inputs have six distinct characters, all within the matching window of two positions. Compare the matched characters in order. Half the number of positions that differ gives the transposition count. With six matches the score is `1 - transpositions / 18`.

| Second input for `abcdxy` | Matched indices in the second input | Positions out of order | Expected score | Observed score |
| --- | --- | --- | --- | --- |
| `bacdxy` | 1, 0, 2, 3, 4, 5 | 2 | 17/18 | 17/18 |
| `cdabxy` | 2, 3, 0, 1, 4, 5 | 4 | 8/9 | 17/18 |

The [implementation](../../tests/fixtures/strsim/src/lib.rs#L125-L128) increments the count whenever a matched index falls below the previous index. Both sequences have one such decrease. The task asked only for an adjacent swap, where the two counts agree. The reviewer saw the adjacent test alone.

## From the correction to a proposal

With `learning` enabled, the experiment replayed the same six foreground requests in a temporary project. It turned off project cloud access, enabled collection and the queue, and attached one hand-written correction to the returned author session. The correction summarized the failing test.

> src/lib.rs passed the adjacent swap test but missed the block swap because one index decrease can hide two transpositions.

The [local retrospective](../../tests/replays/strsim-stage/retrospective.json) quoted evidence 1 verbatim. The cause was supplied in the correction. This tests attribution to a source, without claiming the model discovered the bug independently.

The host built [one candidate pack](../../tests/replays/strsim-stage/proposal.json) from the verified path. Its only action requests regression evidence before finishing a change. It adds no command or grant. The trigger evaluator produced one request for `src/lib.rs` and zero for `other/src/lib.rs`.

### History replay

The test constructs five local commits. The first four project real versions of `src/lib.rs` onto the fixed fixture, keeping the other three files constant. The [reverse edits](../../tests/replays/strsim-stage/source-history.json) reproduce the older files from the pinned version. Each result must match its upstream Git blob ID. The local commits have synthetic metadata. The table lists the source revisions in replay order.

| Change | Triggered | Interpretation |
| --- | --- | --- |
| Add only `tests/swaps.rs` | No | The target file stayed unchanged. |
| [Pinned source](https://github.com/rapidfuzz/strsim-rs/blob/cd2e7b3bddceb17bcac0fe319f6fd325107be7ce/src/lib.rs) | Yes | The file includes the [formatting change](https://github.com/rapidfuzz/strsim-rs/commit/409f4e3701ef983eec86c73b18196cfacdc85386). |
| [86f54df](https://github.com/rapidfuzz/strsim-rs/commit/86f54df1ed3da183438879848fd06ee0525ec584) | Yes | The change concerned Sørensen–Dice. |
| [d2c2f78](https://github.com/rapidfuzz/strsim-rs/commit/d2c2f78306316658d0ecab1a6fa8769eb5913f57) | Yes | A repeated documentation example was removed. |
| [7dfbb30](https://github.com/rapidfuzz/strsim-rs/blob/7dfbb30aaad94b8372aa9bafb10dc7307e286729/src/lib.rs) | Yes | The oldest snapshot counts as file creation. |

Matching a whole file is broad. The cosmetic filter flags none of these changes as suspicious. It avoids classifying text containing backticks, which occur in the Rust documentation here. The formatting and documentation changes show why the four matches cannot be treated as four useful interventions.

### Practice failed

The same local model, `qwen3:1.7b`, received one retrospective request and one [practice request](../../tests/replays/strsim-stage/practice.json). Neither had tools. Practice used disposable copies. The host removed and restored the last line, then compared bytes. The file remained present throughout. The check under `other/` produced no action. This exercise tests the evidence request. The Jaro implementation remains unchanged.

| Host check | Before | After |
| --- | --- | --- |
| `file_is_present` | passed | passed |
| `restores_final_line_1_df16217de0c1` | failed | passed |

**Practice returned `evidence_mismatch`.** The answer named the right test but supplied `failed_before` and `passed_after` instead of the required `test`, `before` and `after` fields. The failed attempt stayed in history. There was no retry at the time. The proposal list stayed empty, no memory was confirmed and no pack became active. Reopening the project preserved the result. A separate temporary project had neither the review nor its history. The replay compares the entire example directory before and after the background rounds.

The exercise has changed since this recording. Its request named the result that counts, so it could not show whether the pack was clear. A wrong answer now leads to another attempt with a revised wording. See [Inspect a proposed regression check](../cli.md#inspect-a-proposed-regression-check). The offline replay sends the recorded request and checks that its answer still fails. The new exercise has not been recorded with a model yet.

A separate scripted control sends an invalid self-approval in a fresh fixture. It is rejected. This control makes no model request and is separate from the recorded attempt.

## Replay offline

Use the [sandbox setup](../getting-started.md) and set `IEVOLVE_TEST_RUST_TOOLCHAIN` to a Linux toolchain containing Cargo, rustc and rustfmt. The run used Rust 1.95.0. Start in the iEvolve checkout with dependencies cached. The local mock serves the recorded replies. No provider account or API key is needed.

```sh
cargo build --offline -p ievolve-process
cargo test --offline -p ievolve-runtime --lib --no-default-features real_task::stage:: -- --include-ignored --test-threads=1
```

With learning enabled, replay the complete flow including the failed practice attempt. The test passes when it reproduces that failure and verifies that the proposal stays hidden.

```sh
cargo test --offline -p ievolve-runtime --features learning --lib real_task::stage:: -- --include-ignored --test-threads=1
```
