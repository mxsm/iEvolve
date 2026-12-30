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

## Bilingual rewrites, path hints and negative controls

The [v1 queries](../../tests/fixtures/memory/bilingual.tsv) keep the original 50 synthetic strsim entries and add one English and one Simplified Chinese rewrite per entry. Twelve unrelated questions in each language and six unrelated paths have label 0. Twelve more paths target a specific cue. These 142 probes were assigned before ranking. Expected IDs are one-based rows in the original corpus. No probe, label, private project, conversation or sealed learning example enters the document index.

The [retained report](../../tests/fixtures/memory/bilingual-results.json) contains both SHA-256 digests, counts and timings. Rust and Python independently check the LF-normalized fixture digests. The Rust test reopens the database, checks project-local IDs **and** draft contents, and emits row numbers and timing samples. A separate negative control rejects billing memory on a menu task and checks two projects with the same entry ID, name and scope but different facts. It also withdraws cloud sharing and repeats the lookups.

### Fixed methods

- **Initial** uses `Store::initial_memory` before the runtime's wire budget. A nonempty result on a negative is a potential false injection. This measures candidate selection. The experiment does not observe final model requests.
- **Search** uses `Recall::Search` for explicit lookup. A false return here is an irrelevant search response. The path-specific **Cue** method uses `Recall::Match` and its normal three-entry limit.
- **Vector** is the offline `char-tfidf-v1` baseline. Normalize Unicode with NFKC and case folding, then count two- and three-character fragments inside alphanumeric words. Multiply counts by `1 + ln((1 + documents) / (1 + document frequency))`. Use cosine similarity on the document vocabulary, exclude zero overlap and break ties by ascending row number. The sparse vectors contain no learned parameters.
- **Fusion** uses the existing reciprocal rank formula `1 / (60 + rank)` over the union of each method's first ten rows. For the path trigger both inputs and the output are capped at three. No score threshold was tuned on these probes.

All methods see the same 50 local entries without citations or updates. First-place and top-ten scores count the assigned answer anywhere within the respective cutoff. Negative columns give false returns and abstentions separately. All five methods returned at least one candidate on every positive rewrite, even when they missed the labeled answer.

| Method | English first | English top ten | English false / empty | Chinese first | Chinese top ten | Chinese false / empty |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial | 26/50 | 46/50 | 1/12 · 11/12 | 10/50 | 35/50 | 3/12 · 9/12 |
| Search | 23/50 | 40/50 | 12/12 · 0/12 | 10/50 | 35/50 | 4/12 · 8/12 |
| Vector | 22/50 | 38/50 | 12/12 · 0/12 | 10/50 | 42/50 | 4/12 · 8/12 |
| Initial + vector | 26/50 | 40/50 | 12/12 · 0/12 | 10/50 | 37/50 | 4/12 · 8/12 |
| Search + vector | 24/50 | 38/50 | 12/12 · 0/12 | 10/50 | 37/50 | 4/12 · 8/12 |

| Path input | First | Top three | False return | Abstained on negatives |
| --- | ---: | ---: | ---: | ---: |
| Initial | 11/12 | 12/12 | 0/6 | 6/6 |
| Search | 11/12 | 12/12 | 0/6 | 6/6 |
| Cue | 12/12 | 12/12 | 0/6 | 6/6 |
| Vector | 11/12 | 12/12 | 6/6 | 0/6 |
| Cue + vector | 12/12 | 12/12 | 6/6 | 0/6 |

### Reproduce and interpret

Run on PowerShell from the repository root. The offline comparison never contacts a server.

```powershell
python -I -S -B tests/fixtures/memory/compare.py --self-test
$rows = cargo test --locked --offline --release -p ievolve-store --lib bilingual_recall -- --nocapture --test-threads=1
if ($LASTEXITCODE) { throw "fixture failed" }
$rows | python -I -S -B tests/fixtures/memory/compare.py --bilingual
```

For an explicitly requested local dense comparison, pass `--bilingual-ollama-loopback` in place of `--bilingual`. That option sends only the checksum-verified public corpus and probes to numeric loopback. It records the installed model digest, dimensions and server version when successful. If the backend is absent, invalid or changes during the experiment, the learned model and its fusion results are unavailable with null metrics. There is no remote fallback or model download.

The 2026-12-30 run used the [bf4d8f7b](https://github.com/mxsm/iEvolve/commit/bf4d8f7bfdf994c315876cda316e0e16b5214466) retrieval code on Windows x86-64 with Rust 1.99.1 release and Python 3.15.1. The local `qwen3-embedding:0.6b` service was unavailable, so the earlier 50-question dense results cannot be applied to these probes. Provider charges were $0. Local compute was not priced.

Each Rust lookup was warmed once and then timed once per probe. The sparse index took 2.94 ms to construct. The stored p50 and p95 values in microseconds are 474/840 for initial selection, 513/786 for search and 147/357 for sparse lookup across 142 probes. Cue lookup over 18 paths took 132/253. The corresponding fusion estimates are 768/1,000 for initial, 769/969 for search and 261/430 for cues. Each estimate sums the component times and the fusion work for the same probe. These timings exclude model generation.

**Decision.** Keep the current ranking. The sparse baseline increased Chinese top-ten hits from 35 to 42, but its fusion with initial recall raised English negative returns from 1 to 12 and lost six English top-ten hits. Path-trigger fusion added six false returns without improving first place. This small public corpus has many English identifiers. It cannot establish the quality of a learned bilingual retriever or predict adoption of recalled entries.
