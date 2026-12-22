# Third-party notices for rencrc

The unsigned local archive includes the following alongside this file:

- A generated inventory below of crates reported by the locked native Cargo
  release build, including build tools and procedural macros. License
  expressions are the crates' declarations, not a claim that every compiled
  component is linked into each executable.
- `LICENSES.txt` contains crate license and notice files. GPUI and GPUI
  Component declare Apache-2.0. GPUI Kit Assets declares Apache-2.0 for its
  code; `LICENSE-LUCIDE` covers Lucide icons (ISC) and Feather-derived icons
  (MIT). Where present, `wgpu` renders the GUI. CRC32 runs on the CPU;
  the separate `rencrc-gpu` hashing experiment is not packaged.
- `COPYRIGHT-library.html` contains the pinned Rust standard library notices.

## Shared license texts

For reviewed crate archives that omit their license text, the inventory
identifies the shared terms used. The full Apache-2.0 text and the MIT grant
and disclaimer come from `crc32fast` 1.5.6 (`LICENSE-APACHE` and `LICENSE-MIT`).
Its copyright notice applies to that crate, not to the other projects.

MIT attributions in `LICENSES.txt` use the following sources when applicable:

- Matching workspace releases: `rust-i18n` 4.2.4, `zed-xim` 0.3.0 and
  `ratatui` 0.30.2 (`LICENSE`).
- `harfbuzz/harfrust` at `efdae3142ab7` and `DioxusLabs/taffy` at
  `d0ab9cf7344d` (`LICENSE`); `wez/wezterm` at `edeae72b5fc5` and
  `d5ca5509b95e` (`LICENSE.md`).
- `madsmtm/objc2` original `LICENSE.txt` (blob `e9ab3babc0d8`); later
  `LICENSE.md` (blob `540ae4c81adb`) describes per-crate terms and flags
  Apple SDK licensing for review.
- `seahash` 4.1.0 declares MIT but ships no license file. Its manifest
  authors are listed for attribution, not as a copyright claim.

These notices do not grant a license to rencrc. Project licensing, name
clearance and redistribution review remain with the owner before release.
