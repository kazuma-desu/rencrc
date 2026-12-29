# rencrc

Check files against CRC32 tags, supplied values or SFV manifests, then preview
filename changes. The Rust library, CLI, terminal and desktop apps work locally.
They use IEEE CRC32, not CRC32C. A mismatch means the bytes and reference
disagree; it doesn't say which changed. **CRC32 cannot prove authenticity,
and replacing a tag never repairs media.**

## Try it offline

From the checkout root, with the [pinned toolchain](rust-toolchain.toml) and
locked dependencies already cached locally (including Git sources as needed):
`mise install` sets up that toolchain and the CI tools in [mise.toml](mise.toml).

```sh
cargo run --locked --offline --features cli --bin rencrc -- --help
export PATH="${CARGO_TARGET_DIR:-$PWD/target}/debug:$PATH"
```

Use an absolute target directory if overriding the default. No install, Python,
server or network connection is needed to run the binaries. In a **fresh empty
directory**, try this nine-byte sample:

```sh
printf 123456789 > Show--01.mkv
rencrc calculate --json -- 'Show--01.mkv'
rencrc verify --expected CBF43926 Show--01.mkv
rencrc append --json Show--01.mkv
```

The last command reports `planned`, not `applied`. Check the destination.
Only if you want to rename the sample and create a manifest, continue:

```sh
rencrc append --apply Show--01.mkv
rencrc sfv create season.sfv --video-only .
rencrc sfv create season.sfv --video-only . --apply
rencrc sfv verify season.sfv
rencrc verify --filename --sfv season.sfv --json 'Show--01 [CBF43926].mkv'
rencrc reformat --format parentheses --lowercase 'Show--01 [CBF43926].mkv'
```

Both references match. The final preview proposes `Show--01 (cbf43926).mkv`.
Renaming later won't update the manifest.

## Commands

Use `rencrc COMMAND --help` (`-h`) for that command's options. Supply one or
more literal paths unless checking a manifest alone. Quote shell metacharacters
and put `--` before filenames that could be flags: `rencrc append --json -- '--apply * [x].mkv'`.

| Command | What it does |
| --- | --- |
| `calculate PATH...` | Stream each file and report its checksum. |
| `extract PATH...` | List all tag candidates in name order without reading file contents. |
| `verify PATH...` | Compare the calculated value with the filename by default. |
| `append PATH...` | Insert ` [XXXXXXXX]` before the last extension or at the end. Skip recognized tags without hashing. |
| `remove PATH...` | Remove the tag and at most one preceding ASCII space. |
| `replace PATH...` | Recalculate and change only the selected eight digits to uppercase hex. Missing tags fail. |
| `reformat PATH...` | Preserve the value; choose `--format brackets` (default), `parentheses` or `braces`, optionally `--lowercase`. |
| `sfv create OUTPUT PATH...` | Calculate and propose a new sorted manifest. |
| `sfv verify MANIFEST` | Check all entries; accepts only job count and JSON options besides help. |

**Discovery.** Directory inputs include immediate regular files, even hidden
ones. `-r` / `--recursive` descends; `--video-only` limits discovery to
`mkv mp4 avi webm mov m4v ts m2ts mpg mpeg wmv ogv` (case insensitive).
Explicit files bypass that filter. Discovery skips symlinks and special files,
deduplicates paths, and keeps distinct hardlink names. Links are never
followed: an input reached through a linked folder fails with `io_error`
instead. On macOS that includes `/tmp` and `/var`; pass `/private/tmp/...`. Matching subtitle
companions (`ass ssa srt vtt sub idx`, optionally language-suffixed) produce
warnings, not linked edits. Selected subtitles use their own bytes.
All nine jobs accept `--jobs N` (1–16, default 1) and `--json`.
For example, `rencrc calculate --jobs 2 -r --video-only .` scans a tree.

**Recognition.** Extract, filename verification and the four rename commands
look for exactly eight ASCII hex digits in `[]`, `()` or `{}` in the stem.
The last extension is excluded; a lone dotfile like `.hidden` has none.
`--extended` also accepts bare tokens bounded by stem edges, dots, dashes,
underscores, tildes or spaces. Alternatively, `--pattern REGEX` replaces
both rules with a Rust regex (1 KiB text, 1 MiB compiled limit). Use one
capture containing exactly eight hex digits. The entire match is the tag for
removal/reformatting. Avoid separators, empty matches and overlaps.

```sh
rencrc extract --pattern='-([[:xdigit:]]{8})' Show-CBF43926.mkv
rencrc extract '[DEADBEEF] Show [CBF43926].mkv'
rencrc verify --select 2 '[DEADBEEF] Show [CBF43926].mkv'
```

