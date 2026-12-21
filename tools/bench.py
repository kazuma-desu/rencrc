# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
# How to run: python3 tools/bench.py cpu --profile season --runs 5 --dir D
"""Benchmark CPU jobs, or pair the tuned season job with the isolated GPU runner."""

import argparse
import hashlib
import json
import os
import platform
import random
import signal
import subprocess
import sys
from collections.abc import Mapping, Sequence
from dataclasses import asdict
from pathlib import Path
from typing import Protocol

ROOT = Path(__file__).resolve().parents[1]
BENCH = ROOT / "benches"
sys.dont_write_bytecode = True
sys.path.insert(0, str(BENCH))

import paired
import trials
from corpus import MIB, PROFILES, SEED, Corpus, fixtures
from trials import (
    CONFIGS,
    Config,
    Measurement,
    Trial,
    measure,
    qualify,
    trial,
)

PIN = "58d47c0a4999835ca32acf8ef77362f3d6474e29"
SOURCE_SHA = "29862a24268997176f27a7774f4b31bbe726ead11b8efaae7a121b15e1aec42d"
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", BENCH / "target")).resolve()
RUNNER = TARGET / "release/rencrc-bench"
Json = str | int | float | None | Mapping[str, "Json"] | Sequence["Json"]


class CpuReports(Protocol):
    """JSON boundary of the frozen task 9 trial module."""

    def summarize(
        self, samples: list[Trial], runs: int, size: int
    ) -> Mapping[str, Json]: ...


reports: CpuReports = trials


class Arguments(argparse.Namespace):
    """Attributes populated by argparse subcommands."""

    action: str = ""
    profile: str = ""
    inject: str = ""
    dir: Path = Path()
    runs: int = paired.RUNS


def text(*args: str | Path) -> str:
    return subprocess.check_output(args, text=True, timeout=30).strip()


