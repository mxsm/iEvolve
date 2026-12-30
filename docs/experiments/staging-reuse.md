# Reusing approved staging inputs

**Decision for [#528](https://github.com/mxsm/iEvolve/issues/528)**. Defer the cache. An unchanged job still needed the same scans and a complete private copy. Windows showed no consistent improvement. The larger Linux fixture was slower on every warm run. The retained input set and invalidation work would add cost without reducing transfer.

The [experiment](../../crates/runtime/src/terminal/reuse.rs) is compiled only into runtime tests. The production path still constructs a fresh copy. The experiment and ordinary staging share the [permission filter and masking code](../../crates/runtime/src/terminal.rs). The production [acceptance check](../../crates/runtime/src/changes/acceptance.rs) continues to compare the exact candidate, original judging inputs and current revision.

## What the prototype reuses

A trial owns a pinned project and at most one immutable, masked UTF-8 input set. It contains ordinary permitted source files and a local path dependency under `vendor/units`. The fixture does not restore a package manager cache, downloaded archive, `target` or `node_modules`. There is no persistent cache, additional host mount or saved check outcome.

- Review of staging access has its own generation. A provider permission cannot grant command access. Revocation clears the entry. Every attempt checks the current project consent revision, sandbox tool grant, normalized policy layers and refusals, toolchain identifier and redaction context. The trial uses an explicit fixture toolchain version and the runtime's tool record. This cannot detect every in-place replacement of a tool at the same installation path.
- Each lookup reopens the pinned project, applies current ignore rules and read restrictions, and hashes the length-framed permitted names and bytes before masking, including the lockfile and dependency. A new key or a damaged cached payload forces fresh masking. A hit clones the private payload. The caller never receives a writable alias to the cache.
- All paths check the full portable snapshot limits and the fixture's five required inputs. A second scan and repeated scope checks guard handoff. In-flight edits, changed grants or incomplete snapshots discard the entry and stop that attempt. A later attempt must start fresh. The second scan detects a change at the tested boundary. It does not lock the tree or replace the runtime's post-check revision test.
- The retained entry is limited to 2,048 files, 32 MiB of text and 256 KiB of relative path data plus metadata and allocator overhead. The bound covers the retained payload only. Each read, fresh mask or owned job copy can temporarily use additional memory. The trial stores no entry on disk.

## Independent checks

The [tests](../../crates/runtime/src/terminal/reuse/trials.rs) compare warm bytes with ordinary staging. They change source, dependency, lockfile, policy, redaction key, toolchain and consent. They also replace a project directory, transfer a matching entry to a same-name project, alter an entry, revoke and re-grant permission, remove a required dependency and edit a file between capture and handoff. The 2,048-file case succeeds. File 2,049 rejects the entire input and clears the entry.

Separate Windows and Linux jobs exercise the real sandbox. The first job edits its private dependency. The next sees the original source. A third job on the same input exits 7. In an additional check the sandbox uses an explicitly supplied test Rust installation. `cargo check --locked --offline` succeeds, then the dependency is changed to contain a compile error. A new warm copy still contains the dependency and Cargo exits 101 with the expected diagnostic. No build output reaches the original project.

## Measurements

The harness rotates three arms. Each performs the same authorization, two source scans and snapshot validation. The uncached arm masks fresh data, the cold arm also writes a new entry, and the warm arm starts with a prefilled entry, checks it and clones it. Prefill is outside the warm timing. A miss pays the cold cost. All returned payloads are checked against ordinary staging outside the timer.

The larger case extends the five-file fixture with 64 vendor files of 8 KiB each. Scanned bytes count both source reads. Job bytes count relative paths plus masked text handed to a new sandbox copy. The cache write counts the extra payload retained on a miss. These logical byte counts exclude framing, allocator operations, filesystem metadata and OS caching.

| Files | Scanned, every arm | Job bytes, every arm | Additional cache write on cold fill |
| ---: | ---: | ---: | ---: |
| 5 | 698 | 425 | 425 |
| 69 | 1,049,274 | 526,367 | 526,367 |

Intel Core i7-11700K, Rust 1.99.1, release builds. Discard five warm-up rounds. Each cell reports nearest-rank p50 / p95 in milliseconds over 31 trials. Host-side staging ends before sandbox launch and excludes build time and command execution.

| Host | Files | Uncached | Cold | Warm |
| --- | ---: | ---: | ---: | ---: |
| Windows | 5 | 9.792 / 15.700 | 10.065 / 15.491 | 9.961 / 15.317 |
| Windows | 69 | 85.242 / 99.215 | 86.729 / 110.094 | 85.856 / 102.597 |
| Linux under WSL2 | 5 | 0.214 / 0.332 | 0.216 / 0.291 | 0.212 / 0.273 |
| Linux under WSL2 | 69 | 3.912 / 4.072 | 4.140 / 4.299 | 4.238 / 4.470 |

Two further runs of the 69-file case used the same protocol. On Windows the first run overlapped compilation in WSL2. Use comparisons within a run and host. The direction of the Windows difference changed between runs.

| Host | Repeat | Uncached p50 | Cold p50 | Warm p50 |
| --- | ---: | ---: | ---: | ---: |
| Windows | 1 | 78.515 | 77.936 | 77.505 |
| Windows | 2 | 85.751 | 89.677 | 85.029 |
| Linux under WSL2 | 1 | 4.206 | 4.476 | 4.615 |
| Linux under WSL2 | 2 | 4.316 | 4.633 | 4.805 |

## Reproduce

Run at the repository root with the process helper and the host sandbox ready. Set `IEVOLVE_TEST_RUST_TOOLCHAIN` to an explicitly reviewed Rust installation directory for the offline Cargo check. The Linux suite uses Bubblewrap and GCC. Windows uses the native process container.

```sh
cargo build --locked -p ievolve-process
cargo test --locked -p ievolve-runtime --lib terminal::reuse:: -- --include-ignored --skip measure_staging --test-threads=1
cargo test --locked --release -p ievolve-runtime --lib terminal::reuse::trials::measure_staging -- --ignored --nocapture --test-threads=1
```