`--select N` is one-based and requires one file. It validates the index on
extract, and resolves ambiguity for filename verification, remove, replace
and reformat. Choose explicitly for multiple candidates or a leading tag
followed by more stem text, even if one value matches. Append never selects.
Remove and reformat skip absent tags; unchanged edits are skipped. Tag work
rejects non-UTF-8 names, invalid components (including backslashes or over
255 bytes on Linux) and edits that empty the stem. Other punctuation stays put.

**Verification.** `--expected HEX` takes exactly eight hex digits for one file.
`--sfv PATH` checks selected files or, without paths, all entries. Either
replaces the implicit filename check. Add `--filename` to compare it too,
or `--require-tag` to also fail on absence. Use recognition options only
when checking filenames. An optional missing tag alone skips; other requested
checks still count. Missing manifest references fail. Different expected
values fail even if one matches. A file is hashed at most once per check.
With `verify --sfv`, `--recursive` (`-r`) and `--video-only` require at least
one input path in addition to the manifest.

**SFV.** Use a regular UTF-8 manifest with an optional BOM and LF or CRLF.
Each physical line is limited to 65,536 bytes, including the BOM and line
terminator if present. Indented `;` comments and blank lines are allowed,
but leading whitespace on data lines is an error.
The last whitespace-separated field is the checksum;
embedded spaces are fine. Paths resolve under the manifest directory, not
the working directory. Input accepts slash or backslash. Avoid absolute or
drive paths, `..`, escaping links, duplicates and missing files: the entire
manifest is validated even for a subset. Create the output above or beside
its inputs. Output uses relative slash paths and uppercase hex and excludes
itself. SFV creation fails at preview if any name cannot round-trip (for
example, newlines, literal backslashes, outer whitespace or a leading `;`).
Linux writes an unnamed file in the destination directory and links that
open file into place only after syncing it. The filesystem must support
`O_TMPFILE` and hard links, and `/proc/self/fd` must be available. Otherwise
creation can fail after preview; there is no named-file fallback on Linux.
Existing outputs are never replaced. Other platforms still use a named
temporary file and are not qualified for concurrent directory changes.

## Review before writing

The four rename commands and SFV creation preview by default. The CLI never
prompts: **`--apply` makes a fresh plan and acts immediately**, not from a
saved preview. Keep the directory quiet. Each rename stays in its directory
and requires native no-replace support; unsupported shares can fail. Occupied
names (even dangling links), competing destinations and rename chains are
not overwritten. Identity, size and timestamps are rechecked, but a writer
can still change the source or an ancestor after the final check.

Batches aren't atomic. Valid rows can apply despite failures elsewhere.
Ctrl+C requests CLI cancellation between chunks/files and before edits, not
instant interruption of blocked I/O. SFV creation checks for cancellation
during staging and immediately before publication. If detected then, no
manifest is published. Cancellation never rolls back a published manifest
or completed renames. Keep the old and new paths from the results; there's
no undo log.

### Interactive review

The `gpui-v1` desktop uses GPUI. For a first build, run the following from
the checkout root with Cargo's registry available (or append `--offline`
if the dependencies are cached):

```sh
cargo run --locked --features gui --bin rencrc-gui -- ./media
```

Omit `-- ./media` to open an empty workspace. On Linux the desktop needs
a working graphics driver and a Wayland or X11 session. Rendering uses
the GPU; checksum computation does not.

Build the optional `rencrc-tui` (`tui`) and `rencrc-gui` (`gui`) targets
alongside `rencrc` (`cli`) using their respective features. `rencrc tui [PATH...]`
and `rencrc gui [PATH...]` launch only siblings of the CLI, not programs
from `PATH`. A missing sibling exits 2. Direct binaries take optional paths.

Both offer the nine operations, Recursive, Video only, Workers, recognition
and candidate number, verification sources, SFV input/output and reformat
style/case as applicable. Leave inputs empty for a whole-manifest check.
Changing job options discards the preview. **Filtering results does not
restrict Apply.** Review all planned rows, including hidden ones.

- **Terminal** (at least 48×14): `n` adds a path; Delete on Paths removes
  it from the list. Tab/Shift+Tab moves between fields, Results, Detail,
  Summary and Queue. Arrows or Space change values, open text fields or
  navigate. Enter accepts input or runs/previews. `/` filters. From review,
  `a` opens confirmation (default No); choose Yes after checking the count.
  Esc backs out. `+` copies a draft, `c` cancels the current job, `?` shows
  help and `q` quits.
