# Offline model replays

Run `cargo test -p ievolve-model` from the repository root. The rust-count recording uses a scripted model and the example in `tests/fixtures/rust-count`. No credentials or external connections are needed.

The `config-replace.json`, `config-patch.json` and `config-terra.json` recordings come from real Responses API calls on the [first model comparison fixture](../fixtures/model-tasks). Each covers an edit and its acknowledgement. Call identifiers are local placeholders. The replay test feeds the recorded output items back in order and verifies the target file and edit.

Use `Recording::save` for sanitized sessions from the example repositories only. Record the model, reasoning effort and date. Remove headers, request identifiers and credentials. Replace encrypted reasoning with the literal `[redacted]`. Review every byte before publishing. The automated scan catches common patterns and cannot identify every secret.

Replay compares raw item and tool bytes. A mismatch identifies the turn, field and first differing byte or array length. Turns start at one, indices and offsets at zero. Use the original JSON fragments when assembling replacements.

To accept an intentional request change, export a JSON array of the reviewed `ModelRequest` values in turn order, then run the following command.

```sh
cargo replay-accept tests/replays/rust-count.json requests.json
```

This replaces the requests atomically and keeps the recorded events. A change to the model, effort or number of turns needs a new recording. Review the diff and rerun the tests.
