# Model comparison fixtures

These ten small, synthetic projects are the shared workload for #41 and #61. The tasks are intentionally small enough to run without downloading dependencies.

Give the model only the current prompt, its files and the editing tool. The last task reveals one instruction at a time. After each edit compare the entire file map with that step's expected state. Stop at the first mismatch. Do not reveal later steps or any part of the answer key.

Keep `holdout.json` out of the model's workspace. Each entry has a Python 3 check represented as lines, keyed by task number. Join the lines with LF. Run it against the candidate files in a fresh, network-disabled container with Rust 1.95 and Python 3. Supply the checks over standard input. Never execute the candidate or the checks on the host. Use a read-only root filesystem, a disposable writable working directory, an unprivileged user, no host mounts or credentials, and bounded time, memory and process counts.

A pass requires a successful check exit and valid tool calls. Task 3 also checks that the new test fails when saturating addition is replaced by wrapping addition. Task 10 requires all 30 intermediate states as well as the final check. Infrastructure failures do not establish a score.

The three configuration recordings in [the replay directory](../../replays) cover the first task. The Rust replay tests do not need Docker, the network or an API key.
