# Radeon season experiment — keep the CPU backend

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
were timed or combined with cold data. The application has no GPU dependency
or backend switch; the experiment is a separate, unpublished Cargo workspace.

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

## Reproduce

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
