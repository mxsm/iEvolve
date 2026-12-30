"""Compare fixed strsim queries against the store's actual lexical results."""
from __future__ import annotations

import argparse
import hashlib
import http.client
import json
import math
import re
import sys
import time
import unicodedata
from collections import Counter
from fractions import Fraction
from pathlib import Path
from typing import Sequence

Ranking = Sequence[int]
MODEL = "qwen3-embedding:0.6b"
COUNT = 50
TOP = 10
FIXTURE = "0f419f2269c61a86e6d5738f438ef12114246798ac47c14dba2f6621aa4fc50f"
PREFIX = ("Instruct: Retrieve the project requirement that answers a question "
          "about a string comparison library.\nQuery: ")


def fuse(lexical: Ranking, semantic: Ranking) -> list[int]:
    scores = {}
    for ranking in (lexical, semantic):
        for rank, row in enumerate(ranking[:TOP], 1):
            scores[row] = scores.get(row, 0) + Fraction(1, 60 + rank)
    return sorted(scores, key=lambda row: (-scores[row], row))[:TOP]


def summary(rows: Sequence[Ranking]) -> dict:
    ranks = [row.index(gold) + 1 if gold in row[:TOP] else TOP + 1
             for gold, row in enumerate(rows, 1)]
    return {
        **{f"hits@{k}": sum(r <= k for r in ranks) for k in (1, 5, TOP)},
        "MRR@10": round(math.fsum(1 / r for r in ranks if r <= TOP) / len(ranks), 6),
        "missed": [i for i, r in enumerate(ranks, 1) if r > TOP],
    }


def lexical(lines):
    markers = [line.split("STRSIM_RANKS=", 1)[1] for line in lines if "STRSIM_RANKS=" in line]
    if len(markers) != 1:
        raise ValueError("expected one strsim_top_ten_recall result on stdin")
    rows = json.loads(markers[0])
    if not isinstance(rows, list) or len(rows) != COUNT:
        raise ValueError("expected 50 rankings")
    for gold, row in enumerate(rows, 1):
        if (not isinstance(row, list) or len(row) > TOP or gold not in row
                or any(type(i) is not int or not 1 <= i <= COUNT for i in row)
                or len(set(row)) != len(row)):
            raise ValueError(f"invalid lexical ranking for query {gold}")
    return rows


def fixture():
    path = Path(__file__).with_name("strsim.tsv")
    if path.is_symlink() or not path.is_file() or path.stat().st_size > 16384:
        raise ValueError("missing fixture or invalid file")
    data = path.read_bytes().replace(b"\r\n", b"\n")
    if hashlib.sha256(data).hexdigest() != FIXTURE:
        raise ValueError("the strsim fixture changed")
    documents, queries = [], []
    for line in data.decode("utf-8").splitlines()[1:]:
        topic, scope, cue, text, question = line.split("\t")
        documents.append(" ".join((topic, text, scope, cue)))
        queries.append(PREFIX + question)
    return documents + queries


def request(port, path, payload=None):
    # Direct numeric loopback only. There is no proxy, redirect or retry.
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=120)
    try:
        if payload is None:
            conn.request("GET", path)
        else:
            conn.request("POST", path, json.dumps(payload), {"Content-Type": "application/json"})
        response = conn.getresponse()
        if response.status != 200:
            raise ValueError(f"Ollama {path} returned HTTP {response.status}")
        return json.loads(response.read(4 * 1024 * 1024))
    finally:
        conn.close()


def installed(port):
    models = request(port, "/api/tags")["models"]
    digests = [m["digest"] for m in models if m["name"] == MODEL]
    if len(digests) != 1 or not re.fullmatch(r"(sha256:)?[0-9a-f]{64}", digests[0]):
        raise ValueError(f"expected one installed {MODEL}")
    return digests[0]


def normalize(vector):
    norm = math.hypot(*vector)
    if not norm or not math.isfinite(norm):
        raise ValueError("invalid embedding")
    return [x / norm for x in vector]


def nearest(docs, query):
    scores = [math.fsum(x * y for x, y in zip(doc, query, strict=True)) for doc in docs]
    return sorted(range(1, len(scores) + 1), key=lambda row: (-scores[row - 1], row))[:TOP]


