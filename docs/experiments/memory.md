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
