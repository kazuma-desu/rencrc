# anime-crc32 - Work Plan

## TL;DR (For humans)
<!-- Fill this LAST, after the detailed plan below is written, so it summarizes the REAL plan. -->
<!-- Plain English for a non-engineer: NO file paths, NO todo numbers, NO wave/agent/tool names. -->

**Who this is for and what changes for them:** Anime collectors can check a season and preview filename edits without disturbing unrelated release details. Developers can automate the same decisions.

**What you'll get:** rencrc, an offline Rust library with command-line, keyboard and desktop interfaces on Linux, Windows and macOS. All three distinguish mismatches, missing tags and conflicting references.

**Why this approach:** One engine keeps edits consistent. A real season benchmark determines whether the GPU saves enough time to justify maintaining it.

**What it will NOT do:** Never overwrite another file, repair media by relabeling it, require a GPU or publish a release.

**Effort:** XL
<!-- Effort is exactly ONE band, never hours/days. Quick = single edit, minutes of agent work; Short = one focused change, a few files; Medium = multi-file feature in one session; Large = several waves, one long session; XL = multi-session or architectural work. A written duration is rewritten to a band. -->
**Risk:** High — filesystem guarantees and hardware performance must be proven on real machines.
**Decisions I made for you:** Keep the old projects separate, start with one reader on unknown storage and leave acceleration opt-in even when it qualifies. Compare GPUI and Rune with the same workload before choosing one desktop framework; test egui only if neither qualifies.

Your next move: start execution separately when ready. Full execution detail follows below.

---

> TL;DR (machine): XL, high risk; rencrc Rust library, CLI, TUI, GUI, native QA and gated GPU experiment.

## Scope
**Separate recovery authorized 2026-12-21:** Linux x86-64 first. Preserve Windows/macOS compatibility; native checks there deferred, never inferred. This supersedes the original all-platform gating below. Retain original partial run in Git de38fed. Owner delegated the choice: Rune + Rune Kit for production, GPUI comparison only. GPU experiments depend only on CPU baseline, not UI; conditional production integration follows measurement. No push/PR.
### Affected user and ideal state
<!-- From the draft ledger: who this touches and how they use the result, then one IS row per property with its reason, then one GAP row per difference with its reason. Every todo below closes a GAP row; ## Success criteria proves every IS row. -->
**Affected user:** Collectors checking episodes, remuxes and seasons locally or on mounted shares; operators automating collections; developers embedding file operations. Replace separate Python workflows with one consistent policy.

| Row | Statement | Reason |
| --- | --- | --- |
| IS-1 | Check and edit only intended tags, preserve bytes and existing destinations | Protect releases and distinguish stale references from corruption |
| IS-2 | Import a Rust API or script deterministic CLI outcomes offline | No parsing terminal presentation |
| IS-3 | Keyboard and desktop users control the same cancellable work | No feature drift across three OSes |
| IS-4 | Stream large inputs with bounded memory and measure the fastest correct path | Disk time and startup count |
| GAP-1 | XenCRC core/patterns.py:336 rewrites repeated punctuation; core/filename.py:219 checks before rename | A same-directory race can defeat that check |
| GAP-2 | python-zencrc/zencrc/crc32.py:34 reads whole files and verify_in_filename mixes reporting with logic | Unsuitable embedding and memory model |
| GAP-3 | Existing console projects lack the requested interactive pair and common release checks | Need shared jobs and native proof |
| GAP-4 | xencrc/tests/conftest.py:117 uses about 10 MB; tests/test_performance.py:19 checks >5 MiB/s | Cannot predict season throughput |

