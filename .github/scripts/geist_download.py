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
import runpy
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
    info = {key: item[key] for key in ("id", "name", "size_in_bytes", "digest")}
    info["attempt"] = str(meta["run_attempt"])
    return info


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


def verify_report(info, lane, payload):
    kind = "acceptance" if lane == "acceptance" else "evidence"
    index = payload / (kind + ".json")
    data = json.loads(index.read_bytes())
    require(all(str(data[k]) == str(info[k]) for k in ("run", "attempt", "revision")),
            f"Stale {kind} or different attempt")
    info["index"] = digest(index)
    if kind == "evidence":
        require(data["lane"] == (lane.removeprefix("evidence-") if lane != "evidence" else "regular"),
                "Wrong report lane")
        require({p.relative_to(payload).as_posix(): digest(p) for p in payload.rglob("*")
                 if p.is_file() and p != index} == data["sha256"], "Altered evidence")


def audit(folders):
    """Join the four newly verified archives without executing any downloaded code."""
    receipts = {lane: json.loads((p / "verified.json").read_bytes()) for lane, p in folders.items()}
    acceptance = folders["acceptance"] / "payload/acceptance.json"
    require(receipts["acceptance"]["index"] == digest(acceptance), "Acceptance changed after download")
    status = json.loads(acceptance.read_bytes())
    for info in receipts.values():
        require(all(str(info[k]) == str(status[k]) for k in ("revision", "run", "attempt")),
                "The reports must come from one run attempt")
    require(status["ci_complete"] is True and status["software_complete"] is True
            and status["native_coverage_complete"] is True and status["gaps"] == [],
            "Incomplete software coverage")
    reports = status["reports"]
    review = runpy.run_path(str(Path(__file__).with_name("geist_acceptance.py")))["contract_review"]
    for lane in ("regular", "optimized", "desktop"):
        name = "evidence" if lane == "regular" else "evidence-" + lane
        record = reports[lane]
        payload = folders[name] / "payload"
        require(record["index"] == receipts[name]["index"]
                and str(record["attempt"]) == str(status["attempt"])
                and record["result"] == "success" and record["missing_or_failed"] == [],
                f"Unmatched or incomplete {lane} report")
        report = json.loads((payload / "report.json").read_bytes())
        require(report["revision"] == status["revision"] and report["full"]
                and digest(payload / "matrix.json") == record["matrix"]["sha256"],
                f"Mismatch in {lane} report or trial matrix")
        if lane == "regular":
            contracts = review(report)
            require(contracts == record["contracts"]
                    and contracts["log_sha256"] == digest(payload / "test-laboratory-geist_contracts.log"),
                    "Unmatched contract evidence")
            source = record["source_review"]
            require(digest(payload / "implementation.json") == source["sha256"]
                    and source["verified"] is True and source["case_gaps"] == []
                    and not any(source["gaps"].values())
                    and source["pending_classification"] == source["unexercised"] == 0,
                    "Unresolved source coverage")
        else:
            comparison = report["comparison"]
            require(comparison == record["comparison"] and comparison["differences"] == []
                    and comparison["reference_sha256"] == reports["regular"]["matrix"]["sha256"]
                    and comparison["actual_sha256"] == record["matrix"]["sha256"],
                    f"Unmatched {lane} comparison")
    return dict(run=status["run"], attempt=status["attempt"], revision=status["revision"],
                receipts={k: {field: v[field] for field in ("id", "digest", "index")}
                          for k, v in receipts.items()},
                contracts=contracts, source=source, software_complete=True, native_coverage_complete=True,
                gaps=[], optimized_differences=[], desktop_differences=[], hardware="unmeasured")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=int)
    parser.add_argument("lane", help="audit, acceptance, release, suite, display, evidence[-lane] or focus-lane")
    parser.add_argument("revision", help="expected local commit")
    parser.add_argument("--archive-sha256", help="tarball digest published by the producing job")
    parser.add_argument("--resume-from", type=Path, help="Reuse an interrupted bundle.zip for this run and lane")
    args = parser.parse_args()
    require(re.fullmatch(r"[a-z][a-z0-9-]{0,60}", args.lane), "Invalid lane")
    revision = subprocess.check_output(
        ["git", "rev-parse", "--verify", "--end-of-options", args.revision + "^{commit}"], text=True
    ).strip()
    if args.lane != "audit":
        download(args, revision)
        return
    require(not args.resume_from and not args.archive_sha256, "Audit needs four complete reports")
    meta = api(f"runs/{args.run}")
    require(meta["conclusion"] == "success", "Expected a completed, successful integration run")
    folders = {}
    for lane in ("acceptance", "evidence", "evidence-optimized", "evidence-desktop"):
        request = argparse.Namespace(**{**vars(args), "lane": lane})
        folders[lane] = download(request, revision)
    receipt = audit(folders)
    require(str(meta["run_attempt"]) == str(receipt["attempt"]), "Run attempt changed during audit")
    with (folders["acceptance"] / "audit.json").open("x") as stream:
        json.dump(receipt, stream, indent=2)
    print(json.dumps(receipt), flush=True)


def download(args, revision):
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
    elif args.lane.startswith("evidence") or args.lane == "acceptance":
        verify_report(info, args.lane, payload)
    with (out / "verified.json").open("x") as receipt:
        json.dump(info, receipt, indent=2)
    print(json.dumps(info), flush=True)
    return out


if __name__ == "__main__":
    main()
