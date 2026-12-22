# Desktop GUI decision: Linux x86-64

## GPUI v1 candidate

On `gpui-v1`, the optional `gui` feature builds GPUI 0.3.0 and
gpui-component 1.0.0. The owner preferred a GPUI implementation after
reviewing the two previews. The accepted Rune build remains on
`anime-crc32-linux-verified` at `e88049f`. The two toolkits are not
compiled into the same executable.

The desktop uses the same serialized jobs and single-use previews as
the other interfaces. Input controls and the resizable divider use the
component toolkit. The file list draws only requested rows; the inspector
highlights changed filename spans and strikes out occupied destinations.
Filtering changes the visible row indices, not the authorized changes.
Use `cargo test --locked --all-features --test gui` to include GPUI's
interaction tests. The `gui-tests` feature isn't needed for packaging.

## Earlier comparison (not measurements of v1)

The initial Linux release used Rune + Rune Kit at Anomaly revision
`c84f3504d67464814d8f3692144e5a0752a3530b`.

We favored Rune’s smaller preview dependency inventory and its UI tests for
filtering, keyboard selection and theme changes. Both file previews handled
matches, mismatches, occupied destinations and missing files. The final review
reran the corrected GPUI build and reused the unchanged Rune captures.
GPUI made collisions clearer by striking out the proposed name; Rune showed
a warning below it.

| Framework | Scroll probe: p95 update gaps per run (ms) | File preview: lockfile package entries |
| --- | --- | ---: |
| GPUI | 17.760 / 17.817 / 18.234 | 756 |
| Rune | 24.151 / 23.812 / 24.315 | 101 |

The separate matched Linux probes started with 100,000 rows at 10 Hz.
Dropping the same 24 files twice left both at 100,024 rows. GPUI had shorter
gaps in every run, but these measure Mutter window damage notifications,
not presentation. Window sizes and host load differed.

This Linux-first decision supersedes the original all-platform ranking rule.
Native Windows and macOS checks are deferred. The results do not establish
that either framework is generally faster or better.
