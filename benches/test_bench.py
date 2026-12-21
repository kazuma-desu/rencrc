# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
# How to run: python3 benches/test_bench.py
"""Regression checks without benchmark timing thresholds."""

import json
import subprocess
import sys
from pathlib import Path

from corpus import Corpus
from trials import Config, Measurement, Trial, qualify, summarize

ROOT = Path(__file__).resolve().parents[1]


def test_wrong_crc_cannot_win() -> None:
    result = subprocess.run(
        [sys.executable, "tools/bench.py", "self-test", "--inject", "bad-crc"],
        cwd=ROOT, capture_output=True, timeout=10, check=False,
    )
    assert result.returncode == 1, result.stderr
    report = json.loads(result.stdout)
    assert report["reason"] == "result mismatch"
    assert report["winner"] is None
    assert report["accepted"] == 0


def test_storage_evidence_is_required() -> None:
    corpus = Corpus(Path("."), [], [("vector", 9, "CBF43926")], 9)
    for cold, storage, valid in [
        (True, None, False), (False, None, False), (True, 8, False),
        (False, 1, False), (True, 9, True), (False, 0, True),
    ]:
        sample = Measurement([("vector", 9, "CBF43926")], storage, 10, 1, 0, 0)
        assert (qualify(corpus, Config("rencrc"), sample, cold) is None) == valid


def test_ranking_requires_complete_groups_then_breaks_ties() -> None:
    samples = []
    for workers, peak, times in [
        (1, 11, [4, 5, 5]), (2, 10, [5, 5, 90]),
        (4, 10, [1, 5, 6]), (8, 9, [1, 1]),
    ]:
        for elapsed in times:
            result = Measurement([("a", 1, "E8B7BE43")], 0, peak, elapsed, 0, 0)
            config = Config("rencrc", workers=workers)
            samples.append(Trial(config, "warm", 1, result, None))
    assert summarize(samples, 3, 1)["winner"]["workers"] == 2


if __name__ == "__main__":
    test_wrong_crc_cannot_win()
    test_storage_evidence_is_required()
    test_ranking_requires_complete_groups_then_breaks_ties()
