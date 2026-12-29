# Retired Radeon CRC32 experiment — keep the CPU backend

The isolated hashing experiment was retired on December 29, 2026 after
the follow-up below. This is an engineering decision about the measured
implementation, not proof that GPU CRC32 cannot be useful. Desktop GPU
rendering is unaffected.

## December 29 follow-up

Measured revision: `3a207c6ecdae9e330d90dbc2e71dadc03145de7c`.
Fresh locked release builds ran on the same Ryzen AI MAX+ 388 / Radeon 8060S,
Linux x86-64, Vulkan RADV, Mesa 26.3.3-arch3.1. No algorithm was changed.

Five repetitions of each configuration and condition were measured, with
rotating engine order. Every run matched the independent streaming zlib
reference. All 60 timed runs met the cache and storage-counter requirements;
all 20 GPU runs reported the native adapter, no device loss and zero CPU
fallbacks. The native short-read and boundary tests passed as well.

| Workload / condition | CPU default | CPU tuned | GPU |
| --- | ---: | ---: | ---: |
| 1 × 1 GiB, disk-backed | 309.324 ms | 304.955 ms | 428.575 ms |
| 1 × 1 GiB, fully cached | 65.960 ms | 59.875 ms | 195.399 ms |
| 8 × 128 MiB, disk-backed | 315.812 ms | 304.543 ms | 341.563 ms |
| 8 × 128 MiB, fully cached | 70.227 ms | 27.598 ms | 131.050 ms |

These are median process launch-to-exit times, including GPU initialization,
transfers, synchronization, CPU combination, reporting and exit—not isolated
shader throughput. CPU default is one worker / 1 MiB; CPU tuned is up to eight
workers / 64 KiB. Both use one reader for the single-file case. GPU uses up
to eight readers / 8 MiB. Fixture generation, oracle calculation, binary and
shader-cache priming, and input-cache preparation are outside timing.

Disk-backed runs began with zero resident input pages and reported storage
reads at least equal to the logical input size. Cached runs began fully
resident and reported zero storage reads. No global cache flush was used.

For the cached batch, median peak process RSS was 4,272 KiB for tuned CPU
and 115,416 KiB for GPU. GPU also used more process CPU time in every measured
case; cached-batch medians were 0.621 CPU-seconds versus 0.209 for tuned CPU.
GPU device memory and power were not measured.

### What this does and does not establish

The prototype was slower than both CPU configurations in every case. It
never met the existing shipping gate of at least 20% less elapsed time than
tuned CPU. Together with the earlier full-season result, that supports
removing its ongoing CI and dependency maintenance.

There is room to design a different implementation: the current reader waits
for each chunk's GPU readback before continuing, combines block CRCs on the
CPU, and creates a device and pipeline for every process. We did not test a
persistent device, overlapped pipeline, different shader, discrete GPU,
already-GPU-resident data, power consumption, or a real network share.
Those omissions prevent a general claim that GPUs are useless.

The desktop was in normal use, not an exclusive benchmark environment.
Individual cached single-file times varied substantially; all samples were
kept and medians reported. The disk-backed gap is not a universal drive-speed
claim, and the results do not predict NAS performance.

### Evidence and recovery

The owner-local evidence directory is
`../.omo/evidence/gpu-audit-2026-12-29/` relative to the repository root.
It contains the predeclared protocol, comparison script, per-run JSONL,
fixture inventories, GPU receipts, source/binary hashes, native test output,
and a full source archive of the measured revision. Generated fixture files
were removed after each workload; raw measurements and binaries were kept.

The complete experiment and its original runners remain recoverable from
the measured Git revision above. Restore that revision in a separate checkout
to reproduce the historical commands below. The follow-up `compare.py` uses
that checkout's `benches` and `tools` modules; point its `ROOT` at the restored
checkout and use a fresh evidence directory to repeat `single` and `batch`.

## December 21 full-season result

