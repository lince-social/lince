import hashlib
import io
import json
import os
import subprocess
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

import mirror_release as mirror

TAG = "rolling-677-1"
SHA = "a" * 40
FLAKE = mirror.FLAKE


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


class Mirror(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(patch.dict(os.environ, {
            "GH_REPO": "example/lince", "ROLLING_TAG": TAG, "GITHUB_SHA": SHA,
            "ACTION": "publish", "GITHUB_STEP_SUMMARY": str(self.root / "summary"),
        }))
        self.enterContext(patch.object(mirror, "gh", self.gh))
        self.enterContext(patch.object(mirror.time, "sleep"))
        self.enterContext(redirect_stdout(io.StringIO()))
        self.source = {name: name.encode() for name in mirror.FILES}
        self.expected = {name: digest(data) for name, data in self.source.items()}
        self.live = {}
        self.serial = 0
        self.tag = TAG
        self.notes = ""
        self.uploads = []
        self.failure = None
        for name in mirror.FILES:
            self.put(name, b"old")

    def put(self, name, data):
        self.serial += 1
        self.live[name] = {"id": self.serial, "name": name, "digest": digest(data), "state": "uploaded"}

    def gh(self, command, path, *args):
        if command == "api":
            if path.endswith("/latest"):
                return json.dumps({"tag_name": self.tag, "target_commitish": SHA, "assets": [
                    {"name": name, "digest": value, "state": "uploaded"} for name, value in self.expected.items()
                ]})
            if path.endswith("/tags/main-binary"):
                return json.dumps({"body": self.notes, "assets": list(self.live.values())})
            ref = int(path.split("/")[-1])
            name = next(n for n, info in self.live.items() if info["id"] == ref)
            if args[1] == "DELETE":
                self.assertNotIn(name, mirror.FILES)
                del self.live[name]
                return
            self.assertEqual(args[:3], ("--method", "PATCH", "-f"))
            target = args[3].removeprefix("name=")
            self.assertNotIn(target, self.live)
            if self.failure == name:
                self.failure = None
                raise subprocess.CalledProcessError(1, "HTTP 500 on rename")
            self.live[target] = dict(self.live.pop(name), name=target)
            return
        self.assertEqual(command, "release")
        if path == "download":
            self.assertEqual(args[:2], (TAG, "--dir"))
            for name in args[4::2]:
                (args[2] / name).write_bytes(self.source[name])
            return
        self.assertEqual(args[0], "main-binary")
        if path == "upload":
            for file in args[1:]:
                self.assertTrue(file.name.endswith(".next"))
                self.assertNotIn(file.name, self.live)
                self.uploads.append(file.name)
                self.put(file.name, file.read_bytes())
                if self.failure == "upload":
                    self.failure = None
                    raise subprocess.CalledProcessError(1, "HTTP 500 on upload")
                if self.failure == "corrupt":
                    self.put(file.name, b"corrupt")
                if self.failure == "superseded":
                    self.tag = "rolling-678-2"
            return
        self.assertIn(path, ("create", "edit"))
        self.notes = args[args.index("--notes") + 1]
        if path == "create":
            self.assertFalse(self.live)
            self.assertIn("--prerelease", args)
            for file in args[-len(mirror.FILES):]:
                self.put(file.name, file.read_bytes())
            if self.failure == "create":
                raise subprocess.CalledProcessError(1, "HTTP 500 after creation")

    def verified(self):
        self.assertEqual({name: info["digest"] for name, info in self.live.items()}, self.expected)
        self.assertIn(TAG, self.notes)
        self.assertIn(TAG, (self.root / "summary").read_text())

    def test_create_then_noop(self):
        self.live.clear()
        mirror.mirror(TAG, SHA, True, self.root)
        self.verified()
        mirror.main()
        self.verified()
        self.assertEqual(self.uploads, [])

    def test_unknown_result_of_create(self):
        self.live.clear()
        self.failure = "create"
        with patch.dict(os.environ, ACTION="create"):
            mirror.main()
        self.verified()

    def test_restart_between_renames(self):
        self.live[FLAKE + ".previous"] = dict(self.live.pop(FLAKE), name=FLAKE + ".previous")
        self.put(FLAKE + ".next", self.source[FLAKE])
        self.put(mirror.LINUX + ".next", b"obsolete")
        mirror.main()
        self.verified()
        self.assertNotIn(FLAKE + ".next", self.uploads)

    def test_missing_flake_and_then_missing_checksum(self):
        for name in (FLAKE, FLAKE + ".sha256"):
            del self.live[name]
        for name in list(self.live):
            self.put(name, self.source[name])
        mirror.main()
        self.verified()
        self.assertEqual(self.uploads, [FLAKE + ".next", FLAKE + ".sha256.next"])
        del self.live[FLAKE + ".sha256"]
        mirror.main()
        self.verified()
        self.assertEqual(len(self.uploads), 3)

    def test_interrupted_upload_reuses_staged_assets(self):
        self.failure = "upload"
        mirror.main()
        self.verified()
        self.assertEqual(len(self.uploads), len(mirror.FILES))

    def test_failed_rename_restores_old_files_before_retry(self):
        self.failure = FLAKE + ".next"
        previous = self.live.copy()
        with self.assertRaises(subprocess.CalledProcessError):
            mirror.mirror(TAG, SHA, False, self.root)
        self.assertEqual(previous, {name: self.live[name] for name in mirror.FILES})
        mirror.main()
        self.verified()
        self.assertEqual(len(self.uploads), len(mirror.FILES))

    def test_bad_stage_preserves_all_live_files(self):
        previous = self.live.copy()
        self.failure = "corrupt"
        with self.assertRaises(RuntimeError):
            mirror.main()
        self.assertEqual(previous, {name: self.live[name] for name in mirror.FILES})

    def test_older_release_cannot_overwrite_newer(self):
        previous = self.live.copy()
        mirror.mirror("rolling-676-1", SHA, False, self.root)
        self.assertEqual(self.live, previous)
        self.failure = "superseded"
        mirror.main()
        self.assertEqual(previous, {name: self.live[name] for name in mirror.FILES})

    def test_reject_unexpected_commit_or_digest(self):
        with self.assertRaises(ValueError):
            mirror.mirror(TAG, "b" * 40, False, self.root)
        self.source[FLAKE] = b"corrupt"
        with self.assertRaises(ValueError):
            mirror.main()
        del self.expected[FLAKE]
        with self.assertRaises(ValueError):
            mirror.main()
        self.assertEqual(self.uploads, [])


if __name__ == "__main__":
    unittest.main()
