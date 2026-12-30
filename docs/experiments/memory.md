# Project memory recall baseline

The [strsim fixture](../../tests/fixtures/memory/strsim.tsv) contains 50 synthetic requirements and 50 questions about the [string comparison example](../../tests/fixtures/strsim). These are example preferences and test scenarios. They do not describe an upstream project's policies. No personal sessions were used.

Each row supplies one confirmed entry and one question. Only the topic, scope, cue and requirement are indexed. The question stays outside the database. The test stores all 50 entries together, closes the project, reopens it and queries each question independently without updating usage statistics. A hit means the original row's ID appears among the first ten results.

| Corpus | Questions | Hits in the first ten | Hit rate |
| --- | ---: | ---: | ---: |
| strsim, English and Chinese | 50 | 50 | 100% |

The ranking gives equal weight to normalized BM25 relevance and a logarithmic score for recent use. New entries have one initial use. After that, only a citation by the agent counts. The index keeps code names intact alongside their components and indexes neighboring pairs of Chinese characters.

During a session, entries are added by cue instead of by text. The same test checks this in both directions.

| Text seen during a session | Cases | Expected | Result |
| --- | ---: | --- | ---: |
| An error that names the cue of an entry | 50 | That entry is among at most three | 50 |
| [Unrelated text](../../tests/fixtures/memory/unrelated.txt), English and Chinese | 12 | No entry | 12 |

Run `cargo test -p ievolve-store strsim_top_ten_recall -- --nocapture` to reproduce the count and print missed row numbers. This small set deliberately includes exact identifiers and repeated vocabulary. It measures retrieval on these fixtures only. It does not estimate recall in private projects or whether a model follows the retrieved requirements.

## Recall after consolidation

With `learning` enabled the same offline test adds a synthetic correction and saves a proposed cue for row 50. After reopening the store, the cue must have no effect and all 50 ranked lists must be identical. The test then confirms the change, reopens the store and checks that the new cue works. The original 50 questions must still find their answers in the first ten, counting the confirmed version as the answer for row 50.

## Optional local vector comparison

The [comparison script](../../tests/fixtures/memory/compare.py) uses Python 3.10 or later and the standard library. Run these commands in PowerShell from the repository root. The first three commands work offline.

```powershell
python -I -S -B tests/fixtures/memory/compare.py --self-test
$ranks = cargo test -p ievolve-store --features learning strsim_top_ten_recall -- --nocapture
$ranks | python -I -S -B tests/fixtures/memory/compare.py --lexical
```

After the test passes, the optional command below sends the 50 fixture documents and 50 held-out questions to an already running Ollama instance on `127.0.0.1`. Install `qwen3-embedding:0.6b` separately. Use `--port` to select a dedicated loopback port. The script checks the fixture checksum, reports the installed model digest and keeps vectors in memory only.

```powershell
$ranks | python -I -S -B tests/fixtures/memory/compare.py --ollama-loopback
```

All three methods use the original corpus, before the extra cue. Lexical search uses the store's actual top ten. For vector search, concatenate the topic, requirement, scope and cue with spaces. Embed questions separately with a fixed retrieval instruction and rank documents by cosine similarity. Hybrid search adds `1 / (60 + rank)` for each appearance in the two top-ten lists, with ranks starting at one. Vector and fusion ties favor the smaller fixture row number.

Each question has one labeled answer. Divide hits at each cutoff by 50 for recall. MRR@10 averages reciprocal ranks, counting a missing answer as zero. The original top-ten hit rate already leaves no room for improvement on this fixture. The smaller cutoffs and MRR measure whether answers move closer to the front.

### Results on the 50 questions

Keep the existing full-text search. It placed the correct entry first on 49 questions and in the top ten on all 50. Adding vector search through rank fusion lost three first-place hits and missed row 9 entirely in the top ten. Using vectors alone missed rows 9 and 12.

| Retrieval method | Hits at 1 | Hits at 5 | Hits at 10 | MRR@10 |
| --- | ---: | ---: | ---: | ---: |
| Full text | 49 | 49 | 50 | 0.982222 |
| Local embeddings | 38 | 48 | 48 | 0.846667 |
| Reciprocal rank fusion | 46 | 48 | 49 | 0.943333 |

