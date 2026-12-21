# Desktop GUI decision: Linux x86-64

The owner delegated the framework choice. We selected **Rune + Rune Kit**
for the optional `gui` feature. GPUI was for comparison only.
[Cargo.toml](../Cargo.toml) pins both `rune` and `rune-kit` to Anomaly’s
`c84f3504d67464814d8f3692144e5a0752a3530b`, as resolved in [Cargo.lock](../Cargo.lock).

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
