"""Linux season gate. Imported by bench.py after loading the task 9 harness."""

import json
import os
import random
import subprocess
from collections.abc import Callable
from dataclasses import asdict, dataclass, replace
from pathlib import Path
from statistics import median
from tempfile import TemporaryDirectory
from typing import Final

from corpus import GIB, MIB, SEED, Corpus, fixtures, oracle
from trials import Config, Measurement, Trial, measure, qualify, trial

CRATE: Final = Path(__file__).resolve().parents[1] / "experiments/gpu"
TARGET: Final = Path(os.environ.get("GPU_TARGET_DIR", CRATE / "target")).resolve()
BINARY: Final = TARGET / "release/rencrc-gpu"
CPU: Final = Config("rencrc", 65536, 8)
GPU: Final = Config("gpu", 8 * MIB, 8)
RUNS: Final = 5
# Byte-exact task 9 season.reference.json (including disk allocation).
SEASON_SHA: Final = "f48ce96390da0ea05984def295bc0a88f65ba7e001a95eb540d9d99c98c0eb29"


def build(cpu_target: Path) -> None:
    if TARGET == cpu_target:
        raise SystemExit("use separate CPU and GPU targets")
    _ = subprocess.run(
        ["cargo", "build", "--release", "--locked", "--target-dir", TARGET],
        cwd=CRATE,
        check=True,
        timeout=600,
    )


Adapter = tuple[str, str, str]
decode: Callable[[bytes | str], object] = json.loads


def receipt(path: Path, size: int, workers: int) -> Adapter:
    """No successful CPU restart, missing dispatch or substitute may count."""
    match decode(path.read_bytes()):
        case {
            "adapter": {
                "backend": "Vulkan",
                "type": "IntegratedGpu",
                "vendor": 0x1002,
                "device": 0x1586,
                "name": str(name),
                "driver": "radv",
                "driver_info": str(driver),
                "pci": str(pci),
            },
            "workers": int(readers),
            "chunk_bytes": GPU.buffer,
            "block_bytes": 1024,
            "gpu_bytes": int(processed),
            "dispatches": int(dispatches),
            "lost": False,
            "fallbacks": 0,
        } if (
            "Radeon 8060S" in name
            and driver
            and pci
            and readers == workers
            and processed == size
            and dispatches >= (size + GPU.buffer - 1) // GPU.buffer
        ):
            return name, driver, pci
        case _:
            raise OSError(f"unqualified GPU receipt: {path}")


def edges(parent: Path, output: Path) -> Adapter:
    """Real GPU vs streaming zlib, untimed for qualification."""
    adapter = None
    with (output / "parity.jsonl").open("x") as log:
        for name, size in [("split", 0), ("large", 4 * GIB + 1027)]:
            with fixtures(parent, 1, size) as corpus:
                directory = corpus.directory
                proof = output / f"{name}.device.json"
                argv = [str(BINARY), str(directory), str(proof)]
                reference = corpus.reference
                if name == "split":
                    _ = (directory / "vector").write_bytes(b"123456789")
                    _ = (directory / "tail").write_bytes(b"abc")
                    payload = random.Random(SEED).randbytes(2 * MIB + 3)
                    _ = (directory / "random").write_bytes(payload)
                    reference = [oracle(p) for p in sorted(directory.iterdir())]
                    argv.append("--split")
                try:
                    result = measure(argv, parent)
                except subprocess.SubprocessError as error:
                    raise SystemExit(
                        f"inconclusive: GPU edge run failed: {error}"
                    ) from error
                match = result.rows == reference
                record = {
                    "case": name,
                    "argv": argv,
                    "reference": reference,
                    "measurement": asdict(result),
                    "parity": match,
                }
                print(json.dumps(record), file=log, flush=True)
                if not match:
                    raise SystemExit(f"disqualified: GPU {name} CRC or length mismatch")
                total = sum(row[1] for row in reference)
                device = receipt(proof, total, len(reference))
                if adapter and device != adapter:
                    raise SystemExit("inconclusive: GPU adapter changed")
                adapter = device
    return adapter


def order(run: int) -> tuple[Config, Config]:
    return (CPU, GPU) if run % 2 else (GPU, CPU)


@dataclass(frozen=True, slots=True)
class Decision:
    verdict: str
    valid_pairs: int
    cpu_ns: int | None = None
    gpu_ns: int | None = None