One run used Ollama 0.40.26 and `qwen3-embedding:0.6b` with 1,024 dimensions and manifest SHA-256 `ac6da0dfba84a81fdbfbaf330198c33cd77c4cdfc53e8bc50eb581914a15621d`. The comparison used only the fixed fixture. The vector model adds about 639 MB of weights and did not improve these scores. A different decision would need evidence from a larger, independently labeled set with more paraphrases.

The offline consolidation test found all 50 answers in the top ten before the suggestion, while it was pending and after confirmation. The pending suggestion left every ranking unchanged. After confirmation the new cue also retrieved its entry.

## Database work for in-session cues

The [scale experiment](../../crates/store/src/memory/recall/scale.rs) compares two ways to collect matching IDs for `Recall::Match`. The earlier path from [9d588914](https://github.com/mxsm/iEvolve/commit/9d58891430d6331508d1b222445dfb9f323fac4f) first collected every eligible ID. It then fetched the complete entry and its evidence links for each ID, even on a miss. The replacement streams the eligible row's ID, draft fields and applicable path through one SQLite statement. Both paths apply the same scoring, seen-ID filter and three-result cap. Only the selected entries need full evidence in the replacement.

Reproduce from the repository root with a populated offline Cargo cache.

```sh
cargo test --offline --locked --release -p ievolve-store --lib measure_recall_cues -- --ignored --nocapture --test-threads=1
cargo test --offline --locked -p ievolve-store --lib recall
cargo test --offline --locked -p ievolve-runtime --lib recall
```

For each size, create one disk-backed temporary catalog. A transaction inserts synthetic confirmed entries with unique subjects, half explicit cues, a quarter plain sentences containing a path and a quarter path-triggered reminders. Insertion, interactive conflict detection and indexing are outside the measurement. The cue path does not use FTS. A local query names the first three source paths or an unrelated menu file. There is no citation history in the timing fixture. Both lookups operate on the same open connection, alternating first position, with five warmups and 41 measured calls per lookup and query. The timed interval covers the complete call through construction of the ordered result. Each pair must return identical entries. Collect SQLite statement starts separately with the test-only `trace_v2` hook. No SQL text or values are retained.

Windows x86-64, Intel Core i7-11700K, pinned Rust 1.99.1, bundled SQLite through rusqlite 0.44.0, optimized build on 2026-12-30. The results below are paired warm runs. The OS cache was left intact. These are neither cold-start times nor an estimate of end-to-end model latency. Times are microseconds. The median and p95 are the 21st and 39th sorted observations.

| Entries | Query | Prior SQL | Stream SQL | Prior median | Stream median | Prior p95 | Stream p95 |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 100 | Three hits | 209 | 9 | 899 | 261 | 1,009 | 279 |
| 100 | Miss | 202 | 2 | 802 | 164 | 838 | 168 |
| 1,000 | Three hits | 2,009 | 9 | 8,957 | 2,082 | 10,077 | 2,445 |
| 1,000 | Miss | 2,002 | 2 | 8,902 | 1,756 | 9,415 | 1,934 |
| 10,000 | Three hits | 20,009 | 9 | 84,532 | 19,289 | 90,725 | 21,449 |
| 10,000 | Miss | 20,002 | 2 | 80,087 | 16,057 | 86,973 | 16,987 |

**Decision.** Keep the streaming query. It reduced both statement count and warm p95 at all three sizes. The scan still examines every eligible draft and keeps scores for matching IDs. SQLite can perform multiple operations inside a single statement. This does not establish constant latency or warrant a persistent index. The cloud path also checks the sharing switch.

The regular tests cap statement counts independently of candidate count and compare the returned entries with the earlier implementation. They cover citations and ties, seen entries, a legacy plain sentence, reminders, expiry, a missing file, correction and deletion, restarted catalogs, the recall switch, shared and local entries and two projects with matching IDs. No timing threshold is enforced in CI.