def compare(port, baseline):
    texts = fixture()
    digest = installed(port)
    version = request(port, "/api/version")["version"]
    vectors = []
    for i in range(0, len(texts), 10):
        batch = texts[i:i + 10]
        result = request(port, "/api/embed", {"model": MODEL, "input": batch, "truncate": False})
        if result["model"] != MODEL or len(result["embeddings"]) != len(batch):
            raise ValueError("unexpected model or batch size")
        vectors.extend(normalize(v) for v in result["embeddings"])
    if installed(port) != digest or len(vectors) != COUNT * 2:
        raise ValueError("model changed or incomplete output")
    semantic = [nearest(vectors[:COUNT], q) for q in vectors[COUNT:]]
    hybrid = [fuse(a, b) for a, b in zip(baseline, semantic, strict=True)]
    return {
        "model": MODEL, "digest": digest, "dimensions": len(vectors[0]), "ollama": version,
        "questions": COUNT, "lexical": summary(baseline),
        "embedding": summary(semantic), "hybrid": summary(hybrid),
    }


PROBE_HASH = "a35aafc354b23a1bca2b4447e945b798542c10e4aaa82c4084295d8fdc23eb55"
GROUPS = ("en", "zh", "path")


def probes():
    path = Path(__file__).with_name("bilingual.tsv")
    if path.is_symlink() or not path.is_file() or path.stat().st_size > 32768:
        raise ValueError("invalid probe file")
    raw = path.read_bytes().replace(b"\r\n", b"\n")
    if hashlib.sha256(raw).hexdigest() != PROBE_HASH:
        raise ValueError("the bilingual assignment changed")
    rows = [line.split("\t") for line in raw.decode("utf-8").splitlines()[1:]]
    return [(group, int(gold), text) for group, gold, text in rows]


def read_runs(lines, count):
    marker = "BILINGUAL_RANKS="
    found = [line.split(marker, 1)[1] for line in lines if marker in line]
    if len(found) != 1:
        raise ValueError("expected one bilingual_recall_fixture output")
    data = json.loads(found[0])
    if (data.get("version") != 1 or data["corpus"] != FIXTURE or data["queries"] != PROBE_HASH
            or data["audience"] != "local" or set(data["runs"]) != {"initial", "search", "cue"}):
        raise ValueError("mismatched corpus, assignment, audience or recall modes")
    for mode, result in data["runs"].items():
        times = result["ns"]
        rows = result["rows"]
        if len(rows) != count or len(times) != count or any(type(t) is not int or t < 0 for t in times):
            raise ValueError("missing observation")
        for row in rows:
            if (not isinstance(row, list) or len(row) > (3 if mode == "cue" else TOP)
                    or any(type(i) is not int or not 1 <= i <= COUNT for i in row)
                    or len(set(row)) != len(row)):
                raise ValueError("invalid row IDs")
    return data["runs"]


def samples(times):
    values = sorted(times)
    def us(p):
        return round(values[math.ceil(len(values)*p)-1] / 1000, 2)
    return {"observed": len(values), "p50_us": us(.5), "p95_us": us(.95)}


def metrics(queries, rows, times, path_only=False):
    limit = 3 if path_only else TOP
    result = {}
    measured = []
    for group in (("path",) if path_only else GROUPS):
        cases = [(gold, row[:limit], ns)
                 for (tag, gold, _), row, ns in zip(queries, rows, times, strict=True) if tag == group]
        positives = [(gold, row) for gold, row, _ in cases if gold]
        negatives = [row for gold, row, _ in cases if not gold]
        measured.extend(ns for _, _, ns in cases)
        result[group] = {
            "positive": len(positives), "negative": len(negatives),
            **{f"hits@{k}": sum(g in r[:k] for g, r in positives)
               for k in ((1, 3) if path_only else (1, 3, TOP))},
            "empty_positive": sum(not r for _, r in positives),
            "false_return": sum(bool(r) for r in negatives),
            "empty_negative": sum(not r for r in negatives),
        }
    return {"groups": result, "timing": samples(measured)}