### Must have
All five components: shared Rust core, CLI, keyboard TUI, drag/drop desktop GUI and real GPU experiment. Linux x86-64, Windows x86-64 and macOS arm64 native test targets. Public open-source-ready, offline operation. Use Rust for a shared type-safe engine and native delivery, not a claimed speed win: XenCRC already streams through pycrc32 (src/xencrc/core/crc32.py:57; https://pypi.org/project/pycrc32/ documents Rust bindings). Go's hash/crc32 also supports IEEE; neither supplied checkout contains a Go implementation to evaluate. Reuse behavior and test ideas, not Python runtime dependencies or broad cleanup logic.

**Root contract:** `/home/kavintha/src/crc` is a non-Git container. During execution only, create a new empty sibling `rencrc/` there and initialize an independent local Git repository; never initialize the parent, nest in a legacy checkout, or replace an existing unrelated directory. If orchestration requires Git before starting, bootstrap this empty repo and an initial plan-only commit there first, copying the approved plan byte-for-byte to `.omo/plans/anime-crc32.md` inside it. Run execution from that repo. Paths below relative to its root; old sources relative to container, evidence external to disposable worktrees. Keep original plan authoritative. No remotes required.

### Must NOT have (guardrails, anti-slop, scope boundaries)
No automatic repair, overwrite, delete, linked rename, in-place media changes, hash suite, Python bindings, mandatory GPU, telemetry, paid infrastructure, publication, or edits to either old checkout. CRC32 detects accidental changes, not authenticity. No hidden feature reduction if hardware is unavailable.

## Verification strategy
> Zero human intervention - all verification is agent-executed.
- Test decision: TDD with Rust unit/integration tests and generated temporary fixtures. Define tests named below in the owning task. Run from repo root; `R` below means the built release executable `target/release/rencrc` (`.exe` on Windows); `D` is a fresh absolute disposable fixture directory per scenario. Replace tokens with their paths, quote paths, never use real media for writes. Test helpers create fixture bytes `123456789` (no newline, IEEE `CBF43926`), empty (`00000000`) and independent Python stdlib `binascii.crc32` reference streams. Use byte snapshots and directory inventories before/after, not logs alone. Rerun each scenario independently.
- Each evidence stem below lives under the evidence directory defined below with OS/arch suffix. Save exact commands/actions, input inventory, exit, stdout/stderr, timings where relevant, screenshots for visual states, post-state and cleanup receipts. Terminate owned sessions, verify no residual processes/fixtures. Never count unavailable platform, silent skip, stale binary or simulated GPU as passing.
- Evidence: <attemptDir>/task-<N>-anime-crc32.<ext> (attemptDir = result.currentAttemptDir from await agentToolkit.status() in a JS eval cell after importing agentToolkit with await import(`${env("OMO_AGENT_TOOLKIT_SDK_ROOT")}/sdk.js`), .omo/evidence/ulw/<session>/<goalId>/a<attempt>; outside ulw-loop use .omo/evidence/)

## Execution strategy
### Parallel execution waves
W1 foundation → W2 independent policy modules and desktop comparison (task 12) → W3 shared jobs → W4 surfaces and benchmark in parallel → W5 acceleration decision → W6 packaged validation → independent final wave. Task 1 reserves binary entry points and features; task 8 alone adds the selected GUI dependencies in W4. Use separate target directories for concurrent builds. Don't expose unfinished commands in a shipping build.
> Two todos share a wave unless one reads what the other produces or both write the same file, generated artifact, schema, port or branch; shared setup (install, codegen, fixture, test server) is ONE todo the others depend on; every edge names its reason.

### Dependency matrix
| Todo | Writes (files, shared state) | Depends on (reason) | Blocks |
| --- | --- | --- | --- |
| 1 | Cargo.toml, Cargo.lock, src/lib.rs, tests/common, GLOSSARY.md | — | 2,3,4,12 |
| 12 | isolated prototypes outside package, docs/gui-decision.md | 1 fixtures | 8 |
| 2 | src/tags.rs, tests/tags.rs | 1 types | 5 |
| 3 | src/sfv.rs, tests/sfv.rs | 1 types | 5 |
| 4 | src/files.rs, tests/files.rs | 1 types | 5 |
| 5 | src/jobs.rs, tests/jobs.rs, exports | 2–4 policy inputs | 6–9 |
| 6 | src/bin/rencrc.rs, tests/cli.rs, docs/result-v1.schema.json | 5 public API | 10,11 |
| 7 | src/bin/rencrc-tui/, tests/tui.rs | 5 job events | 10,11 |
| 8 | src/bin/rencrc-gui/, tests/gui.rs, Cargo.toml and lock | 5 job events, 12 choice | 11 |
| 9 | benches/, tools/bench.py, bench report | 5 CPU path | 10 |
| 10 | experiments/gpu/, tools/bench.py, optional engine and surface wiring, lock and benchmark results | 9 frozen baseline; adapters only for qualified integration | 11 |
| 11 | docs, README, CI, packaging, tests/parity.rs | 6–8 surfaces and 10 release decision | F1–F4 |

## Todos
> Implementation + Test = ONE todo. Never separate.
<!-- APPEND TASK BATCHES BELOW THIS LINE WITH edit/apply_patch - never rewrite the headers above. -->
- [x] 1. Establish a streaming Rust library and independent fixtures
  Recommended task executor category: deep
  Closes: GAP-2, GAP-4 | W1 | Dependencies and write ownership: matrix.
  References: Scope root contract, XenCRC core/crc32.py:57, https://docs.rs/crc32fast/ and https://pkg.go.dev/hash/crc32. Use stable Rust 2024, one package `rencrc`, library default. Explicit Cargo binary targets `rencrc`, `rencrc-tui`, `rencrc-gui` require `cli`, `tui`, `gui` respectively, using clap, ratatui/crossterm and a desktop dependency selected by task 12. Reserve compilable entry files at matrix paths (`main.rs` for directories) returning nonzero unavailable until W4, and W2 module files. Lock compatible dependencies (serde/serde_json, regex, tempfile, OS bindings rustix/windows-sys/libc). Keep UI and GPU dependencies out of minimal library build. Pin exact toolchain in rust-toolchain.toml. Document accepted terms in GLOSSARY.md.
  Public `calculate` accepts `Read`, returns `io::Result<u32>`; use IEEE CRC32 via crc32fast, reusable 1 MiB buffer initially, short reads and Interrupted handled, never CRC32C. Return typed errors, no printing. Common fixtures include counting/failing readers and deterministic generated data.
  Acceptance and QA: `cargo test --lib stream_vectors` covers empty, standard vector, one-byte reads and randomized boundaries against independent oracle; `cargo test --lib stream_fault` injects a mid-read error and asserts no checksum. `cargo check --lib --no-default-features` succeeds. Evidence `task-1-stream.txt`.
  Commit: Y | feat(core): stream IEEE checksums without loading whole files

- [x] 2. Recognize exact tag spans and transform filenames losslessly
  Recommended task executor category: deep
  Closes: GAP-1 | W2 | References: XenCRC core/patterns.py safe/unsafe tables and :336; IS-1.
  Public `extract` returns non-overlapping byte spans in basename order with normalized u32 values. Strict: matched `[]`, `()`, `{}` enclosing exactly eight ASCII hex digits anywhere in the stem. A leading candidate before other title text needs explicit selection even alone. Extended additionally accepts bounded dot, dash, underscore, tilde or space-delimited eight hex tokens; exclude delimiters from bare token span, deduplicate spans, reject overlaps. Custom replaces defaults with one bounded Rust regex (≤1 KiB, compiled size ≤1 MiB), exactly one capture of eight ASCII hex digits, full nonempty match is the editable tag. Reject separators, invalid capture results and invalid expressions before edits. Use native paths; report undecodable names unsupported for tag work without lossy writes.
  Default append ` [CBF43926]` before final extension or at end if none. Dotfiles without suffix are extensionless. Remove selected span plus at most one preceding ASCII space, never normalize other text. Replace only captured digits using computed uppercase value; reformat preserves value, chooses brackets, parentheses or braces and uppercase/lowercase, keeps outside spacing. Explicit 1-based candidate selection required for ambiguous edits, scoped to one file. Reject empty stems after editing, invalid components, traversal and unchanged edits as nonwrites. No file reads in this module.
  Acceptance and QA: `cargo test --test tags roundtrip` exercises Unicode, multiple dots, all modes, repeated `--`, `[1080p]`, leading zeros and exact append/remove restoration; `cargo test --test tags ambiguous` rejects `[ABC12345] Show--01 [DEADBEEF].mkv` without selection and malformed custom captures, asserts item 2 alone is editable. Evidence `task-2-tags.txt`.
  Also assert exact output for `[Group] Show - 01 [20240101] [DEADBEEF].mkv` (ambiguous), `[DEADBEEF].mkv` (refuse empty stem), `[DEADBEEF] Show.mkv` (selected removal retains leading space), `.hidden`, extensionless names, platform length overflow and non-UTF names. Treat CLI paths literally, not as globs.
  Commit: Y | feat(tags): preserve unrelated release name characters

- [x] 3. Resolve supplied checksums and create or load SFV manifests
  Recommended task executor category: unspecified-low
  Closes: GAP-1, GAP-2 | W2 | References: python-zencrc/zencrc/crc32.py parse_sfv_line, xencrc/tests/data/sfv_samples, IS-1.
  Public `read_sfv` and `write_sfv` stream UTF-8, optional input BOM, LF/CRLF, blank and semicolon comment lines, parse last whitespace-separated eight-digit hex token preserving embedded spaces. Resolve relative to manifest directory, accept slash/backslash separators; forbid absolute paths, drive prefixes, `..`, links escaping root, duplicate normalized entries and malformed records with line diagnostics. Never resolve against process cwd. Generate sorted relative slash paths, uppercase values, exclude output itself; reject names not losslessly representable including newline or comment ambiguity. Stage in same directory, persist without clobber only after complete success; clean on failure. Supplied literal exactly eight hex digits for one file.
  Acceptance and QA: `cargo test --test sfv nested` writes and rereads `Season 1/01.mkv CBF43926` from another cwd; `cargo test --test sfv invalid` covers traversal, missing file, conflicting duplicate, invalid hex and existing output sentinel preserved. Evidence `task-3-sfv.txt`.
  Commit: Y | feat(sfv): round-trip relative manifests safely

- [x] 4. Discover inputs and enforce no-overwrite filesystem edits
  Recovery: restore archived task-4.patch; reproduce task-4-verify3.md in both input orders; require original spelling accepted by OS before explicit bypass, not just shortened form.
  Recommended task executor category: deep
  Closes: GAP-1 | W2 | References: XenCRC core/filename.py:219, IS-1, native rename documentation for each OS.
  Select all immediate regular files including hidden files; opt-in recursion and case-insensitive video filter `.mkv .mp4 .avi .webm .mov .m4v .ts .m2ts .mpg .mpeg .wmv .ogv`. Explicit regular files always accepted. Sort native paths deterministically, deduplicate repeated paths (not distinct hardlink names), report inaccessible inputs, skip symlinks/reparse points and special files without following them. Warn for same-directory matching subtitle stems with optional language suffix (`.ass .ssa .srt .vtt .sub .idx`), never propagate video tags. Independently selected companions use their own bytes.
  Snapshot native file identity, size, change/modified times before reading, compare open handle and path after and just before apply. Reject detected changes, duplicate destinations (all claimants), occupied destinations including broken links, and cross-directory moves. Do not chain renames into names vacated by this batch. Use same-directory atomic no-replace primitives Linux renameat2 RENAME_NOREPLACE, macOS renamex_np RENAME_EXCL, Windows MoveFileExW without replace/copy. Fail closed if unsupported, including mounted shares. No exists-then-ordinary-rename fallback. Document residual concurrent source mutation window; do not promise atomic batches.
  Acceptance and QA: `cargo test --test files selection` asserts Show.mkv, Show.en.ass, cover.jpg selected with warning and Extras/ ignored until recursion; `cargo test --test files races` injects destination creation and source swap before apply, unsupported primitive and case alias, verifies no clobber. Evidence `task-4-files.txt`.
  Commit: Y | feat(files): select regular inputs and refuse conflicting renames

- [x] 5. Share job scheduling, verification and preview/apply semantics
  Recommended task executor category: deep
  Closes: GAP-1–4 | W3 | References: tasks 1–4 and IS-1–4.
  Public `Job` holds operation, inputs, filters, recognition, output style, sources, optional selection and concurrency. `run(job, cancel, emit)` produces typed per-path results and summary plus immutable preview for writes. `apply(preview, cancel, emit)` consumes it once, revalidates source identity and destination safety, never silently recalculates a changed preview. Replacing requires explicit operation, display old/new. Sequential job queue per process; bounded file workers, initially one, user override 1–16, preserve input order in final results. Coalesce byte progress per worker, emit phase, path, index, bytes/total and terminal status. Cancel between chunks/files and before mutations, join workers, retain completed outcomes, no rollback. No display or subprocess in library.
  Calculate hashes every input. Extract only parses. Verify defaults to filename, or compares every explicitly requested source (filename, supplied literal, manifest) against one read per file. Manifest-only with no paths uses manifest entries. Explicit paths restrict checks to selection, missing requested manifest entries fail. Surface each comparison, report conflicting sources as failure even with one match. Never infer corruption or auto-repair. For multiple candidates show matches but fail unresolved ambiguity; selected candidate resolves it. Missing filename alone skips unless required; never ignore other requested comparisons. No successful comparisons means nonzero. Append skips any existing recognized tag without reading contents; remove/reformat require selected or unique safe tag, skip absent; replace requires an existing selected or unambiguous tag and hashes once. No operation mutates file contents. SFV creation also previews and needs apply.
  Acceptance and QA: `cargo test --test jobs season` covers all operations, 12 matches plus untagged cover, zero content reads for tagged append/extract/remove/reformat; `cargo test --test jobs adverse` covers contradictory SFV, no comparisons, strict missing tags, cancellation via progress callback, changed preview, and 24 proposed removals with two existing targets: exactly 22 applied, two conflicts, sentinel bytes unchanged. Evidence `task-5-jobs.txt`.
  Each successful edit returns exact old/new paths for the caller's rename record, not persistent history or an undo command. Stale inputs are nonwrites and failures (exit 1). Shared queue means common code, not a daemon. CLI `--apply` plans and applies in one invocation; an earlier preview is not persisted. Interactive previews are invalidated on option changes. No lossy case-only workaround; mark conflict if same-entry change cannot be performed safely.
  Commit: Y | feat(jobs): unify comparisons and cancellable rename previews

- [x] 6. Deliver a scriptable noninteractive CLI
  Recommended task executor category: unspecified-low
  Closes: GAP-1, GAP-2 | W4 | References: task 5 outcome rules; IS-2.
  `rencrc calculate|extract|verify|append|remove|replace|reformat PATH...`, `rencrc sfv create OUTPUT PATH...`, `rencrc sfv verify MANIFEST`. Flags `-r/--recursive`, `--video-only`, `--jobs N`, `--extended` or `--pattern REGEX`, `--select N`, `--format brackets|parentheses|braces`, `--lowercase`, `--filename`, `--sfv PATH`, `--expected HEX`, `--require-tag`, `--apply`, `--json`. Explicit verification sources additive; disallow unrelated flags, require one path for literal or selection. Preview by default, never prompt. Ctrl-C cancels. Exit 0 success including benign skips except empty verification; 1 mismatch, ambiguous, source/destination conflict, strict missing, empty selection or zero comparisons; 2 invalid request or I/O error; 130 cancelled. Highest applicable priority 130 > 2 > 1 > 0.
  Stdout JSON mode emits one versioned object `{version:1,operation,mode,results,summary,exit_code}`; results include path, status, candidates, calculated, comparisons (source, expected, outcome), destination, warnings and error code, absent fields null/empty arrays. Summary counts by status. Encode non-UTF paths losslessly as tagged native units in an additional field. No ANSI in structured output, diagnostics/progress stderr only; document syntax errors separately. Human output includes per-file and aggregate results, never color alone. Optional `rencrc tui` and `rencrc gui` launch packaged sibling binaries by absolute sibling path, report missing companion clearly; no CLI subprocess from either UI.
  Acceptance and QA: `cargo build --release --features cli --bin rencrc`; with D containing only `Show--01.mkv` vector run `R append D --json`, `R append D --apply`, `R verify D --json`, `R remove D --apply`; assert preview unchanged, exact `Show--01 [CBF43926].mkv`, match/0 and exact restoration. `R verify D --require-tag --json` exits 1; `R verify D --expected ZZ` exits 2. `cargo test --features cli --test cli` parses JSON and covers every command and exit. Evidence `task-6-cli.txt`.
  Commit `docs/result-v1.schema.json` with CLI. In the CLI test validate JSON and no ANSI for match 0, mismatch 1, 23 matches plus one missing 0 (strict 1), all missing 1, partial conflicts 1, unreadable then readable 2, and Ctrl-C on progress 130 with complete summary. Syntax errors may use stderr alone.
  Commit: Y | feat(cli): expose scriptable checks and explicit edits

- [x] 7. Build the keyboard-first TUI
  Recommended task executor category: visual-engineering
  Closes: GAP-3 | W4 | References: task 5, task 6 operation/option vocabulary (design only).
  `rencrc-tui [PATH...]`: focusable queue, job form, results table, detail inspector and summary. `n` add paths, Tab cycles fields, arrows select, Space toggles, Enter starts read/preview, `/` filters, `a` applies visible reviewed job after confirmation showing total including filtered rows, `c` cancels, `?` help, `q` quit. Include all nine workflows, pattern, source, style, selection, worker and discovery controls. Escape returns without mutation. Show old/new names, warnings and source comparisons without clipping in details. Restore terminal on errors, cancel and quit. No blocking work on render thread.
  Acceptance and QA: `cargo test --features tui --test tui` covers resize, Unicode and all form mappings. Build `cargo build --release --features tui --bin rencrc-tui`; drive real PTY with xterm.js at 100×30 and 60×18: `target/release/rencrc-tui D`, choose Append, Enter, inspect unchanged disk, `a`, confirm Yes, `q`, assert vector tag and restored terminal. Repeat with occupied target and cancel a queued job: conflict visible, sentinel unchanged and no pending edit. Evidence `task-7-tui/` screenshots, transcript, receipts.
  Commit: Y | feat(tui): review queued releases from the keyboard

- [x] 8. Build the desktop GUI
  Use Rune + Rune Kit revision c84f3504d67464814d8f3692144e5a0752a3530b, optional gui feature only. Reuse tested table, editable filter and inspector in .omo/evidence/recovery/previews/rune as design reference. Worker runs shared jobs; UI only maps controls, progress and results. No duplicate tag policy or filesystem checks. Escape control characters for display without changing raw paths. No dual UI layer. This Linux-first decision supersedes original comparison thresholds, not a claim of universal superiority.
  Recommended task executor category: visual-engineering
  Closes: GAP-3 | W4 | References: task 5, task 12 decision and task 6 vocabulary (design only). Use only the winner at its tested revision. For the two-candidate test select Remove, not Append (which skips tagged files).
  `rencrc-gui [PATH...]`: native file/folder pickers and drag/drop, same operation and option controls as TUI, queued jobs with cancellable progress, filterable results and accessible detail/preview table. Show candidate spans, separate source outcomes and conflict/skipped counts, explicit Apply with full job count independent of display filter. Keyboard navigation, text status beyond color, readable long Unicode names; close cancels and joins work. No browser or server.
  Acceptance and QA: `cargo test --features gui --test gui` exercises form mapping and stale-preview invalidation. Build `cargo build --release --features gui --bin rencrc-gui`; launch `target/release/rencrc-gui`, use OS automation to drop D, choose Append → Preview → Apply, verify exact tag and bytes. Repeat with two candidates; Apply blocked until explicit selection, Cancel leaves files intact. Inspect at 1280×800 and 800×600, close window, verify exit. Evidence `task-8-gui/` screenshots and actions.
  Commit: Y | feat(gui): preview release changes on desktop

- [x] 9. Measure end-to-end CPU and storage baselines
  Recommended task executor category: deep
  Closes: GAP-4 | W4 | References: task 5, XenCRC tests/test_performance.py:19 and core/crc32.py:57.
  Implement `tools/bench.py` and a release job runner. Generate seeded incompressible non-sparse fixtures outside measured time on owned storage after free-space check. One 1 GiB file, season of 12 × 1 GiB, one >4 GiB stream and 1,000 small files. Compare raw sequential reads, pinned XenCRC streaming calculator in isolated environment, and rencrc 64 KiB/1 MiB/4 MiB buffers × 1/2/4/8 workers. Keep data, discovery and reporting equivalent, disable interactive rendering. Record toolchain, commits, OS, drive, cache condition, wall time from process spawn through completed results, throughput, peak RSS, CPU, bytes and CRCs. Test warm separately from file-local eviction with verified storage reads (Linux use per-process I/O counters and file-specific cache advice); never flush system caches. Mark unsupported conditions inconclusive. Simulate short reads and high latency deterministically, not as NAS throughput. No writes to user shares. Keep single-reader default for unknown storage; choose fastest correct median configuration for comparison, ties lower memory then fewer workers.
  Acceptance and QA: `python3 tools/bench.py cpu --profile season --runs 5 --dir D` and `python3 tools/bench.py cpu --profile edges --runs 5 --dir D` record raw samples, all reference CRCs identical, bounded buffers independent of file length. `python3 tools/bench.py self-test --inject bad-crc` must exit nonzero excluding bad samples. Evidence `task-9-cpu/` raw JSON and report.
  Run XenCRC from an out-of-tree environment with `PYTHONDONTWRITEBYTECODE=1`. Compare `git status --porcelain --ignored` before/after in both old repos. Use 5 GiB and 1,000 × 64 KiB for edges. Require Linux `fincore` zero resident bytes immediately before cold reads, full residency before warm; record actual reads. `python3 tools/bench.py memory --dir D` measures single-worker CPU release peak RSS for 1 MiB and sparse 8 GiB: ≤64 MiB and growth ≤8 MiB; stream oracle, never time sparse data as disk throughput. No speed thresholds in unit tests.
  Commit: Y | perf(bench): measure file workloads against storage and XenCRC

- [x] 10. Prototype GPU hashing and enforce the shipping decision
  Recommended task executor category: ultrabrain
  Closes: GAP-4 | W5 | References: task 9, IS-4, https://zlib.net/manual.html (crc32_combine), https://docs.rs/wgpu/.
  Separate experimental Rust crate with wgpu compute, start on real Radeon 8060S via Vulkan. Process bounded chunks as independent ordered blocks, compute reflected IEEE CRCs with exact byte counts including tail, combine finalized values in file order using length-aware CRC concatenation, never plain XOR. Check empty, unaligned, random split and >4 GiB cases against CPU. Include adapter setup, staging, synchronization, readback, combination and result reporting. Reject software adapters. Reuse task 9 runner; five paired full-season trials alternating order with equivalent cache preparation per pair, warm and verified storage-backed separately. Record device/driver and all paired results. Never generalize a warm win to disk.
  Gate: exact parity in every trial and edge case, and `median(gpu elapsed) <= 0.80 * median(tuned CPU elapsed)` for the same hardware, workload and cache condition. No qualifying result: retain isolated experiment/report only, no distributed GPU dependency or flag. If qualified, expose opt-in `--backend cpu|gpu` and equivalent interactive and API selection only for validated profiles, default CPU; report unsupported requests, preserve CPU-only builds. On device loss discard partial CRC, revalidate identity and restart that file once on CPU with visible warning or fail if changed. Do not promote unmeasured platforms. Missing hardware is not a negative benchmark.
  Acceptance and QA: `python3 tools/bench.py paired --profile season --runs 5 --dir D` captures real adapter samples and verdict; `python3 tools/bench.py self-test --inject device-loss` checks no partial results, `python3 tools/bench.py self-test --inject threshold` checks 80/100 passes, 81/100 fails and mismatched CRC always disqualifies. Evidence `task-10-gpu/` raw JSON, parity and decision.
  Commit: Y | perf(gpu): qualify acceleration against measured CPU jobs

- [x] 11. Package and prove native parity offline
  Recommended task executor category: unspecified-high
  Closes: GAP-1–4 | W6 | References: tasks 1–10, IS-1–4.
  Add README with Rust import example, CLI/JSON schema, conventions, CLI migration notes, limitations, benchmark evidence, supported targets and offline use. Include dependency notices; leave licensing and name clearance to owner before any public release. No publication. Build local release archives (Linux tar.gz, Windows zip, macOS zip with GUI app bundle plus command binaries), SHA-256 checksums, unsigned local test artifacts clearly labeled. Keep optional GPU packaging separate per task 10. Provide `tools/package.py` and native CI matrix definition; no push, service activation or signing credentials. Use authorized native machines only; if unavailable record outstanding evidence, never claim cross-build as native proof.
  Acceptance and QA: on each OS `cargo test --workspace --all-features --locked`, `python3 tools/package.py --local`, unpack into clean path containing spaces, disconnect application network access, run packaged task 6–8 scenarios. `cargo test --all-features --test parity` compares all nine workflows including SFV create/verify, custom selection and conflicting-source fixtures across shared models. Drive each actual UI through each workflow too, compare resulting snapshots, test missing sibling launcher returns nonzero and original bytes intact. Evidence `task-11-native/` per OS, screenshots, inventories and archive digests.
  Commit: Y | build(release): validate offline native packages across platforms

- [x] 12. Compare GPUI and Rune before committing to a desktop framework
  Owner requests BOTH runnable Linux comparisons before selection. Supply fresh native captures, identical realistic inputs, shared existing library, idiomatic framework widgets and minimal dependencies. Keep preview crates out of production dependency graph. No cross-platform ranking.
  Recommended task executor category: visual-engineering
  Closes: GAP-3 | W2, before 8 | References: task 1 fixtures, https://www.gpui.rs/, https://github.com/anomalyco/rune and their upstream examples at tested revisions.
  In owned scratch create independent release probes named `gpui-probe` and `rune-probe` using GPUI with compatible Longbridge components and Anomaly Rune with Rune Kit. Verify upstream identities, licenses and supported toolchains, pin exact revisions. No production edits, no dual GUI abstraction. Same 100,000 rows, deterministic 10 Hz progress, Japanese/Chinese/Korean titles, sorting, filtering, keyboard selection, before/after preview, dark/light themes and file drop. Record clean build time, launch-to-ready, idle CPU, peak RSS, scroll frame intervals, accessibility names/focus, screenshots and visual defects per target.
  Acceptance and QA: for each probe in its own root `cargo build --release --locked` after initial lock generation; launch `target/release/gpui-probe --rows 100000 --hz 10` and `target/release/rune-probe --rows 100000 --hz 10` (native executable suffix). On each target OS automate native file-manager drop of 24 fixtures, assert 24 added exactly once, sort descending, filter one Unicode title, Tab to preview, switch themes, clear filter and scroll Home→End under progress. Inject invalid path via `cargo test --locked drop_invalid` and require visible rejection with unchanged count. Headless injection complements, never substitutes for OS drop. Evidence `task-12-ui/` includes raw results, pinned manifests, source snapshots and screenshots; clean scratch afterward.
  Require native launches, correct count/filter/order/preview, legible text, keyboard navigation, named controls, both themes, no hangs or file mutations and successful rejection on every OS. Missing runner means inconclusive, not framework failure. Among passing candidates minimize worst-platform p95 frame interval over three identical 30-second scroll runs, then peak RSS, then GPUI on exact tie. If both fail, apply identical gates to `egui-probe` using eframe/egui. If no pass, block task 8 with recorded failures. Keep only decision report in project.
  Commit: Y | docs(gui): record native desktop framework comparison

- [x] 13. Check native QA harness availability within authorized Linux scope
  Recommended task executor category: quick
  Closes: GAP-3 harness follow-up only, W2. References: task 12, owner Linux-only decision and task-12-verify.md. Do not rerun or requeue framework selection, acquire hosts or simulate other platforms.
  Acceptance and QA: `uname -sm` and retained native run inventories must identify Linux x86_64; reject Windows/macOS coverage without actual native evidence. Record unavailable platforms and reproduce the limitation in `.omo/evidence/task-13-harness.md`. No production edits.
  Commit: N | harness evidence only

- [x] 14. Reject nonregular SFV manifest inputs without hanging
  Also address F1: reject escaping link entries before publishing a manifest, reject terminal slash/dot records instead of silently changing the filename. Preserve lexical writing for absent normal paths. Regress with a symlink to an outside directory, no output or stage left behind.
  Recommended task executor category: deep
  Closes: GAP-1, F2 D2. References: src/sfv.rs read_sfv; tests/sfv.rs; F2-verify.md. In the final worktree after ongoing audits, guard the manifest itself before open, open nonblocking on Unix, check the actual handle is regular before reading. Preserve ordinary file behavior. Do not alter discovery or rename tasks.
  Acceptance and QA: `cargo test --locked --test sfv`, plus disposable external consumer under `timeout 2` reading a no-writer FIFO and a regular manifest; first must reject without timeout, second must return CBF43926. Check directories and device inputs. Record regression red/green, cleanup and independent reproduction in `.omo/evidence/task-14/`.
  Commit: Y | fix(sfv): reject nonregular manifests before reading

- [x] 15. Exclude the SFV output through directory aliases
  Recommended task executor category: deep
  Closes: GAP-1, F1. References: src/sfv.rs write_sfv, tests/sfv.rs, F1-linux-x86_64-verify.md. Exclude the resolved output parent plus basename, preserving distinct subdirectories, ordinary missing entries and containment checks.
  Acceptance and QA: `cargo test --locked --test sfv` and external consumer writing a.sfv with here pointing to dot. Both a.sfv and here/a.sfv must be omitted, other/a.sfv retained. Retest collisions and escaping links. Evidence `.omo/evidence/task-15/`.
  Commit: Y | fix(sfv): exclude output through directory aliases

- [x] 16. Make SFV jobs cancellable through publication and validate representability before preview
  HEAVY. Preserve public API and no-clobber. Honor cancellation during staging and immediately before publication, remove owned stage, no applied rows on abort. Retain completed writes. Check cancellation during discovery and manifest parsing; bound untrusted records. Reject leading whitespace on data records with a line diagnostic, preserve indented comments and embedded spaces. Test deterministic pre-link cancellation and real signal during staging, oversized input, ambiguous names, invalid preview and late destination.
- [x] 17. Reject manifest-only discovery flags in the CLI
  Reject --recursive/-r and --video-only with verify --sfv and no PATH, usage exit 2; retain path-based discovery and explicit bypass. Test all forms.
- [x] 18. Record the Linux Rune decision in docs/gui-decision.md
  Document the pin, measured comparison, delegated selection and non-Linux limitations without adding probe sources.
- [x] 19. Rebuild and recheck the corrected Linux package
  Depends on 16–18. Repeat task 11 checks on corrected archive, native parity, signal regression and F1–F4 audits. Preserve previous receipts.

- [x] 20. Publish only the SFV inode written by this job
  HEAVY. Linux: stage unnamed in the output filesystem; publish from that open file without replacement. Fail closed on unsupported filesystems, never remove a re-bound path. Test substitution, conflict, cancellation before link and cancellation after publication. Preserve existing public APIs. Document limits.
- [x] 21. Verify the ownership-safe Linux release and native replays
  Repeat the offline package, prior regressions and 24-file native checks. Observe open descriptors instead of relying on obsolete stage filenames. Re-audit F1–F4 against this package.

## Final verification wave
> Runs in parallel after ALL todos. ALL must APPROVE. Surface results and wait for the user's explicit okay before declaring complete.
- [x] F1. Plan compliance audit
  Compare each accepted rule and matrix edge against code and evidence; reject missing native platforms or skipped GPU prototype. Save `F1.md`.
- [x] F2. Code quality review
  `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --workspace --all-features --locked`, `cargo test --doc --locked`, equivalent checks in isolated experiment. Inspect OS boundaries and unsafe blocks. Save `F2.txt`.
- [x] F3. Real manual QA
  Agent drives packaged CLI, PTY and desktop on fresh copies of the 24-file conflict batch; attest 22 changes and both sentinels intact. Check cancellation and cleanup. Save `F3/`.
- [x] F4. Ideal-state fidelity
  Reconcile table below, recompute GPU verdict from raw trials and reject misleading success, missing native evidence or unresolved unsafe renames. Save `F4.md`.

## Commit strategy
One verified change with tests per task, only in new project. Check local history before each. Include small reproducible evidence summaries, not generated media, private paths or binaries. Final implementation commit footer `Plan: .omo/plans/anime-crc32.md`. No push, merge or publish.

## Success criteria
> One row per IS row. The plan is complete only when every IS row has a delivering todo and a proving QA scenario; F4 checks the delivered behavior against these rows 1:1, and a shortfall becomes new `- [ ] N.` rows, never a note.
| IS | Delivering todo(s) | Proving QA scenario | Evidence |
| --- | --- | --- | --- |
| IS-1 | 2–5, 11 | roundtrip, ambiguous, invalid, races, adverse, packaged conflict batch | task-2-tags.txt, task-3-sfv.txt, task-4-files.txt, task-5-jobs.txt, F3/ |
| IS-2 | 1, 5, 6 | stream_vectors, season, JSON CLI roundtrip and failures | task-1-stream.txt, task-5-jobs.txt, task-6-cli.txt |
| IS-3 | 5–8, 11, 12 | keyboard and desktop previews, cancellation, native parity, comparative drop | task-7-tui/, task-8-gui/, task-11-native/, task-12-ui/ |
| IS-4 | 1, 9, 10 | stream_fault, CPU sweep, real paired GPU gate | task-1-stream.txt, task-9-cpu/, task-10-gpu/ |
