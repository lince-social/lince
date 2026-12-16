"""Retrieve one immutable Geist run artifact under target/, without running it.

Use a full commit hash or a local revision. Always compare the outer archive
with Actions metadata. A binary requires the corresponding internal digest
and manifest too. Extraction never follows an archive link.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tarfile
import tempfile
import zipfile


API = "repos/lince-social/lince/actions"
ROOT = Path("target/geist-audit")
FOCUSED_BINARIES = {"focus-host", "focus-placement"}


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def api(path):
    return json.loads(subprocess.check_output(["gh", "api", API + "/" + path]))


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def identify(run, lane, revision):
    meta = api(f"runs/{run}")
    workflow = ("geist-focus" if lane.startswith("focus-") else
                "geist-display" if lane == "display" or lane.startswith("rehearsal-") else "geist")
    require(meta["path"] == f".github/workflows/{workflow}.yml"
            and meta["event"] == "workflow_dispatch" and meta["head_branch"] == "main"
            and meta["head_sha"] == revision, "Unexpected source run, workflow or commit")
    name = "geist-" + lane
    if workflow != "geist-display":
        name += "-" + revision
    artifacts = api(f"runs/{run}/artifacts?per_page=100")["artifacts"]
    matches = [a for a in artifacts if a["name"] == name and not a["expired"]]
    require(len(matches) == 1, f"Expected one unexpired artifact named {name}")
    item = matches[0]
    require(re.fullmatch(r"sha256:[0-9a-f]{64}", item["digest"] or ""), "Missing Actions digest")
    return {key: item[key] for key in ("id", "name", "size_in_bytes", "digest")}


def unpack_zip(archive, destination):
    with zipfile.ZipFile(archive) as z:
        for entry in z.infolist():
            name = Path(entry.filename)
            require(name.parts and not name.is_absolute() and ".." not in name.parts
                    and (entry.external_attr >> 16) & 0o170000 in (0, 0o040000, 0o100000),
                    "Invalid ZIP entry")
            output = destination / name
            if entry.is_dir():
                output.mkdir(parents=True, exist_ok=True)
                continue
            output.parent.mkdir(parents=True, exist_ok=True)
            with z.open(entry) as source, output.open("xb") as target:
                shutil.copyfileobj(source, target, 1024 * 1024)


def binaries(directory, lane, revision, expected):
    name = f"geist-{lane}.tar.gz"
    archive = directory / name
    checksum, filename = (directory / (name + ".sha256")).read_text().split()
    require(filename == name and digest(archive) == checksum, "Incorrect inner archive")
    if expected:
        require(expected == checksum, "Archive differs from the run summary")
    dest = directory / ("isolated" if lane == "display" else "programs")
    dest.mkdir()
    with tarfile.open(archive) as tar:
        seen = set()
        for member in tar:
            path = Path(member.name)
            require(path.parts and not path.is_absolute() and ".." not in path.parts
                    and path not in seen and (member.isdir() or member.isfile()),
                    "Non-regular or repeated archive entry")
            require((lane == "display" and member.name in {"lince", "revision", "build", "SHA256SUMS"})
                    or (lane != "display" and path.is_relative_to("geist-suite")),
                    f"Unknown path {path}")
            seen.add(path)
        tar.extractall(dest, filter="data")
    if lane == "display":
        manifest = dest / "SHA256SUMS"
        hashes = {p: d for d, p in (line.split() for line in manifest.read_text().splitlines())}
        require(set(hashes) == {"lince", "revision", "build"}
                and (dest / "revision").read_text().strip() == revision, "Different display build")
    else:
        dest = dest / "geist-suite"
        manifest = dest / "suite.json"
        suite = json.loads(manifest.read_text())
        require(suite["revision"] == revision and suite["programs"], "Unexpected suite revision")
        hashes = suite["sha256"]
        for program, meta in suite["programs"].items():
            require(Path(program).name == program and program in hashes and os.access(dest / program, os.X_OK),
                    f"Missing executable {program}")
            if lane == "release" or lane in FOCUSED_BINARIES:
                require(meta["profile"]["opt_level"] == "3" and not meta["profile"]["debug_assertions"],
                        f"Unoptimized executable {program}")
    actual = {p.relative_to(dest).as_posix(): digest(p) for p in dest.rglob("*")
              if p.is_file() and p != manifest}
    require(actual == hashes, "Unverified file in binary bundle")
    return dict(tar_sha256=checksum, manifest_sha256=digest(manifest), files=len(actual))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=int)
    parser.add_argument("lane", help="release, suite, display, evidence[-lane] or focus-lane")
    parser.add_argument("revision", help="expected local commit")
    parser.add_argument("--archive-sha256", help="tarball digest published by the producing job")
    parser.add_argument("--resume-from", type=Path, help="Reuse an interrupted bundle.zip for this run and lane")
    args = parser.parse_args()
    require(re.fullmatch(r"[a-z][a-z0-9-]{0,60}", args.lane), "Invalid lane")
    revision = subprocess.check_output(
        ["git", "rev-parse", "--verify", "--end-of-options", args.revision + "^{commit}"], text=True
    ).strip()
    info = identify(args.run, args.lane, revision)
    folder = ROOT / str(args.run)
    folder.mkdir(parents=True, exist_ok=True)
    out = Path(tempfile.mkdtemp(prefix=args.lane + "-", dir=folder))
    archive = out / "bundle.zip"
    print(f"Downloading {info['name']} to {out}", flush=True)
    with archive.open("xb") as stream:
        if args.resume_from:
            previous = args.resume_from.resolve(strict=True)
            require(previous.parent.parent == folder.resolve() and previous.name == "bundle.zip"
                    and previous.parent.name.startswith(args.lane + "-") and previous.is_file()
                    and previous != archive.resolve(), "Expected an earlier download of this run and lane")
            # Never append to the original evidence. Only the combined digest
            # supplied by Actions can authorize extraction.
            with previous.open("rb") as prefix:
                shutil.copyfileobj(prefix, stream, length=1024 * 1024)
        offset = stream.tell()
        remaining = info["size_in_bytes"] - offset
        require(remaining >= 0, "Archive prefix exceeds Actions artifact size")
        if remaining:
            headers = ["-H", f"Range: bytes={offset}-"] if offset else []
            stream.flush()
            subprocess.run(["gh", "api", "--allow-escape-sequences", *headers,
                            f"{API}/artifacts/{info['id']}/zip"], stdout=stream,
                           check=True, timeout=max(1800, remaining // 400_000))
    require(archive.stat().st_size == info["size_in_bytes"] and
            "sha256:" + digest(archive) == info["digest"], "Outer artifact digest mismatch")
    payload = out / "payload"
    payload.mkdir()
    unpack_zip(archive, payload)
    info.update(run=args.run, revision=revision)
    if args.lane in FOCUSED_BINARIES:
        require((payload / "revision").read_text().strip() == revision, "Wrong focused revision")
    if args.lane in {"release", "suite", "display"} or args.lane in FOCUSED_BINARIES:
        info.update(binaries(payload, args.lane, revision, args.archive_sha256))
    elif args.lane.startswith("focus-"):
        require((payload / "revision").read_text().strip() == revision, "Wrong focused revision")
    elif args.lane.startswith("evidence"):
        index = payload / "evidence.json"
        data = json.loads(index.read_text())
        require(data["revision"] == revision and str(data["run"]) == str(args.run), "Stale evidence")
        require({p.relative_to(payload).as_posix(): digest(p) for p in payload.rglob("*")
                 if p.is_file() and p != index} == data["sha256"], "Altered evidence")
    with (out / "verified.json").open("x") as receipt:
        json.dump(info, receipt, indent=2)
    print(json.dumps(info), flush=True)


if __name__ == "__main__":
    main()