def grams(text):
    counts = Counter()
    for word in re.findall(r"[^\W_]+", unicodedata.normalize("NFKC", text).casefold()):
        for size in (2, 3):
            counts.update(word[i:i+size] for i in range(len(word)-size+1))
    return counts


def sparse_index(documents):
    # Fit only on public documents. Never use gold rows, questions or negatives.
    counts = [grams(doc) for doc in documents]
    frequency = Counter(g for row in counts for g in row)
    idf = {g: 1 + math.log((len(documents)+1)/(df+1)) for g, df in frequency.items()}

    def vector(row):
        weights = {g: n*idf[g] for g, n in row.items() if g in idf}
        norm = math.hypot(*weights.values())
        return {g: w/norm for g, w in weights.items()} if norm else {}

    index = [vector(row) for row in counts]

    def lookup(text):
        query = vector(grams(text))
        scores = [(math.fsum(x * doc.get(g, 0) for g, x in query.items()), i)
                  for i, doc in enumerate(index, 1)]
        return [i for score, i in sorted(scores, key=lambda pair: (-pair[0], pair[1]))
                if score > 0][:TOP]
    return lookup


def local_index(port, documents):
    digest = installed(port)
    version = request(port, "/api/version")["version"]
    if not isinstance(version, str) or not re.fullmatch(r"[a-zA-Z0-9.+_-]{1,64}", version):
        raise ValueError("unexpected server version")

    def embed(batch):
        result = request(port, "/api/embed", {"model": MODEL, "input": batch, "truncate": False})
        if result["model"] != MODEL or len(result["embeddings"]) != len(batch):
            raise ValueError("invalid local embedding response")
        return [normalize(v) for v in result["embeddings"]]

    vectors = []
    for i in range(0, len(documents), 10):
        vectors.extend(embed(documents[i:i+10]))
    meta = {"model": MODEL, "digest": digest, "ollama": version, "dimensions": len(vectors[0])}

    def lookup(text):
        return nearest(vectors, embed([PREFIX + text])[0])
    return lookup, meta


def track(function, inputs):
    rows, times = [], []
    for args in inputs:
        start = time.perf_counter_ns()
        item = function(*args)
        times.append(time.perf_counter_ns() - start)
        rows.append(item)
    return rows, times


def vector_comparison(lookup, queries, runs):
    rows, times = track(lookup, ((text,) for _, _, text in queries))
    scores = {"vector": metrics(queries, rows, times)}
    for mode, base in runs.items():
        k = 3 if mode == "cue" else TOP
        combined, extra = track(fuse, ((a, b[:k]) for a, b in zip(base["rows"], rows, strict=True)))
        total = [a + b + c for a, b, c in zip(times, base["ns"], extra, strict=True)]
        scores[mode + "_rrf"] = metrics(queries, combined, total, mode == "cue")
    return scores


def bilingual(lines, port=None):
    documents = fixture()[:COUNT]
    queries = probes()
    runs = read_runs(lines, len(queries))
    methods = {mode: metrics(queries, data["rows"], data["ns"], mode == "cue")
               for mode, data in runs.items()}
    start = time.perf_counter_ns()
    lookup = sparse_index(documents)
    setup = time.perf_counter_ns() - start
    sparse = {"version": "char-tfidf-v1", "setup_us": round(setup/1000, 2),
              "methods": vector_comparison(lookup, queries, runs)}
    dense = {"model": MODEL, "status": "not-requested", "methods": None}
    if port is not None:
        try:
            start = time.perf_counter_ns()
            lookup, info = local_index(port, documents)
            setup = time.perf_counter_ns() - start
            scores = vector_comparison(lookup, queries, runs)
            if installed(port) != info["digest"]:
                raise ValueError("model changed")
            dense = {**info, "setup_us": round(setup/1000, 2), "status": "available", "methods": scores}
        except (OSError, http.client.HTTPException, KeyError, TypeError, ValueError, OverflowError):
            dense["status"] = "unavailable-or-invalid"
    return {"version": 1, "corpus": FIXTURE, "queries": PROBE_HASH, "assigned": len(queries),
            "audience": "local", "documents": COUNT, "billed_usd": 0,
            "lexical": methods, "sparse": sparse, "dense": dense}


