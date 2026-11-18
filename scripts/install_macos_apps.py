#!/usr/bin/env python3
"""Build and install matched, ad-hoc signed macOS GUI and WebUI bundles."""

import argparse
import os
import platform
import plistlib
import shutil
import subprocess
import sys
import tempfile
import tomllib
from pathlib import Path
from uuid import uuid4

ROOT = Path(__file__).resolve().parents[1]
MACOS = ROOT / "packaging" / "macos"
APPS = (
    ("VibeMux", "local.vibemux.desktop", "vibemux_frontend", "VibeMux"),
    ("VibeMux WebUI", "local.vibemux.webui", "VibeMuxWebUI", "VibeMuxWebUI"),
)
BINARIES = {
    "vibemux_frontend": ("vibemux_frontend",),
    "vibemux_web": ("vibemux_web",),
    "vibemux_cli": ("vibemuxctl",),
    "vibemuxd": ("vibemuxd", "vibemux_launch_trampoline", "vibemux_supervisor"),
    "vibemux_probe": ("vibemux_probe",),
    "vibemux_mcp": ("vibemux_mcp",),
    "vibemux_decision_peer": ("vibemux_decision_peer",),
    "vibemux_model_peer": ("vibemux_model_peer",),
    "vibemux_terminal_observer": ("vibemux_terminal_observer",),
}
COMPANIONS = tuple(
    name
    for package, names in BINARIES.items()
    if package not in {"vibemux_frontend", "vibemux_web"}
    for name in names
)
LSREGISTER = Path(
    "/System/Library/Frameworks/CoreServices.framework/Frameworks/"
    "LaunchServices.framework/Support/lsregister"
)


def run(*args: str | Path, cwd: Path = ROOT) -> None:
    subprocess.run(args, cwd=cwd, check=True)


def build(target: Path) -> None:
    web = ROOT / "crates/vibemux_web/web"
    run("npm", "ci", "--no-audit", "--no-fund", cwd=web)
    run("npm", "run", "build", cwd=web)
    args = ["cargo", "build", "--release", "--locked", "--target-dir", str(target)]
    frontend = tomllib.loads((ROOT / "crates/vibemux_frontend/Cargo.toml").read_text())
    if "gui" in frontend["features"]:
        args.extend(["--features", "vibemux_frontend/gui"])
    for package, binaries in BINARIES.items():
        args.extend(["-p", package])
        for binary in binaries:
            args.extend(["--bin", binary])
    run(*args)


def check_existing(bundle: Path, identifier: str, executable: str) -> None:
    if bundle.is_symlink():
        raise ValueError(f"Refusing to replace a symlink: {bundle}")
    if bundle.exists():
        with (bundle / "Contents/Info.plist").open("rb") as stream:
            info = plistlib.load(stream)
        if (info.get("CFBundleIdentifier"), info.get("CFBundleExecutable")) != (
            identifier,
            executable,
        ):
            raise ValueError(f"Application identity differs: {bundle}")


def assemble(staging: Path, release: Path, version: str) -> None:
    for name, identifier, executable, icon in APPS:
        bundle = staging / f"{name}.app"
        contents = bundle / "Contents"
        programs = contents / "MacOS"
        resources = contents / "Resources"
        programs.mkdir(parents=True)
        resources.mkdir()
        shutil.copyfile(MACOS / f"{icon}.icns", resources / f"{icon}.icns")
        with (contents / "Info.plist").open("wb") as stream:
            plistlib.dump(
                {
                    "CFBundleDisplayName": name,
                    "CFBundleExecutable": executable,
                    "CFBundleIconFile": icon,
                    "CFBundleIdentifier": identifier,
                    "CFBundleName": name,
                    "CFBundlePackageType": "APPL",
                    "CFBundleShortVersionString": version.split("-")[0],
                    "CFBundleVersion": version.split("-")[0],
                    "LSMinimumSystemVersion": "12.0",
                    "NSHighResolutionCapable": True,
                },
                stream,
            )
        binaries = (*COMPANIONS, "vibemux_web" if executable == "VibeMuxWebUI" else executable)
        for binary in binaries:
            shutil.copy2(release / binary, programs / binary)
        if executable == "VibeMuxWebUI":
            run(
                "xcrun",
                "swiftc",
                "-O",
                "-target",
                f"{platform.machine()}-apple-macosx12.0",
                "-module-cache-path",
                release.parent / "swift-module-cache",
                MACOS / "web_launcher.swift",
                "-o",
                programs / executable,
            )
        for program in programs.iterdir():
            if program.name != executable:
                run("codesign", "--force", "--sign", "-", program)
        run("codesign", "--force", "--sign", "-", "--identifier", identifier, bundle)
        run("codesign", "--verify", "--deep", "--strict", bundle)
        run(programs / "vibemuxctl", "--version")


def activate(staging: Path, destination: Path, backup: Path) -> None:
    """Move on one filesystem. Restore both old names if either replacement fails."""
    old, new = [], []
    try:
        for name, identifier, executable, _ in APPS:
            bundle = destination / f"{name}.app"
            check_existing(bundle, identifier, executable)
            if bundle.exists():
                backup.mkdir(exist_ok=True, mode=0o700)
                bundle.rename(backup / bundle.name)
                old.append(bundle)
            (staging / bundle.name).rename(bundle)
            new.append(bundle)
    except BaseException:
        for bundle in reversed(new):
            bundle.rename(staging / bundle.name)
        for bundle in reversed(old):
            (backup / bundle.name).rename(bundle)
        raise


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--applications-dir", type=Path, default=Path.home() / "Applications")
    parser.add_argument(
        "--target-dir", type=Path, default=os.getenv("CARGO_TARGET_DIR", ROOT / "target")
    )
    args = parser.parse_args()
    if platform.system() != "Darwin":
        parser.error("macOS and Xcode Command Line Tools are required")
    import fcntl

    destination = args.applications_dir.expanduser().resolve()
    destination.mkdir(parents=True, exist_ok=True)
    target = Path(args.target_dir).expanduser().resolve()
    version = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"]
    lock_flags = os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW
    with os.fdopen(os.open(destination / ".vibemux-install.lock", lock_flags, 0o600), "r+") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        for name, identifier, executable, _ in APPS:
            check_existing(destination / f"{name}.app", identifier, executable)
        build(target)
        with tempfile.TemporaryDirectory(prefix=".vibemux-install-", dir=destination) as scratch:
            staging = Path(scratch)
            assemble(staging, target / "release", version)
            backup = destination / f".vibemux-backup-{uuid4().hex}"
            activate(staging, destination, backup)
        print(f"Installed both apps in {destination}")
        if backup.exists():
            print(f"Previous bundles: {backup}")
        if destination in {(Path.home() / "Applications").resolve(), Path("/Applications")}:
            for name, *_ in APPS:
                run(LSREGISTER, "-f", destination / f"{name}.app")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
