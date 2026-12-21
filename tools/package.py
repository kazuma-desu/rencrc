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
    """Join actual Cargo artifacts to resolved licenses, including workspace inheritance."""
    metadata = json.loads(subprocess.check_output([
        "cargo", "metadata", *FEATURES, "--format-version", "1", "--filter-platform", host,
    ], timeout=120))
    crates = {p["id"]: p for p in metadata["packages"]}
    packages.remove(metadata["resolve"]["root"])
    lines = ["\n## Cargo build inventory\n"]
    texts: list[Path] = []
    for key in sorted(packages):
        crate = crates[key]
        name, license_id = crate["name"], crate["license"]
        if not license_id or name == "wgpu":
            sys.exit(f"Review dependency before packaging: {key}")
        lines.append(f"- `{name} {crate['version']}` — `{license_id}`")
        directory = Path(crate["manifest_path"]).parent
        if crate["source"].startswith("git+https://github.com/anomalyco/rune?"):
            if name == "rune":
                repo = directory.parents[1]
                lines.append(f"  (Rune workspace revision `{crate['source'].split('#')[-1]}`)")
                texts.extend([repo / "LICENSE", repo / "THIRD_PARTY_NOTICES.md"])
            if name == "rune-text-fonts":
                texts.extend(directory / "assets" / f"{font}-LICENSE.txt"
                             for font in ("Inter", "IBMPlexMono"))
        elif not any(directory.glob("LICENSE*")):
            sys.exit(f"Missing license text: {key}")
        texts.extend(sorted(f for f in directory.iterdir() if f.is_file() and
                            f.name.upper().startswith(("LICENSE", "COPYING", "UNLICENSE",
                                                       "NOTICE", "THIRD_PARTY_NOTICES"))))
    with (root / "THIRD_PARTY_NOTICES.md").open("a", encoding="utf-8") as index:
        index.write("\n".join(lines) + "\n")
    with (root / "LICENSES.txt").open("wb") as out:
        for path in texts:
            out.write(f"\n=== {path.parent.name}/{path.name} ===\n".encode())
            out.write(path.read_bytes() + b"\n")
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