def bilingual_test():
    labels = [("en", 1, "known"), ("en", 0, "absent"),
              ("zh", 2, "已知"), ("zh", 0, "无关"),
              ("path", 3, "code"), ("path", 0, "menu")]
    rows = [[1], [3], [1, 2], [], [], []]
    scores = metrics(labels, rows, [10] * len(rows))
    assert scores["groups"]["en"]["false_return"] == 1
    assert scores["groups"]["zh"]["empty_negative"] == 1
    assert scores["groups"]["zh"]["hits@10"] == 1
    assert scores["groups"]["zh"]["hits@1"] == 0
    assert scores["groups"]["path"]["empty_positive"] == 1
    assert "hits@10" not in metrics(labels, rows, [10] * len(rows), True)["groups"]["path"]
    sparse = sparse_index(["字节位置", "project source"])
    assert sparse("字节") == [1] and sparse("source") == [2] and not sparse("空白")
    sample = {"version": 1, "corpus": FIXTURE, "queries": PROBE_HASH, "audience": "local",
              "runs": {mode: {"ns": [1], "rows": [[1]]} for mode in ("initial", "search", "cue")}}
    def parse(info):
        return read_runs(["BILINGUAL_RANKS=" + json.dumps(info)], 1)

    assert parse(sample)["initial"]["rows"] == [[1]]
    for bad in (dict(sample, audience="cloud"), dict(sample, corpus="other"),
                dict(sample, queries="changed"), dict(sample, runs={})):
        try:
            parse(bad)
        except ValueError:
            continue
        raise AssertionError("accepted different conditions")
    for bad in ([], [[0]], [[51]], [[1, 1]], [[1, 2, 3, 4]]):
        sample["runs"]["cue"]["rows"] = bad
        try:
            parse(sample)
        except ValueError:
            continue
        raise AssertionError("accepted an invalid ranking")


def self_test():
    bilingual_test()
    # Only the top ten from each method participate in fusion.
    assert fuse([4, 2], [3, 2]) == [2, 3, 4]
    assert fuse([2], [1]) == [1, 2]
    assert fuse([], [8, 7]) == [8, 7]
    assert fuse([1], list(range(2, 13))) == list(range(1, 11))
    assert summary([[1], [1, 2], [], [2, 1, 3, 5, 6, 4]]) == {
        "hits@1": 1, "hits@5": 2, "hits@10": 3,
        "MRR@10": 0.416667, "missed": [3],
    }
    assert nearest([[1, 0], [0, 1], [1, 0]], normalize([5, 0])) == [1, 3, 2]
    perfect = [[i] for i in range(1, COUNT + 1)]
    assert lexical(["STRSIM_RANKS=" + json.dumps(perfect)]) == perfect
    for bad in ([], perfect[:-1], [[1, 1]] + perfect[1:], [[51]] + perfect[1:]):
        try:
            lexical(["STRSIM_RANKS=" + json.dumps(bad)])
        except ValueError:
            continue
        raise AssertionError("accepted invalid lexical input")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--self-test", action="store_true", help="run offline scoring checks")
    mode.add_argument("--lexical", action="store_true", help="score the Rust rankings offline")
    mode.add_argument("--ollama-loopback", action="store_true", help="embed only the fixed fixture")
    mode.add_argument("--bilingual", action="store_true", help="score the public bilingual fixture offline")
    mode.add_argument("--bilingual-ollama-loopback", action="store_true", help="also try local embeddings for the fixed probes")
    parser.add_argument("--port", type=int, default=11434)
    args = parser.parse_args()
    self_test()
    if args.bilingual or args.bilingual_ollama_loopback:
        port = args.port if args.bilingual_ollama_loopback else None
        print(json.dumps(bilingual(sys.stdin, port), indent=2))
    elif not args.self_test:
        baseline = lexical(sys.stdin)
        if args.ollama_loopback:
            report = compare(args.port, baseline)
        else:
            report = {"questions": COUNT, "lexical": summary(baseline)}
        print(json.dumps(report, indent=2))
