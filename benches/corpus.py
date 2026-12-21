"""Owned, reproducible Linux benchmark fixtures and file-local cache preflight."""

import os
import random
import shutil
import subprocess
import zlib
from collections.abc import Iterator
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path
from tempfile import TemporaryDirectory

MIB = 1 << 20
GIB = 1 << 30
SEED = 20261221
PROFILES = {
    "season": [("single", 1, GIB), ("season", 12, GIB)],
    "edges": [("large", 1, 5 * GIB), ("small", 1000, 65536)],
    "memory": [("control", 1, MIB), ("sparse", 1, 8 * GIB)],
}


@dataclass(frozen=True, slots=True)
class Corpus:
    directory: Path
    files: list[Path]
    reference: list[tuple[str, int, str]]
    allocated: int

    @property
    def size(self) -> int:
        return sum(row[1] for row in self.reference)


def generate(path: Path, size: int, rng: random.Random) -> int:
    with path.open("xb") as out:
        if size == 8 * GIB:
            out.truncate(size)
        else:
            for offset in range(0, size, MIB):
                out.write(rng.randbytes(min(MIB, size - offset)))
        out.flush()
        os.fsync(out.fileno())
    allocated = path.stat().st_blocks * 512
    if (allocated < size) != (size == 8 * GIB):
        raise OSError(f"unexpected allocation for {path}: {allocated}/{size}")
    return allocated


def oracle(path: Path) -> tuple[str, int, str]:
    crc = 0
    with path.open("rb") as stream:
        while block := stream.read(MIB):
            crc = zlib.crc32(block, crc)
        return path.name, stream.tell(), f"{crc:08X}"


@contextmanager
def fixtures(parent: Path, count: int, size: int) -> Iterator[Corpus]:
    mount = subprocess.check_output(
        ["findmnt", "-nro", "FSTYPE,SOURCE", "-T", parent], text=True, timeout=10
    )
    if not mount.startswith(("btrfs /dev/", "ext4 /dev/", "xfs /dev/")):
        raise OSError(f"requires local disk storage: {mount}")
    if parent.is_symlink() or parent.stat().st_uid != os.getuid() or any(parent.iterdir()):
        raise OSError(f"requires an owned empty directory: {parent}")
    if shutil.disk_usage(parent).free < count * size + GIB:
        raise OSError(f"insufficient space in {parent}")
    rng = random.Random(SEED)
    with TemporaryDirectory(dir=parent, prefix="rencrc-") as tmp:
        directory = Path(tmp)
        files = [directory / f"{i:04}.mkv" for i in range(count)]
        allocated = sum(generate(path, size, rng) for path in files)
        reference = [oracle(path) for path in files]
        if any(length != size for _, length, _ in reference):
            raise OSError(f"short fixture in {directory}")
        yield Corpus(directory, files, reference, allocated)


def resident(corpus: Corpus) -> int:
    output = subprocess.check_output(
        ["fincore", "-bnro", "RES,SIZE", "--", *corpus.files], text=True, timeout=60
    )
    rows = [tuple(map(int, line.split())) for line in output.splitlines()]
    if len(rows) != len(corpus.files) or sum(n for _, n in rows) != corpus.size:
        raise OSError("incomplete fincore inventory")
    if any(not 0 <= cached <= n for cached, n in rows):
        raise OSError("invalid fincore residency")
    return sum(cached for cached, _ in rows)


def prepare(corpus: Corpus, cold: bool) -> int:
    if cold:
        for path in corpus.files:
            with path.open("rb") as stream:
                os.posix_fadvise(stream.fileno(), 0, 0, os.POSIX_FADV_DONTNEED)
    else:
        cached = resident(corpus)
        if cached == corpus.size:
            return cached
        buffer = bytearray(MIB)
        for path in corpus.files:
            with path.open("rb") as stream:
                while stream.readinto(buffer):
                    continue
    return resident(corpus)
