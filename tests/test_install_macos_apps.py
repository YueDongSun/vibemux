"""Exercise replacement and recovery with real directory moves."""

import plistlib
from pathlib import Path

import pytest

from scripts import install_macos_apps as installer


def bundles(root: Path, revision: str) -> None:
    for name, identifier, executable, _ in installer.APPS:
        contents = root / f"{name}.app" / "Contents"
        contents.mkdir(parents=True)
        (contents / "Info.plist").write_bytes(
            plistlib.dumps(
                {
                    "CFBundleIdentifier": identifier,
                    "CFBundleExecutable": executable,
                    "CFBundleVersion": revision,
                }
            )
        )


def revision(root: Path, name: str) -> str:
    return str(
        plistlib.loads((root / f"{name}.app/Contents/Info.plist").read_bytes())["CFBundleVersion"]
    )


def test_reinstall_retains_both_previous_bundles(tmp_path: Path) -> None:
    installed, staged, backup = (tmp_path / path for path in ("installed", "stage", "backup"))
    bundles(installed, "1")
    bundles(staged, "2")
    installer.activate(staged, installed, backup)
    for name, *_ in installer.APPS:
        assert revision(installed, name) == "2"
        assert revision(backup, name) == "1"


def test_second_install_failure_restores_first_and_second_bundle(tmp_path: Path) -> None:
    installed, staged, backup = (tmp_path / path for path in ("installed", "stage", "backup"))
    bundles(installed, "1")
    bundles(staged, "2")
    (staged / "VibeMux WebUI.app").rename(staged / "missing")
    with pytest.raises(FileNotFoundError):
        installer.activate(staged, installed, backup)
    for name, *_ in installer.APPS:
        assert revision(installed, name) == "1"
    assert revision(staged, "VibeMux") == "2"


def test_unknown_app_identity_is_preserved(tmp_path: Path) -> None:
    installed, staged, backup = (tmp_path / path for path in ("installed", "stage", "backup"))
    bundles(installed, "1")
    bundles(staged, "2")
    plist = installed / "VibeMux WebUI.app/Contents/Info.plist"
    plist.write_bytes(plistlib.dumps({"CFBundleIdentifier": "com.example.unrelated"}))
    with pytest.raises(ValueError, match="identity"):
        installer.activate(staged, installed, backup)
    assert revision(installed, "VibeMux") == "1"
    assert plistlib.loads(plist.read_bytes())["CFBundleIdentifier"] == "com.example.unrelated"
