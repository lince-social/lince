import json
import os
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import desktop_release as release


REVISION = "a" * 40
ROLLING = "rolling-1234-1"
REPOSITORY = "example/lince"


def identity(target):
    linux = target == release.LINUX
    return {
        "version": release.version(), "revision": REVISION, "target": target,
        "profile": "release", "optimized": True, "instrumented": False, "opt_level": "3",
        "features": {"ui": True, "instinct": True, "park": linux, "facade": linux},
    }


class DesktopRelease(unittest.TestCase):
    def setUp(self):
        source = Path.cwd()
        scratch = self.enterContext(tempfile.TemporaryDirectory())
        os.chdir(scratch)
        self.addCleanup(os.chdir, source)
        self.enterContext(patch.dict(os.environ, {
            "HOME": scratch, "XDG_CONFIG_HOME": f"{scratch}/config",
            "XDG_DATA_HOME": f"{scratch}/data", "XDG_STATE_HOME": f"{scratch}/state",
            "XDG_CACHE_HOME": f"{scratch}/cache",
        }))
        Path("Cargo.toml").write_bytes((source / "Cargo.toml").read_bytes())
        Path("LICENSE").touch()
        Path("institute/packaging").mkdir(parents=True)
        Path("institute/packaging/desktop-release.md").touch()
        fonts = Path("institute/assets/fonts")
        for name in ("Lato/OFL.txt", "NotoSansMonoCJK/OFL.txt", "NotoSansMonoCJK/CREDITS.txt",
                     "NotoSansMonoCJK/NotoSansMonoCJKjp-Regular.otf"):
            (fonts / name).parent.mkdir(exist_ok=True, parents=True)
            (fonts / name).touch()
        self.directory = Path("binary-artifacts")
        self.directory.mkdir()
        linux = self.directory / release.archive_name(release.LINUX)
        binary = Path("lince/bin/lince")
        binary.parent.mkdir(parents=True)
        binary.write_bytes(b"\x7fELF")
        binary.chmod(0o755)
        Path("lince/revision").write_text(REVISION)
        Path("lince/build-info.json").write_text(json.dumps(identity(release.LINUX)))
        with tarfile.open(linux, "w:gz") as archive:
            archive.add("lince")
        Path(f"{linux}.target").write_text(release.LINUX)
        Path(f"{linux}.sha256").write_text(f"{release.checksum(linux)}  {linux.name}")

    def package(self, target, /, **overrides):
        executable = Path("target", target, "release", release.executable_name(target))
        executable.parent.mkdir(parents=True, exist_ok=True)
        executable.write_bytes(b"test binary")
        executable.chmod(0o755)
        info = json.dumps(identity(target) | overrides).encode()
        with patch("subprocess.check_output", return_value=info) as invoke:
            release.package(target, REVISION)
            self.assertEqual(invoke.call_args.args[0], [executable.resolve(), "--build-info"])

    def manifest(self, tag=ROLLING, all_desktops=True):
        return release.manifest(self.directory, REPOSITORY, REVISION, tag, all_desktops)

    def test_solo_and_combined_archives(self):
        solo = self.manifest(all_desktops=False)
        self.assertEqual([a["target"] for a in solo["assets"]], [release.LINUX])
        for target in release.NATIVE:
            with self.assertRaises(ValueError):
                self.manifest()
            self.package(target)
        with self.assertRaises(ValueError):
            self.manifest(all_desktops=False)
        combined = self.manifest()
        self.assertEqual(combined["assets"][0], solo["assets"][0])
        self.assertEqual(combined["channel"], "rolling")
        self.assertEqual([a["target"] for a in combined["assets"]], [release.LINUX, *release.NATIVE])
        with zipfile.ZipFile(self.directory / "lince-x86_64-pc-windows-msvc.zip") as archive:
            self.assertEqual(archive.read("lince/bin/lince.exe"), b"test binary")
        tagged = self.manifest("v1.2.3")
        self.assertEqual(tagged["version"], "1.2.3")
        self.assertEqual(tagged["channel"], "v1.2.3")
        for asset in tagged["assets"]:
            self.assertEqual(asset["url"], f"https://github.com/{REPOSITORY}/releases/download/v1.2.3/{asset['name']}")
            self.assertEqual(asset["sha256"], release.checksum(self.directory / asset["name"]))

    def test_bad_identity(self):
        for key, value in (("profile", "debug"), ("optimized", False), ("instrumented", True),
                           ("revision", "b" * 40), ("opt_level", "1"), ("features", {"ui": False}),
                           ("target", release.LINUX)):
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.package(release.WINDOWS, **{key: value})

    def test_mixed_or_corrupt_artifacts(self):
        for target in release.NATIVE:
            self.package(target)
        with self.assertRaises(ValueError):
            release.manifest(self.directory, REPOSITORY, "b" * 40, ROLLING, True)
        path = self.directory / release.archive_name(release.WINDOWS)
        Path(f"{path}.target").write_text(release.LINUX)
        with self.assertRaises(ValueError):
            self.manifest()
        Path(f"{path}.target").write_text(release.WINDOWS)
        path.write_bytes(b"bad download")
        with self.assertRaises(ValueError):
            self.manifest()


if __name__ == "__main__":
    unittest.main()