- **Desktop** (800×600 minimum): drop paths or use Add files (Ctrl+O) or
  Add folders (Ctrl+Shift+O). Folders are listed at once, without reading
  contents, and open one level; Left/Right closes and opens them. Subfolders
  are included unless you turn Recursive off. Anything left out stays visible
  with the reason. Delete removes an added item and Clear removes them all.
  Choose a workflow and open Options to configure it. Run or Preview (Ctrl+R)
  lists again first, then shows progress per file and folder. Filter (Ctrl+F),
  then use arrows and File details to inspect comparisons and warnings.
  Click an outcome count to filter by that exact outcome; click it again
  to reset. Drag the divider to resize the inspector or toggle it with Ctrl+I.
  Ambiguity blocks Apply for the whole job. Choose **Use #…** for one file
  or set Tag # for one file and preview again. **Apply N of M** submits
  directly. Cancel/Esc stops work or discards a preview. New job (Ctrl+N),
  Previous and Next manage queued work; Ctrl+T switches theme, Ctrl+Q quits.

## Automation and migration

For XenCRC or python-zencrc workflows, migrate by operation, not by copying
flags. Start with `extract` to check recognition, then `verify` against
independent references. Use `append` for missing tags, `reformat` for style
and `replace` only after investigating mismatches. Preview on copies before
adding `--apply`. There are no Python bindings; call the CLI or import Rust.

`--json` writes one [version 1 object](docs/result-v1.schema.json) to stdout.
Capture stderr separately for progress and diagnostics. Syntax errors can
leave stdout empty. Check `version`, `operation` (including `sfv_create` and
`sfv_verify`), `mode` (`read`, `preview`, `apply`), `results`, `summary` and
`exit_code`. For example, the sample calculation has `"calculated":"CBF43926"`
and `"summary":{"calculated":1}`. Absent status counts mean zero.

Rows include path, status, candidates (half-open basename byte ranges for
tag and digits), calculated CRC, comparisons (source, candidate, expected,
`match`/`mismatch`/`missing`), destination, companion warnings and error code.
Unused fields are null or empty arrays. Prefer non-null `path_native` or
`destination_native` units (`unix_bytes` or `windows_utf16`) over lossy text.

| Exit, highest priority first | Meaning |
| --- | --- |
| 130 | Cancelled |
| 2 | Invalid request or data, or I/O failure |
| 1 | Mismatch, ambiguity, required tag or reference missing, conflict, stale input, empty selection or verification without a match |
| 0 | Success, possibly including skips. Check `applied` for writes and `matched` for coverage. |

### Rust

In the consuming project's `[dependencies]`, set `rencrc` as a local path
dependency pointing to this checkout's directory. No features are needed.
`calculate` reads from the current position to EOF and returns a `u32` or
an I/O error, never a partial checksum.

```rust
use rencrc::calculate;

fn main() -> std::io::Result<()> {
    let crc = calculate(&b"123456789"[..])?;
    assert_eq!(crc, 0xCBF4_3926);
    println!("{crc:08X}");
    Ok(())
}
```

For batches, [jobs](src/jobs.rs) exposes `Job::new`, `run(job, cancel, emit)`
and `apply(preview, cancel, emit)`. Inspect the report before consuming its
single-use preview. Pass a shared `&AtomicBool` for cancellation. Calls are
blocking and serialized; don't re-enter them from progress callbacks.

## Performance and release status

Production hashing is CPU-only: **one reader by default, 1 MiB per reader**.
File contents stream; inventories and results still grow with the file count.
The [CPU sweep](docs/benchmarks.md) selected **eight workers with 64 KiB each**
for the season comparison, not as new defaults. `--jobs 8` alone does not
reproduce that buffer setting.

On Linux x86-64, five alternating storage-backed pairs over 12 × 1 GiB gave
median launch-to-exit times of **1,818.580 ms** on the tuned Ryzen AI MAX+ 388
and **1,848.313 ms** on the Radeon 8060S Vulkan prototype. All checksums
agreed, but the GPU missed the 80%-of-CPU cutoff (1,454.864 ms), including
startup, transfers and reporting. No fully resident warm pairs qualified for
timing. These are host and workload observations, not physical drive traces,
network-share predictions or a general GPU ranking.

A December 29 follow-up verified both disk-backed and fully cached inputs.
The prototype was slower in all four cases, including 131 ms versus 28 ms
for a cached eight-file batch. The isolated hashing experiment and its CI
and dependency-update hooks were retired; the [measurements and recovery
revision](docs/gpu.md) remain. This retires one implementation, not GPU
acceleration generally. GPU rendering in the desktop app is unchanged.

Only Linux x86-64 has native verification. Windows x86-64 and macOS arm64
checks are deferred. This is local, unpublished work. Project licensing and
name clearance remain with the owner before release; review dependency
licenses and notices separately.