def digest(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def legacy() -> tuple[str, Path]:
    project = Path(os.environ["XENCRC_ROOT"]).resolve()
    python = str(Path(os.environ["XENCRC_PYTHON"]).absolute())
    source = project / "src/xencrc/core/crc32.py"
    if (
        text("git", "-C", project, "rev-parse", "HEAD") != PIN
        or digest(source) != SOURCE_SHA
    ):
        raise SystemExit("unexpected XenCRC revision or calculator")
    check = (
        "import sys, importlib.metadata as m; "
        "print(m.version('pycrc32'), sys.prefix != sys.base_prefix)"
    )
    if text(python, "-IB", "-c", check) != "0.3.0 True":
        raise SystemExit("requires isolated pycrc32 0.3.0")
    return python, source


def command(config: Config, directory: Path, xen: tuple[str, Path] | None) -> list[str]:
    if config.engine == "rencrc":
        return [str(RUNNER), str(directory), str(config.buffer), str(config.workers)]
    if xen is None:
        raise SystemExit("missing legacy environment")
    python, source = xen
    return [
        python,
        "-IB",
        str(BENCH / "reader.py"),
        str(directory),
        str(source) if config.engine == "xencrc" else "",
    ]


def negative() -> int:
    corpus = Corpus(Path("."), [], [("vector", 9, "CBF43926")], 9)
    config = Config("rencrc")
    bad = Measurement([("vector", 9, "00000000")], 0, 1, 1, 0, 0)
    reason = qualify(corpus, config, bad, False)
    sample = Trial(config, "warm", 9, bad, reason)
    summary = reports.summarize([sample], 1, 9)
    print(json.dumps({**summary, "reason": reason}))
    return int(not sample.valid)


def cpu(corpus: Corpus, runs: int, out: Path, xen: tuple[str, Path]) -> dict[str, Json]:
    groups: dict[str, list[Trial]] = {"cold": [], "warm": []}
    with out.open("x") as log:
        for index in range(runs):
            order = list(CONFIGS)
            random.Random(SEED + index).shuffle(order)
            for config in order:
                argv = command(config, corpus.directory, xen)
                for cold in (True, False):
                    sample = trial(corpus, config, argv, cold=cold)
                    measurement = sample.measurement
                    rate = (
                        corpus.size * 1e9 / MIB / measurement.elapsed_ns
                        if measurement and sample.valid
                        else None
                    )
                    record = dict(
                        asdict(sample),
                        run=index + 1,
                        argv=argv,
                        bytes=corpus.size,
                        mib_s=rate,
                    )
                    print(json.dumps(record), file=log, flush=True)
                    if sample.reason == "result mismatch":
                        raise SystemExit(
                            f"result mismatch: {out}, run {index + 1}, {config}"
                        )
                    groups[sample.condition].append(sample)
            print(
                out.stem,
                index + 1,
                {k: sum(s.valid for s in v) for k, v in groups.items()},
                flush=True,
            )
    return {
        key: reports.summarize(group, runs, corpus.size)
        for key, group in groups.items()
    }


def save(path: Path, payload: Mapping[str, Json]) -> None:
    with path.open("x") as output:
        json.dump(payload, output, indent=2)
        print(file=output)


def memory(corpus: Corpus) -> dict[str, Json]:
    config = Config("rencrc")
    argv = command(config, corpus.directory, None)
    result = measure(argv, corpus.directory.parent)
    if result.rows != corpus.reference:
        raise SystemExit("memory measurement result mismatch")
    return dict(asdict(result), argv=argv, config=asdict(config))


def check_memory(report: Mapping[str, Mapping[str, Json]]) -> int:
    control = report["control"]["peak_kib"]
    sparse = report["sparse"]["peak_kib"]
    if type(control) is not int or type(sparse) is not int:
        raise SystemExit("invalid peak RSS")
    print(f"peak KiB: control={control} sparse={sparse} growth={sparse - control}")
    return int(max(control, sparse) > 65536 or sparse - control > 8192)


def benchmark(args: Arguments) -> int:
    directory = args.dir.absolute()
    profile = args.profile
    xen = legacy() if args.action == "cpu" else None
    pairing = args.action == "paired"
    default_out = "task-10-gpu" if pairing else "task-9-cpu"
    output = Path(os.environ.get("BENCH_OUT", default_out)).absolute() / profile
    output.mkdir(parents=True, exist_ok=False)
    manifest = BENCH / "Cargo.toml"
    _ = subprocess.run(
        ["cargo", "build", "--release", "--locked", "--manifest-path", manifest],
        check=True,
        timeout=600,
        cwd=ROOT,
    )
    meta = {
        "args": sys.argv,
        "seed": SEED,
        "os": platform.platform(),
        "python": sys.version,
        "cpu": text("lscpu"),
        "mount": text("findmnt", "-T", directory),
        "drive": text("lsblk", "-o", "NAME,MODEL,SIZE,ROTA"),
        "rust": text("rustc", "-Vv"),
        "cargo": text("cargo", "-V"),
        "commit": text("git", "-C", ROOT, "rev-parse", "HEAD"),
        "runner_sha256": digest(RUNNER),
        "lock_sha256": digest(BENCH / "Cargo.lock"),
        "xencrc": [PIN, SOURCE_SHA, text(xen[0], "-V"), "pycrc32 0.3.0"]
        if xen
        else None,
    }
    if pairing:
        paired.build(TARGET)
        meta.update(
            gpu_sha256=digest(paired.BINARY),
            gpu_lock_sha256=digest(paired.CRATE / "Cargo.lock"),
        )
    save(output / "settings.json", meta)
    adapter = paired.edges(directory, output) if pairing else None
    report: dict[str, Mapping[str, Json]] = {}
    for name, count, size in PROFILES[profile]:
        if pairing and name != "season":
            continue
        with fixtures(directory, count, size) as corpus:
            reference = output / f"{name}.reference.json"
            save(reference, {"allocated": corpus.allocated, "files": corpus.reference})
            if adapter is not None:
                if digest(reference) != paired.SEASON_SHA:
                    raise SystemExit("fixture inventory differs from verified season")
                runners = paired.Runners(
                    command(paired.CPU, corpus.directory, None), adapter
                )
                report[name] = runners.season(corpus, output)
            elif xen:
                report[name] = cpu(corpus, args.runs, output / f"{name}.jsonl", xen)
            else:
                report[name] = memory(corpus)
    save(output / "report.json", report)
    print("Finished profile", profile, output, flush=True)
    if pairing:
        print(json.dumps(report))
        return int(not report["season"]["parity"])
    return 0 if xen else check_memory(report)


def interrupt(_signum: int, _frame: object) -> None:
    raise KeyboardInterrupt


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    actions = parser.add_subparsers(dest="action", required=True)
    _ = actions.add_parser("self-test").add_argument(
        "--inject", choices=["bad-crc", "device-loss", "threshold"], required=True
    )
    pair = actions.add_parser("paired")
    _ = pair.add_argument("--profile", choices=["season"], required=True)
    _ = pair.add_argument(
        "--runs", type=int, choices=[paired.RUNS], default=paired.RUNS
    )
    _ = pair.add_argument("--dir", type=Path, required=True)
    bench = actions.add_parser("cpu")
    _ = bench.add_argument("--profile", choices=["season", "edges"], required=True)
    _ = bench.add_argument("--runs", type=int, default=5)
    _ = bench.add_argument("--dir", type=Path, required=True)
    rss = actions.add_parser("memory")
    _ = rss.add_argument("--dir", type=Path, required=True)
    rss.set_defaults(profile="memory")
    args = parser.parse_args(namespace=Arguments())
    _ = signal.signal(signal.SIGTERM, interrupt)
    if args.action == "self-test":
        if args.inject == "device-loss":
            paired.build(TARGET)
            return paired.loss_test()
        if args.inject == "threshold":
            return paired.threshold_test()
        return negative()
    if args.action == "cpu" and args.runs < 1:
        parser.error("runs must be positive")
    return benchmark(args)


if __name__ == "__main__":
    sys.exit(main())
