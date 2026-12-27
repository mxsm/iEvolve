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

## Replay offline

Use the [sandbox setup](../getting-started.md) and set `IEVOLVE_TEST_RUST_TOOLCHAIN` to a Linux toolchain containing Cargo, rustc and rustfmt. The run used Rust 1.95.0. Start in the iEvolve checkout with dependencies cached. The local mock serves the recorded replies. No provider account or API key is needed.

```sh
cargo build --offline -p ievolve-process
cargo test --offline -p ievolve-runtime --lib --no-default-features real_task::stage:: -- --include-ignored --test-threads=1
```
