# Linux CPU and storage baselines

Run from the checkout with Python 3.11+, the repository Rust toolchain,
`findmnt`, `lsblk`, `lscpu`, `fincore` and `/proc`. Use an **empty directory
you own** on local Btrfs, ext4 or XFS, with at least 13 GiB free. Do not use
a share. Use a fresh output root outside the corpus; existing profile results
are never overwritten. Stop other benchmarks first.

Set `XENCRC_ROOT` to an unchanged checkout at
`58d47c0a4999835ca32acf8ef77362f3d6474e29`. Set `XENCRC_PYTHON` to the
absolute Python in a separate virtual environment with `pycrc32==0.3.0`
installed from a wheel verified against that checkout's `uv.lock`. For
example, with a verified CPython 3.13 wheel and external paths:

```sh
uv venv --python 3.13 "$ENV_DIR"
export XENCRC_PYTHON="$ENV_DIR/bin/python" PYTHONDONTWRITEBYTECODE=1
uv pip install --offline --python "$XENCRC_PYTHON" "$WHEEL"
export BENCH_OUT="$EVIDENCE/task-9-cpu" CARGO_TARGET_DIR="$EVIDENCE/build"
export CARGO_BUILD_JOBS=4
cargo test --locked --manifest-path benches/Cargo.toml
python3 benches/test_bench.py
python3 tools/bench.py self-test --inject bad-crc  # expected exit 1
python3 tools/bench.py cpu --profile season --runs 5 --dir "$D"
python3 tools/bench.py cpu --profile edges --runs 5 --dir "$D"
python3 tools/bench.py memory --dir "$D"
```

Each invocation builds the standalone locked release runner. `season` measures
1 × 1 GiB and 12 × 1 GiB separately; `edges` measures 1 × 5 GiB and
1,000 × 64 KiB. Each workload resets Python `Random(20261221)` and writes
`randbytes` in 1 MiB blocks (short final block), in ascending filename order.
Allocation checks, fsync, a streaming zlib reference pass and cache preparation
are untimed. Only the private temporary subdirectory is cleaned up on exit.
Keep the seed and reference inventory, not the corpus, for paired trials.

The timed interval includes process launch, sorted directory discovery, reading,
per-file JSON output and exit. Raw sequential reads omit hashing (null CRC);
XenCRC uses its original 64 KiB streaming calculator with `-IB`, not its UI.
The Rust process calls the shared Calculate job with 64 KiB, 1 MiB or 4 MiB
per worker and 1, 2, 4 or 8 requested workers. Active readers cannot exceed
file count. One reader remains the default for unknown storage.

`settings.json` identifies the environment. Each JSONL row records a trial,
including command, wall nanoseconds, child CPU seconds, peak KiB, residency,
storage read bytes and file results. Run order is shuffled by seed plus
zero-based repetition. Cold uses only file-local `POSIX_FADV_DONTNEED`, zero
resident bytes and at least the logical size in process storage reads. Warm
requires full residency and no process storage reads. An unsupported or
unverified condition is inconclusive, not evidence of speed. No global flush.
These are host observations, not a guarantee of physical media access.

`report.json` ranks only complete groups by median elapsed time, then median
peak RSS, then fewer workers. Compare within one workload and condition only.
A mismatch aborts without publishing a winner. Sparse 8 GiB versus 1 MiB is
only an RSS check (64 MiB maximum, ≤8 MiB growth), never disk throughput.
The Rust test simulates delayed two-byte reads, not NAS performance.
