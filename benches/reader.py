# /// script
# requires-python = ">=3.11"
# dependencies = ["pycrc32==0.3.0"]
# ///
# How to run: launched by tools/bench.py with the isolated interpreter.
"""Single-reader comparisons, using the release runner's two-line protocol."""

import json
import runpy
import sys
from pathlib import Path


def reads() -> int | None:
    try:
        for line in Path("/proc/self/io").read_text().splitlines():
            if line.startswith("read_bytes:"):
                return int(line.split()[1])
    except OSError:
        return None
    return None


def main() -> None:
    _, directory, calculator = sys.argv
    xen = runpy.run_path(calculator)["CRC32Calculator"]() if calculator else None
    buffer = bytearray(1 << 20)
    rows = []
    before = reads()
    for path in sorted(Path(directory).iterdir()):
        with path.open("rb") as stream:
            crc = None
            if xen:
                crc = xen.calculate_stream_crc32(stream)
            else:
                while stream.readinto(buffer):
                    continue
            rows.append((path.name, stream.tell(), crc))
    after = reads()
    storage = None if before is None or after is None else after - before
    print(json.dumps(rows, separators=(",", ":")))
    # ru_maxrss can include the parent image before exec. Match the Rust reader.
    status = Path("/proc/self/status").read_text().splitlines()
    peak = next(int(line.split()[1]) for line in status if line.startswith("VmHWM:"))
    print(json.dumps([storage, peak]))


if __name__ == "__main__":
    main()
