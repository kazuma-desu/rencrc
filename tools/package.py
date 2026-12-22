#!/usr/bin/env python3
# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
# ─── How to run ───
# With locked Cargo sources cached: python3 tools/package.py --local
"""Build an unsigned native test package in a fresh directory under Cargo's target."""

from __future__ import annotations

import hashlib
import json
import os
import platform
import plistlib
import shutil
import signal
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Final

ROOT: Final = Path(__file__).resolve().parents[1]
FEATURES: Final = ["--locked", "--offline", "--features", "cli,tui,gui"]
BINS: Final = {"rencrc", "rencrc-tui", "rencrc-gui"}
DOCS: Final = (
    "README.md", "rust-toolchain.toml", "src/jobs.rs", "THIRD_PARTY_NOTICES.md",
    "docs/result-v1.schema.json", "docs/benchmarks.md", "docs/gpu.md",
)

# Reviewed crates.io archives missing the crate's license text. Match both the
# locked release and its declaration; never infer terms from a name or author.
APACHE: Final = {
    "Apache-2.0": {"spirv@0.4.0+sdk-1.4.341.0", "gpui-kit-assets@1.0.0"},
    "MIT/Apache-2.0": {"mac@0.1.1", "pathfinder_geometry@0.5.1", "svg_fmt@0.4.5"},
    "MIT OR Apache-2.0": {
        "accesskit@0.24.1", "accesskit_atspi_common@0.19.1", "accesskit_consumer@0.38.0",
        "accesskit_unix@0.22.1", "accesskit_macos@0.26.3", "accesskit_windows@0.34.0",
        "lyon_geom@1.0.20", "lyon_path@1.0.19", "pathfinder_simd@0.5.7",
        "profiling@1.0.18", "profiling-procmacros@1.0.18",
    },
    "Zlib OR Apache-2.0 OR MIT": {
        "dispatch2@0.3.1", "objc2-app-kit@0.3.2", "objc2-cloud-kit@0.3.2",
        "objc2-core-data@0.3.2", "objc2-core-foundation@0.3.2", "objc2-core-graphics@0.3.2",
        "objc2-core-image@0.3.2", "objc2-core-services@0.3.2", "objc2-core-text@0.3.2",
        "objc2-core-video@0.3.2", "objc2-io-surface@0.3.2", "objc2-metal@0.3.2",
        "objc2-quartz-core@0.3.2", "objc2-security@0.3.2",
        "objc2-uniform-type-identifiers@0.3.2", "objc2-user-notifications@0.3.2",
    },
}
MIT_NOTICES: Final = {
    "harfrust@0.5.2": "Copyright (c) HarfBuzz developers\nCopyright (c) 2020 Yevhenii Reizner",
    "taffy@0.16.1": "Copyright (c) 2018 Visly Inc.\nCopyright (c) 2026 Taffy Authors",
    "seahash@4.1.0": "Cargo.toml authors: ticki, Tom Almeida",
    "ratatui-termina@0.1.0": (
        "Copyright (c) 2016-2022 Florian Dehau\nCopyright (c) 2023-2025 The Ratatui Developers"
    ),
    **dict.fromkeys(("rust-i18n-macro@4.2.4", "rust-i18n-support@4.2.4"),
                    "Copyright (c) 2021 Longbridge"),
    **dict.fromkeys(("zed-xim-ctext@0.3.0", "zed-xim-parser@0.3.0"), "Copyright (c) 2020 Riey"),
    **dict.fromkeys(("vtparse@0.6.2", "wezterm-input-types@0.1.0"),
                    "Copyright (c) 2018-Present Wez Furlong"),
    **dict.fromkeys((
        "block2@0.5.1", "block2@0.6.2", "objc-sys@0.3.5", "objc2@0.5.3", "objc2@0.6.5",
        "objc2-encode@4.1.0", "objc2-app-kit@0.2.2", "objc2-core-data@0.2.2",
        "objc2-core-image@0.2.2", "objc2-foundation@0.2.2", "objc2-foundation@0.3.2",
        "objc2-metal@0.2.2", "objc2-quartz-core@0.2.2",
    ), "Original objc2 workspace notice: Copyright (c) Steven Sheldon"),
}


