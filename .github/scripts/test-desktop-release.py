import io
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


def source_url(tag):
    return f"https://github.com/{REPOSITORY}/releases/download/{tag}/{release.SOURCE}"


def identity(target, tag):
    return {
        "version": release.version(), "revision": REVISION, "target": target,
        "profile": "release", "optimized": True, "instrumented": False, "opt_level": "3",
        "source": source_url(tag),
        "features": {"ui": True, "instinct": True, "park": target == release.LINUX, "facade": True},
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
        for path in [*release.resources(release.LINUX).values(), release.PACKAGING / "licenses/SOURCE.txt"]:
            self.assertTrue((source / path).is_file(), path)
            path.parent.mkdir(exist_ok=True, parents=True)
            path.write_bytes((source / path).read_bytes() if path.suffix != ".otf" else b"font")
        self.directory = Path("binary-artifacts")
        self.directory.mkdir()
        self.source = self.directory / release.SOURCE
        self.package_source(REVISION)
        self.package(release.LINUX)

    def package_source(self, revision):
        root = Path("lince")
        (root / "vendor").mkdir(parents=True, exist_ok=True)
        (root / ".cargo").mkdir(exist_ok=True)
        for name in ("BUILD.md", "COPYING", "THIRD-PARTY.txt", "Cargo.lock", ".cargo/config.toml", "flake.lock"):
            (root / name).touch()
        (root / "revision").write_text(revision)
        with tarfile.open(self.source, "w:gz") as archive:
            archive.add(root)
        release.write_checksum(self.source)

    def package(self, target, /, tag=ROLLING, **overrides):
        executable = Path("target", target, "release", release.executable_name(target))
        executable.parent.mkdir(parents=True, exist_ok=True)
        executable.write_bytes(b"\x7fELF" if target == release.LINUX else b"test binary")
        executable.chmod(0o755)
        info = json.dumps(identity(target, tag) | overrides).encode()

        def notices(command, check):
            self.assertTrue(check)
            self.assertEqual(command[-2], target)
            command[-1].write_text("notices")

        with patch("subprocess.check_output", return_value=info) as invoke, patch("subprocess.run", notices):
            release.package(target, REVISION, source_url(tag))
            self.assertEqual(invoke.call_args.args[0], [executable.resolve(), "--build-info"])

    def manifest(self, tag=ROLLING, all_desktops=True):
        return release.manifest(self.directory, REPOSITORY, REVISION, tag, all_desktops)

    def test_solo_and_combined_archives(self):
        solo = self.manifest(all_desktops=False)
        self.assertEqual([a["target"] for a in solo["assets"]], [release.LINUX])
        self.assertEqual(solo["source"], {"url": source_url(ROLLING), "sha256": release.checksum(self.source)})
        with tarfile.open(self.directory / release.archive_name(release.LINUX)) as archive:
            self.assertEqual([f.name for f in archive if f.isfile() and f.mode & 0o111], ["lince/bin/lince"])
            session = archive.extractfile("lince/share/wayland-sessions/lince.desktop").read()
            self.assertIn(b"Exec=dbus-run-session -- lince --park", session)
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
        with zipfile.ZipFile(self.directory / release.archive_name(release.WINDOWS)) as archive:
            self.assertEqual(archive.read("lince/bin/lince.exe"), b"test binary")
        with self.assertRaises(ValueError):
            self.manifest("v1.2.3")
        for target in (release.LINUX, *release.NATIVE):
            self.package(target, tag="v1.2.3")
        tagged = self.manifest("v1.2.3")
        self.assertEqual(tagged["version"], "1.2.3")
        self.assertEqual(tagged["channel"], "v1.2.3")
        for asset in tagged["assets"]:
            self.assertEqual(asset["url"], f"https://github.com/{REPOSITORY}/releases/download/v1.2.3/{asset['name']}")
            self.assertEqual(asset["sha256"], release.checksum(self.directory / asset["name"]))

    def test_bad_identity(self):
        for key, value in (("profile", "debug"), ("optimized", False), ("instrumented", True),
                           ("revision", "b" * 40), ("opt_level", "1"), ("features", {"ui": False}),
                           ("target", release.LINUX), ("source", "wrong")):
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.package(release.WINDOWS, **{key: value})

    def test_extra_executables(self):
        self.package(release.WINDOWS)
        path = self.directory / release.archive_name(release.WINDOWS)
        with zipfile.ZipFile(path, "a") as archive:
            archive.writestr("lince/bin/worker.exe", b"extra")
        with self.assertRaises(ValueError):
            release.verify_archive(path, release.WINDOWS, REVISION, source_url(ROLLING))
        path = self.directory / release.archive_name(release.LINUX)
        original = io.BytesIO(path.read_bytes())
        with tarfile.open(fileobj=original) as old, tarfile.open(path, "w:gz") as new:
            for member in old:
                new.addfile(member, old.extractfile(member) if member.isfile() else None)
            extra = tarfile.TarInfo("lince/bin/worker")
            extra.mode = 0o755
            new.addfile(extra)
        release.write_checksum(path)
        with self.assertRaises(ValueError):
            self.manifest(all_desktops=False)

    def test_missing_or_mismatched_source(self):
        self.package_source("b" * 40)
        with self.assertRaises(ValueError):
            self.manifest(all_desktops=False)
        self.source.write_bytes(b"corrupt")
        with self.assertRaises(ValueError):
            self.manifest(all_desktops=False)
        self.source.unlink()
        with self.assertRaises(ValueError):
            self.manifest(all_desktops=False)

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
