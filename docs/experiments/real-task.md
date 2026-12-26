# Fixing a Jaro scoring bug in strsim

On 2026-12-26 UTC, iEvolve answered a question, proposed a plan and fixed [rapidfuzz/strsim-rs issue 49](https://github.com/rapidfuzz/strsim-rs/issues/49) in a single session. One edit to `src/lib.rs` brought both failing scores from 0.6833333333333332 to 0.6. All 109 tests passed offline. The eight model requests cost an estimated **$0.022096** at the recorded usage and configured rates.

## Acceptance criteria set before the session

The project was a temporary copy of [commit cd2e7b3](https://github.com/rapidfuzz/strsim-rs/tree/cd2e7b3bddceb17bcac0fe319f6fd325107be7ce), the parent of [the upstream fix with tests](https://github.com/rapidfuzz/strsim-rs/commit/5b512dce33d186f4fbe7ed3fa7a5dc7e33d73823). The crate has no dependencies. The [fixture](../../tests/fixtures/strsim) includes its unmodified manifest, library, integration tests and [MIT license](../../tests/fixtures/strsim/LICENSE). The model saw the old source and the new regression, with no upstream patch or git history.

1. Keep every upstream test passing and finish `cargo test --offline` within 120 seconds.
2. Pass [two new tests](../../tests/fixtures/strsim/tests/regression.rs). For both Jaro and Jaro-Winkler, compare `"a jke"` and `"jane a k"` in both orders, then repeat with a one-to-one Unicode substitution. Four matches give four mismatched positions, hence two transpositions. The expected score is `(4/5 + 4/8 + (4-2)/4) / 3 = 0.6`, within 1e-12. There is no shared prefix.
3. Change only the implementation in `src/lib.rs`. Keep the generic API. Protect the test directory with `--deny-write tests`. The [required sandbox check](../../tests/fixtures/strsim-check.txt) verifies a source change and fingerprints the embedded unit tests and the new regression. The replay checks the final file bytes and the list of changes.

The unmodified checkout passed 88 unit tests, 8 integration tests and 11 doctests in 1.697 seconds. Adding the new tests produced two failures with the reported score in 1.414 seconds. A preliminary run exhausted the container's process limit when linking doctests in parallel. All measured runs used one test thread and one build job under the same process limit.

## Run and cost

The Windows CLI used an isolated profile, a search path limited to system directories and a WSL2 Bubblewrap sandbox. No other coding agent was available to the CLI, the sandbox or the test container. The checks look for `codex`, `claude`, `pi` and `dsh` and fail if any is on the execution path. The host also runs applications outside these isolated environments. Only OpenAI was authorized for this project. The project grant was withdrawn after the run.

The model was `gpt-6.1-terra` at **medium** reasoning effort throughout. Time includes CLI startup, model requests, tools and time at the approval prompt. Cached tokens are a subset of input tokens.

| Recording | Requests | Input | Cached | Output | USD | Seconds |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [Question](../../tests/replays/strsim-question.json) | 2 | 4,953 | 1,693 | 295 | 0.005634 | 7.378 |
| [Plan](../../tests/replays/strsim-plan.json) | 3 | 12,916 | 11,317 | 664 | 0.005884 | 16.811 |
| [Fix](../../tests/replays/strsim-fix.json) | 3 | 19,068 | 16,334 | 1,269 | 0.010578 | 36.207 |
| Total | 8 | 36,937 | 29,344 | 2,228 | 0.022096 | 60.396 |

The first command started at 06:27:31 UTC. The last ended at 06:28:47 UTC, about 76 seconds including gaps between commands.

- `run --json` read the source and regression in read-only mode.
- `resume --json SESSION_ID --plan` used `sed` to inspect the function and recorded a three-step plan. The old implementation counted decreases in matched indices. One decrease can hide multiple transpositions.
- `resume --json SESSION_ID --approve-plan --mode auto --deny-write tests --check "$CHECK"` requested approval, reread the file and made one exact replacement. Here `CHECK` is the single line from the required sandbox check. The new code tracks matched positions on both sides, compares the matched elements in their original orders and counts half a transposition per mismatch.

The sandbox has no Rust toolchain. Its check passed, and the CLI reported that compilation and behavioral tests were still outstanding. An independent Rust 1.95.0 container mounted the temporary project read-only, copied it into scratch space and ran the same suite with networking disabled. All 88 unit tests, 8 original integration tests, 2 regressions and 11 doctests passed in **1.894 seconds**, including container startup. No code was submitted upstream.

## Repeat without a key

Follow the [installation guide](../getting-started.md) for the host and sandbox. From the iEvolve checkout, run the [replay tests](../../crates/runtime/src/access/tests/real_task.rs). They use a loopback mock provider and temporary storage. The sandbox test reopens the session twice, checks approval, compares every serialized request and checks the final verdict and source digest.

```sh
cargo test -p ievolve-runtime --lib real_task -- --include-ignored --test-threads=1
```

For the separate compile-and-test check, have Docker running with the `rust:1.95.0-trixie` image already present. The test prohibits pulling images and uses a new network-disabled container for each run. The `live` feature enables this opt-in check. These filtered tests do not call a model.

```sh
cargo test -p ievolve-runtime --features live --lib real_task -- --include-ignored --test-threads=1
```