def decision(samples: list[Trial], condition: str, parity: bool) -> Decision:
    """Only compare complete pairs, never pool samples across cache conditions."""
    times: dict[Config, list[int]] = {CPU: [], GPU: []}
    for run in range(1, RUNS + 1):
        pair = samples[2 * run - 2 : 2 * run]
        if tuple(t.config for t in pair) != order(run):
            continue
        if all(t.valid and t.condition == condition for t in pair):
            for sample in pair:
                if sample.measurement is not None:
                    times[sample.config].append(sample.measurement.elapsed_ns)
    valid = len(times[CPU])
    if not parity or any(t.reason == "result mismatch" for t in samples):
        return Decision("disqualified", valid)
    if len(samples) != RUNS * 2 or valid != RUNS:
        return Decision("inconclusive", valid)
    cpu = int(median(times[CPU]))
    gpu = int(median(times[GPU]))
    return Decision(
        "qualified" if 5 * gpu <= 4 * cpu else "not-qualified", valid, cpu, gpu
    )


@dataclass(frozen=True, slots=True)
class Runners:
    cpu_command: list[str]
    adapter: Adapter

    def attempt(
        self, corpus: Corpus, condition: str, proof: Path | None
    ) -> tuple[Trial, list[str]]:
        config, argv = CPU, self.cpu_command
        if proof is not None:
            config, argv = GPU, [str(BINARY), str(corpus.directory), str(proof)]
        try:
            sample = trial(corpus, config, argv, cold=condition == "cold")
        except (OSError, subprocess.SubprocessError, ValueError, TypeError) as error:
            reason = f"inconclusive: {error}"
            return Trial(config, condition, None, None, reason), argv
        if proof is not None and sample.valid:
            try:
                if receipt(proof, corpus.size, GPU.workers) != self.adapter:
                    raise OSError("GPU adapter changed")
            except (OSError, KeyError, ValueError, TypeError) as error:
                sample = replace(sample, reason=f"inconclusive: {error}")
        return sample, argv

    def season(
        self, corpus: Corpus, output: Path
    ) -> dict[str, bool | dict[str, str | int | None]]:
        groups: dict[str, list[Trial]] = {"cold": [], "warm": []}
        parity = True
        with (output / "season.jsonl").open("x") as log:
            for run in range(1, RUNS + 1):
                for condition, samples in groups.items():
                    proof = output / f"{condition}-{run}.device.json"
                    for position, config in enumerate(order(run), 1):
                        sample, argv = self.attempt(
                            corpus, condition, proof if config == GPU else None
                        )
                        result = sample.measurement
                        if sample.reason == "result mismatch":
                            parity = False
                        rate = (
                            corpus.size * 1e9 / MIB / result.elapsed_ns
                            if result and sample.valid
                            else None
                        )
                        record = dict(
                            asdict(sample),
                            run=run,
                            position=position,
                            argv=argv,
                            bytes=corpus.size,
                            mib_s=rate,
                        )
                        print(json.dumps(record), file=log, flush=True)
                        samples.append(sample)
                    print(condition, run, [s.reason for s in samples[-2:]], flush=True)
        return {
            "parity": parity,
            **{
                key: asdict(decision(group, key, parity))
                for key, group in groups.items()
            },
        }


def loss_test() -> int:
    """Destroy the device after its first readback, before hashing the tail."""
    with TemporaryDirectory() as tmp:
        root = Path(tmp)
        directory = root / "data"
        directory.mkdir()
        path = directory / "input.mkv"
        _ = path.write_bytes(random.Random(SEED).randbytes(GPU.buffer + 13))
        proof = root / "device.json"
        result = measure(
            [str(BINARY), str(directory), str(proof), "--device-loss"], root
        )
        device = decode(proof.read_bytes())
        expected = [oracle(path)]
        match device:
            case {
                "lost": True,
                "fallbacks": 1,
                "dispatches": 1,
                "gpu_bytes": GPU.buffer,
            }:
                ok = result.rows == expected
            case _:
                ok = False
        report = {
            "passed": ok,
            "device": device,
            "reference": expected,
            "measurement": asdict(result),
        }
        print(json.dumps(report))
        return int(not ok)


def threshold_test() -> int:
    """Synthetic boundary values exercise the real pair gate, not machine speed."""
    corpus = Corpus(Path("."), [], [("vector", 9, "CBF43926")], 9)
    outcomes: list[dict[str, str | int | None]] = []
    for elapsed, crc, expected in [
        (80, "CBF43926", "qualified"),
        (81, "CBF43926", "not-qualified"),
        (1, "00000000", "disqualified"),
    ]:
        samples: list[Trial] = []
        for run in range(1, RUNS + 1):
            for config in order(run):
                rows: list[tuple[str, int, str | None]] = [
                    ("vector", 9, "CBF43926" if config == CPU else crc)
                ]
                ns = 100 if config == CPU else elapsed
                result = Measurement(rows, 9, 1, ns, 0, 0)
                reason = qualify(corpus, config, result, True)
                samples.append(Trial(config, "cold", 0, result, reason))
        actual = decision(samples, "cold", True)
        case = {"cpu": 100, "gpu": elapsed, "crc": crc, "expected": expected}
        outcomes.append({**case, **asdict(actual)})
    print(json.dumps(outcomes))
    return int(any(item["expected"] != item["verdict"] for item in outcomes))
