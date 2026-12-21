"""Measurement and qualification shared by CPU benchmark workloads."""

import json
import os
import resource
import subprocess
import time
from dataclasses import asdict, dataclass
from pathlib import Path
from statistics import median

from corpus import MIB, Corpus, prepare


@dataclass(frozen=True, slots=True)
class Config:
    engine: str
    buffer: int = MIB
    workers: int = 1


CONFIGS = [Config("raw"), Config("xencrc", 65536)] + [
    Config("rencrc", size, workers)
    for size in (65536, MIB, 4 * MIB)
    for workers in (1, 2, 4, 8)
]


@dataclass(frozen=True, slots=True)
class Measurement:
    rows: list[tuple[str, int, str | None]]
    read_bytes: int | None
    peak_kib: int
    elapsed_ns: int
    user_s: float
    system_s: float


def measure(command: list[str], cwd: Path) -> Measurement:
    env = dict(os.environ, PYTHONDONTWRITEBYTECODE="1")
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    start = time.monotonic_ns()
    output = subprocess.check_output(command, cwd=cwd, env=env, timeout=600)
    elapsed = time.monotonic_ns() - start
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    results, counters = output.splitlines()
    storage, rss = json.loads(counters)
    if type(rss) is not int or rss <= 0:
        raise OSError(f"invalid RSS: {rss}")
    rows = [(name, length, crc) for name, length, crc in json.loads(results)]
    return Measurement(
        rows, storage, rss, elapsed,
        after.ru_utime - before.ru_utime, after.ru_stime - before.ru_stime,
    )


@dataclass(frozen=True, slots=True)
class Trial:
    config: Config
    condition: str
    resident_bytes: int | None
    measurement: Measurement | None
    reason: str | None

    @property
    def valid(self) -> bool:
        return self.reason is None and self.measurement is not None


def trial(corpus: Corpus, config: Config, command: list[str], *, cold: bool) -> Trial:
    condition = "cold" if cold else "warm"
    try:
        cached = prepare(corpus, cold)
    except (OSError, subprocess.SubprocessError, ValueError, AttributeError) as error:
        return Trial(config, condition, None, None, f"inconclusive: {error}")
    if cached != (0 if cold else corpus.size):
        return Trial(config, condition, cached, None, "inconclusive: residency")
    result = measure(command, corpus.directory.parent)
    return Trial(config, condition, cached, result, qualify(corpus, config, result, cold))


def qualify(corpus: Corpus, config: Config, result: Measurement, cold: bool) -> str | None:
    expected = [
        (name, length, None if config.engine == "raw" else crc)
        for name, length, crc in corpus.reference
    ]
    if result.rows != expected:
        return "result mismatch"
    storage = result.read_bytes
    if type(storage) is not int or (storage < corpus.size if cold else storage != 0):
        return "inconclusive: storage counters"
    return None


@dataclass(frozen=True, slots=True, order=True)
class Median:
    elapsed_ns: float
    peak_kib: float
    workers: int
    buffer: int
    engine: str


def summarize(samples: list[Trial], runs: int, size: int) -> dict:
    medians = []
    for config in CONFIGS:
        valid = [
            t.measurement for t in samples
            if t.config == config and t.valid and t.measurement is not None
        ]
        if len(valid) == runs:
            medians.append(Median(
                median(m.elapsed_ns for m in valid), median(m.peak_kib for m in valid),
                config.workers, config.buffer, config.engine,
            ))
    best = min((m for m in medians if m.engine == "rencrc"), default=None)
    return {
        "accepted": sum(t.valid for t in samples),
        "attempted": len(samples),
        "winner": asdict(best) if best else None,
        "medians": [
            dict(asdict(m), mib_s=size * 1e9 / MIB / m.elapsed_ns) for m in medians
        ],
    }
