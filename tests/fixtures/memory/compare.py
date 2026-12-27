"""Compare fixed strsim queries against the store's actual lexical results."""
from __future__ import annotations

import argparse
import hashlib
import http.client
import json
import math
import re
import sys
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


def self_test():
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
    parser.add_argument("--port", type=int, default=11434)
    args = parser.parse_args()
    self_test()
    if not args.self_test:
        baseline = lexical(sys.stdin)
        if args.ollama_loopback:
            report = compare(args.port, baseline)
        else:
            report = {"questions": COUNT, "lexical": summary(baseline)}
        print(json.dumps(report, indent=2))