def native_target() -> str:
    host = subprocess.check_output(["rustc", "--print", "host-tuple"], text=True).strip()
    expected = {
        ("Linux", "x86_64"): "x86_64-unknown-linux-gnu",
        ("Windows", "amd64"): "x86_64-pc-windows-msvc",
        ("Darwin", "arm64"): "aarch64-apple-darwin",
    }
    if expected.get((platform.system(), platform.machine().lower())) != host:
        sys.exit(f"Unsupported native host: {platform.platform()} / {host}")
    return host


def build(work: Path, host: str, binaries: Path) -> set[str]:
    """Use only executables and dependency IDs reported by this release build."""
    command = [
        "cargo", "build", *FEATURES, "--release", "--bins", "--target", host,
        "--target-dir", str(work / "build"), "--message-format=json-render-diagnostics",
    ]
    output = subprocess.check_output(command, timeout=1800)
    packages: set[str] = set()
    found: set[str] = set()
    for line in output.splitlines():
        event = json.loads(line)
        if event["reason"] != "compiler-artifact":
            continue
        packages.add(event["package_id"])
        if event["executable"]:
            src = Path(event["executable"])
            if src.stem not in BINS or src.is_symlink() or not src.is_file():
                sys.exit(f"Unexpected executable: {src}")
            shutil.copy2(src, binaries / src.name)
            found.add(src.stem)
    if found != BINS:
        sys.exit(f"Missing release binaries: {BINS - found}")
    return packages


def notices(root: Path, host: str, packages: set[str]) -> None:
    """Join actual Cargo artifacts to resolved licenses, including shared texts."""
    metadata = json.loads(subprocess.check_output([
        "cargo", "metadata", *FEATURES, "--format-version", "1", "--filter-platform", host,
    ], timeout=120))
    crates = {p["id"]: p for p in metadata["packages"]}
    packages = packages.copy()
    project = metadata["resolve"]["root"]
    packages.remove(project)
    names = {crates[key]["name"] for key in packages}
    direct = {dep["name"] for dep in crates[project]["dependencies"]}
    if "rencrc-gpu" in names or ("wgpu" in names and
                                 ("wgpu" in direct or "gpui_renderer_wgpu" not in names)):
        sys.exit("Unexpected GPU dependency outside GPUI rendering")
    registry = "registry+https://github.com/rust-lang/crates.io-index"
    standard = "crc32fast@1.5.6"
    if f"{registry}#{standard}" not in packages:
        sys.exit(f"Review standard license source: {standard}")
    source = Path(crates[f"{registry}#{standard}"]["manifest_path"]).parent
    apache = (source / "LICENSE-APACHE").read_bytes()
    mit = (source / "LICENSE-MIT").read_bytes()
    if (hashlib.sha256(apache).hexdigest(), hashlib.sha256(mit).hexdigest()) != (
        "c6596eb7be8581c18be736c846fb9173b69eccf6ef94c5135893ec56bd92ba08",
        "61d383b05b87d78f94d2937e2580cce47226d17823c0430fbcad09596537efcf",
    ):
        sys.exit(f"Changed standard license texts: {standard}")
    mit_terms = mit[mit.index(b"Permission is hereby granted"):]
    lines = ["\n## Cargo build inventory\n"]
    texts: list[Path] = []
    shared: list[str] = []
    for key in sorted(packages):
        crate = crates[key]
        name, license_id = crate["name"], crate["license"]
        if not license_id or crate["source"] != registry:
            sys.exit(f"Review dependency before packaging: {key}")
        lines.append(f"- `{name} {crate['version']}` — `{license_id}`")
        directory = Path(crate["manifest_path"]).parent
        release = f"{name}@{crate['version']}"
        files = sorted(f for f in directory.iterdir() if f.is_file() and
                       f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "UNLICENSE",
                                                  "NOTICE", "THIRD_PARTY_NOTICES")))
        if name == "gpui-kit-assets" and directory / "LICENSE-LUCIDE" not in files:
            sys.exit(f"Missing icon notices: {key}")
        if release in APACHE.get(license_id, set()):
            lines.append("  (Apache-2.0 text: `crc32fast-1.5.6/LICENSE-APACHE`)")
        elif license_id == "MIT" and release in MIT_NOTICES:
            lines.append("  (shared MIT terms and attribution in `LICENSES.txt`)")
            shared.append(f"{release}\n{MIT_NOTICES[release]}")
        elif not any(f.name.upper().startswith(("LICENSE", "LICENCE"))
                     and f.name.upper() != "LICENSE-LUCIDE" for f in files):
            sys.exit(f"Missing license text: {key}")
        texts.extend(files)
    with (root / "THIRD_PARTY_NOTICES.md").open("a", encoding="utf-8") as index:
        index.write("\n".join(lines) + "\n")
    with (root / "LICENSES.txt").open("wb") as out:
        for path in texts:
            text = path.read_bytes()
            if path.is_symlink() or not text.strip():
                sys.exit(f"Invalid license or notice: {path}")
            out.write(f"\n=== {path.parent.name}/{path.name} ===\n".encode())
            out.write(text + b"\n")
        if shared:
            out.write(b"\n=== Shared MIT terms (crc32fast-1.5.6/LICENSE-MIT, terms only) ===\n")
            out.write("\n\n".join(shared).encode() + b"\n\n" + mit_terms)
    sysroot = subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip()
    shutil.copyfile(Path(sysroot) / "share/doc/rust/COPYRIGHT-library.html",
                    root / "COPYRIGHT-library.html")


