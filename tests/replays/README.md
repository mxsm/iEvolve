# Offline model replays

Run `cargo test -p ievolve-model` from the repository root. The rust-count recording uses a scripted model and the example in `tests/fixtures/rust-count`. No credentials or external connections are needed.

The `config-replace.json`, `config-patch.json` and `config-terra.json` recordings come from real Responses API calls on the [first model comparison fixture](../fixtures/model-tasks). Each covers an edit and its acknowledgement. Call identifiers are local placeholders. The replay test feeds the recorded output items back in order and verifies the target file and edit.

The `question.json` session used gpt-6.1-terra with medium effort on 2026-12-26. Run `cargo test -p ievolve-runtime recorded_question` to replay the entire loop in a temporary copy of rust-count, including literal search, numbered reads and cached usage. The final answer identifies the file, the nonblank-line rule and the expected count.

The `session-first.json` and `session-second.json` samples came from separate invocations on the js-cart example with gpt-6.1-terra at medium effort on 2026-12-26. The second process recovered the first question and its answer from the encrypted journal. Run `cargo test -p ievolve-runtime replay_an_example` to reproduce both halves offline. The test closes and reopens the journal between invocations and compares all four request bodies.

The `shell.json` session ran `wc -l < cart.js` inside the read-only sandbox on 2026-12-26 with gpt-6.1-terra at medium effort. Run `cargo test -p ievolve-runtime replay_local_line_count` to check the tool arguments, line count, returned result and answer offline. The live command tests exercise the process backend separately.

The `memory-rule.json` and `memory-exception.json` samples came from separate sessions on the js-cart example with gpt-6.1-terra at medium effort on 2026-12-27 (UTC). Both sessions load the same confirmed rule with an exception. The first question falls under the rule, the second under the exception, and each answer cites the entry as `[M1]`. Run `cargo test -p ievolve-runtime replay_a_cited_rule` to rebuild both requests from project memory and check the recorded citations offline. Each case is a single sample, so it does not show how often the model answers this way.

The three `strsim-*.json` files cover a [real bug fix](../../docs/experiments/real-task.md) from question through plan approval and editing. Run `cargo test -p ievolve-runtime --lib strsim_recordings` to verify the full history and reconstruct the source without launching commands. The report includes separate commands for replay across restarts and for the offline Rust test suite.

The [`skills.json`](skills.json) recording loads the `cart-rule` project skill and returns the identifier `totalCents`. Run `cargo test -p ievolve-runtime --lib replay_cart_skill_with_bundled_catalog --locked` from the repository root to replay it against a local mock server, without an API key or external model connection.

To collect a new **paid** sample, import a credential first. From the repository root run `cargo xtask live --max-usd 0.25 --record <new-file>`. The command requires an explicit positive limit and interactive consent for a fresh example. It revokes the grant after the run. It checks for successful tools, a specific answer and a cache hit on every request after the first. A cache miss fails the probe even when the answer is correct. CI cannot run this command. Omit `--record` to check without saving.

Use `Recording::save` for sanitized sessions from the example repositories only. Record the model, reasoning effort and date. Remove headers, request identifiers and credentials. Replace encrypted reasoning with the literal `[redacted]`. Review every byte before publishing. The automated scan catches common patterns and cannot identify every secret.

Replay compares raw item and tool bytes. A mismatch identifies the turn, field and first differing byte or array length. Turns start at one, indices and offsets at zero. Use the original JSON fragments when assembling replacements.

To accept an intentional request change, export a JSON array of the reviewed `ModelRequest` values in turn order, then run the following command.

```sh
cargo replay-accept tests/replays/rust-count.json requests.json
```

This replaces the requests atomically and keeps the recorded events. A change to the model, effort or number of turns needs a new recording. Review the diff and rerun the tests.

The local agent in `agent-recovery.json` took over a partially edited settings file. Run `cargo test -p ievolve-runtime replay_partial_recovery` to rebuild the prompt, replay the read and edit, and check the final retry count without changing the original.
