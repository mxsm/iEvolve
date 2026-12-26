# Project memory recall baseline

The [strsim fixture](../../tests/fixtures/memory/strsim.tsv) contains 50 synthetic requirements and 50 questions about the [string comparison example](../../tests/fixtures/strsim). These are example preferences and test scenarios. They do not describe an upstream project's policies. No personal sessions were used.

Each row supplies one confirmed entry and one question. Only the topic, scope, cue and requirement are indexed. The question stays outside the database. The test stores all 50 entries together, closes the project, reopens it and queries each question independently without updating usage statistics. A hit means the original row's ID appears among the first ten results.

| Corpus | Questions | Hits in the first ten | Hit rate |
| --- | ---: | ---: | ---: |
| strsim, English and Chinese | 50 | 50 | 100% |

The ranking gives equal weight to normalized BM25 relevance and a logarithmic score for recent use. New entries have one initial use. The index keeps code names intact alongside their components and indexes neighboring pairs of Chinese characters.

Run `cargo test -p ievolve-store strsim_top_ten_recall -- --nocapture` to reproduce the count and print missed row numbers. This small set deliberately includes exact identifiers and repeated vocabulary. It measures retrieval on these fixtures only. It does not estimate recall in private projects or whether a model follows the retrieved requirements.