def stage(work: Path, host: str, root: Path) -> None:
    commands = Path("rencrc.app/Contents/MacOS") if sys.platform == "darwin" else Path(".")
    binaries = root / commands
    binaries.mkdir(parents=True)
    for name in DOCS:
        source = ROOT / name
        if not source.is_file() or source.is_symlink() or not source.stat().st_size:
            sys.exit(f"Missing or invalid document: {name}")
        (root / name).parent.mkdir(exist_ok=True)
        shutil.copyfile(source, root / name)
    json.loads((root / "docs/result-v1.schema.json").read_bytes())
    if sys.platform == "darwin":
        info = {
            "CFBundleName": "rencrc", "CFBundleExecutable": "rencrc-gui",
            "CFBundleIdentifier": "local.rencrc.gui", "CFBundlePackageType": "APPL",
            "CFBundleVersion": "1", "NSHighResolutionCapable": True,
        }
        (binaries.parent / "Info.plist").write_bytes(plistlib.dumps(info))
    cli = r".\rencrc.exe" if os.name == "nt" else f"./{commands / 'rencrc'}"
    (root / "START-HERE.txt").write_text(
        "Unsigned local test build. Extract the whole archive and keep the binaries together.\n"
        "From this directory, run:\n"
        f"  {cli} --help\n  {cli} tui\n  {cli} gui\n"
        "README.md is the source guide. Skip Cargo setup and building the apps;\n"
        "use the absolute path to this CLI in place of rencrc in its examples.\n"
        "Rust imports and benchmark reproduction require the full checkout.\n",
        encoding="utf-8",
    )
    packages = build(work, host, binaries)
    notices(root, host, packages)


def main() -> None:
    if sys.argv[1:] != ["--local"]:
        sys.exit("Usage: python3 tools/package.py --local")
    os.chdir(ROOT)
    host = native_target()
    target = Path(os.environ.get("CARGO_TARGET_DIR", "target")).absolute()
    target.mkdir(parents=True, exist_ok=True)
    name = f"rencrc-{host}-local-unsigned"
    fmt = "gztar" if sys.platform == "linux" else "zip"
    with tempfile.TemporaryDirectory(dir=target, prefix=".stage-") as scratch:
        work = Path(scratch)
        stage(work, host, work / name)
        ready = work / "ready"
        ready.mkdir()
        archive = Path(shutil.make_archive(str(ready / name), fmt, work, name))
        with archive.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        (ready / (archive.name + ".sha256")).write_text(
            f"{digest}  {archive.name}\n", encoding="ascii", newline="\n",
        )
        # Move the complete pair together, never into an existing release directory.
        dest = Path(tempfile.mkdtemp(dir=target, prefix="package-")) / "unsigned"
        ready.rename(dest)
    print(dest / archive.name)
    print(dest / (archive.name + ".sha256"))


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    main()
