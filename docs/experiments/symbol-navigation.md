# Locating Rust declarations

**Decision for [#526](https://github.com/mxsm/iEvolve/issues/526)**. Keep the declaration map as a test experiment. The map saved one call over nine scripted tasks. All of the savings came from one deliberately crowded prefix. A known generic signature or a narrower directory can also eliminate those search pages. There is no evidence yet that previews justify a new production tool, parser or invalidation protocol.

## Reproduce

Run at the repository root. No model, network, persistent index or optional parser is involved.

```sh
cargo test --locked -p ievolve-tools --lib tests::symbols::
cargo test --locked --release -p ievolve-tools --lib tests::symbols::navigation::measure_navigation -- --ignored --nocapture --test-threads=1
```

The [driver](../../crates/tools/src/tests/symbols/navigation.rs) copies the repository's strsim source into each temporary project and adds seven more source files. Each arm gets the same nine requests in order. The driver gets the module stem and function name. The independent check compares the resulting path, line number and complete one-line signature with a fixed answer. A missing or incorrect result fails the run.

The baseline asks `search_scope` for `fn NAME` across `src` with extension `rs`, zero context and up to eight pages. It selects an exact name followed by `(` or `<` in the requested module. The other arm tries one local map lookup per request, then the same search on a miss. Both recheck the chosen file and retrieve one complete line through `read_range` with a revision. A location counts only if that read passes. Count every search page or proposed map query as one location call. Track the confirming reads separately. A repeated read has the same path, line and revision within the run.

| Request | Search calls | Map including fallback |
| --- | ---: | ---: |
| Three strsim functions, including a generic and a private helper | 3 | 3 |
| Two different modules declaring `process` | 2 | 2 |
| Unicode declaration on line 3,001 at EOF without a final newline | 1 | 1 |
| `load` after 280 `load_part_` declarations | 4 | 1 |
| Restricted visibility unsupported by the prototype | 1 | 2 |
| `reload` moved and edited after the map was built | 1 | 2 |
| **Total** | **12** | **11** |

Both arms passed **9/9** and repeated **0/9** confirming reads on Windows and Linux under WSL2. Without the crowded prefix the map took ten calls to the baseline's eight. The explicit edit occurs between construction and lookup. Timings exclude fixtures, tool registration and this edit. They include revalidation, reads, serialization and verification. The map measures JSON output size in process. This is a local cost comparison without a provider round trip.

## Time for all nine requests

Windows, Intel Core i7-11700K, Rust 1.99.1, release mode. Alternate which arm runs first. Discard five warm-up pairs and take nearest-rank percentiles over 41 measured pairs. Each pair starts with new temporary projects. The combined sample sums construction and navigation from the same trial before computing percentiles.

| Operation | p50 (ms) | p95 (ms) |
| --- | ---: | ---: |
| Scoped search plus confirmation | 30.615 | 32.767 |
| Build | 9.976 | 10.818 |
| Lookup including fallback and confirmation | 11.485 | 12.621 |
| Lookup including construction | 21.464 | 23.317 |

## Safety and limits

The [prototype](../../crates/tools/src/tests/symbols.rs) uses the pinned project snapshot walker. It keeps ignore files in traversal, applies the existing time, entry, path and byte limits, and indexes only permitted Rust text. Staging also excludes credentials, sensitive content, build directories and linked files. An incomplete walk or more than 4,096 declarations invalidates the build. No source bodies are stored in the map. Each reference has a relative path, a name up to 128 UTF-8 bytes, a one-based line and a SHA-256 revision. A response over 16 matches or 4,096 JSON bytes falls back in full.

The map borrows one project for a single run. Every returned file is reopened through that original identity with current ignore rules and its revision compared. A second change before the confirming read fails the revision check. Neither a lookup nor a search updates edit coverage. No existing request schema, recording or permission changed.

This line recognizer only understands simple `fn` and `pub fn` declarations. It cannot resolve macros, overloads, comments, strings, re-exports or multiple matching module stems. A newly added definition that shadows an unchanged hit can escape detection. No file watcher or coherence guarantee exists. Rebuild on tree changes and use scoped search for unsupported or uncertain cases. Before considering rollout, compare against more selective queries on larger held-out repositories and check complete tasks under an actual provider budget.