The Linux x86-64 prototype passed CRC parity but did **not** qualify for
shipping on December 21, 2026. Five storage-backed pairs on a Ryzen AI MAX+
388 and integrated Radeon 8060S (Vulkan, RADV, Mesa 26.3.1-arch3.5) gave:

| 12 × 1 GiB, file-local eviction | Tuned CPU | GPU experiment |
| --- | ---: | ---: |
| Median launch to exit | 1,818.580 ms | 1,848.313 ms |
| MiB/s at median time | 6,756.9 | 6,648.2 |
| Median process peak RSS | 4,252 KiB | 114,624 KiB |

The cutoff was **1,454.864 ms**, or 80% of the fresh CPU median. GPU time was
1.01635 times CPU time. Even the fastest GPU run (1,846.381 ms) took longer
than the slowest CPU run (1,824.671 ms). This is a decision about this
implementation and workload, not a general ranking of CPUs and GPUs.

**Warm: inconclusive.** All ten attempts fell short of full residency. The
maximum was 4,785,283,072 of 12,884,901,888 bytes. No partially cached runs
were timed or combined with cold data. There was no GPU hashing backend
switch; the prototype was a separate, unpublished Cargo workspace.

## What was measured

The comparison reuses the [CPU harness](benchmarks.md), its verified season
inventory and only its 8-worker × 65,536-byte Calculate configuration. Each
pair alternates CPU-first and GPU-first across repetitions. Both use the
same generated files, native discovery and identity checks, with up to eight
file readers. Preparation, builds and the independent streaming zlib oracle
are outside the timed interval. Process startup, GPU device and pipeline
creation, all reading, transfers, synchronization, readback, ordered
combination, JSON reporting and process exit are inside.

Each GPU reader reuses an 8 MiB input buffer. One shader invocation computes
one finalized reflected IEEE CRC32 over at most 1,024 bytes. Only the upload
is padded. The host combines results in increasing file order with
`crc32fast::Hasher::combine`, using the actual length of each block. The
season took 1,536 dispatches per GPU process, with no fallback. All 120
season file results matched. Separate checks include empty, `123456789`,
unaligned tails, seeded short reads and 4 GiB + 1,027 bytes (`B2323F62`).

Only the identified Vulkan 8060S on RADV is accepted. Device loss discards
the partial state. The experiment warns and reopens the file once for a
complete CPU calculation, checking identity and timestamps before and after
the read. A changed source fails. A fallback never earns a GPU timing.

## Reproduce the historical season experiment

These commands require the pre-retirement revision identified above.

Use the CPU harness's Linux prerequisites, the native Radeon Vulkan driver
and an empty, owned local disk directory with at least 13 GiB free after
building. No XenCRC installation is needed. Set `D` to that absolute
directory, `BENCH_OUT` to a fresh output root outside it, and
`CARGO_TARGET_DIR` and `GPU_TARGET_DIR` to distinct, private absolute build
directories on disk. From the checkout root:

```sh
python3 tools/bench.py self-test --inject threshold
python3 tools/bench.py self-test --inject device-loss
python3 tools/bench.py paired --profile season --runs 5 --dir "$D"
```

The loss test destroys its own logical device after the first real readback;
it does not reset the hardware. The paired command builds both locked release
runners. It writes `season/{settings.json,parity.jsonl,season.reference.json,
season.jsonl,*.device.json,report.json}` under `BENCH_OUT`. Read the two
verdicts, not just the command exit status. A successful experiment can
report `not-qualified` or `inconclusive`.

Every cold leg needs zero resident bytes immediately before launch and
process storage reads at least as large as the corpus. Warm needs full
residency and zero storage reads. Counters are process-wide, not a physical
drive trace. Only five complete pairs in a single condition can qualify;
every measured file and edge must match the oracle. No global cache flush.
The fixture subdirectories are disposable; keep the JSON evidence.
