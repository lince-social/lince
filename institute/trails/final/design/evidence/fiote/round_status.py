"""Observe one installation's checks for a numeric Karma Command.

The local JSON file chooses checkout, revision (full SHA), run, attempt,
timeout_seconds, local (suite names), and optionally repository and jobs
(exact Actions job names). A producer runs verify.py with --out pointing at
rounds/SHA/RUN/ATTEMPT/SUITE next to the JSON file and --attempt
SHA/RUN/ATTEMPT/SUITE. The Command only reads producers. A sibling file
named paused suspends observation. Each attempt keeps its own report.
"""

import argparse
from contextlib import contextmanager
import hashlib
import json
from pathlib import Path
import re
import subprocess
from time import time

from attempt import publish


def plan(path):
    spec = json.loads(path.read_text())
    sha = spec["revision"]
    if not re.fullmatch("[0-9a-f]{40}", sha):
        raise ValueError("Expected a full revision")
    for key in ("run", "attempt", "timeout_seconds"):
        if type(spec[key]) is not int or spec[key] <= 0:
            raise ValueError(key)
    suites, jobs = spec.get("local", []), spec.get("jobs", [])
    if not isinstance(suites, list) or not isinstance(jobs, list) or not (suites or jobs):
        raise ValueError("Choose required checks")
    for suite in suites:
        if not re.fullmatch("[A-Za-z0-9][A-Za-z0-9_-]{0,79}", suite):
            raise ValueError("Invalid suite name")
    if jobs:
        if not re.fullmatch(r"[\w.-]+/[\w.-]+", spec["repository"], re.ASCII) or any(
            part in {".", ".."} for part in spec["repository"].split("/")
        ):
            raise ValueError("Expected owner/repository")
        if any(not isinstance(job, str) or not job.strip() or len(job) > 240 for job in jobs):
            raise ValueError("Expected Actions job names")
    names = [f"local/{s}" for s in suites] + [f"actions/{j}" for j in jobs]
    if len(names) != len(set(names)):
        raise ValueError("Repeated check")
    key = f"{sha}/{spec['run']}/{spec['attempt']}"
    return spec, key, names


@contextmanager
def exclusive(folder):
    # Concurrent Command requests must never overwrite a finished observation.
    import fcntl
    with (folder / ".lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        yield


def terminal(value, reason, evidence=None):
    return dict(value=value, status=reason, evidence=evidence)


def local_status(file, expected, now, timeout):
    try:
        # Snapshot the exact evidence used for the decision. Never archive
        # logs, credentials, prompts or paths from arbitrary input fields.
        data = json.loads(file.read_text())
    except FileNotFoundError:
        return None
    except (OSError, ValueError):
        return terminal(-1, "unreadable")
    if not isinstance(data, dict) or data.get("attempt") != expected:
        return terminal(-1, "different attempt")
    start, end = data.get("started_at"), data.get("finished_at")
    if type(start) is not int or not 0 < start <= now or now - start > timeout:
        return terminal(-1, "expired or invalid start")
    if data.get("status") == "running" and end is None:
        return None
    if type(end) is not int or not start <= end <= now:
        return terminal(-1, "invalid completion")
    passed = data.get("status") == "passed"
    outcome = terminal(1 if passed else -1, "passed" if passed else "failed", file.as_uri())
    outcome.update(started_at=start, finished_at=end)
    return outcome


def actions(spec, needed):
    repo, run, number = spec["repository"], spec["run"], spec["attempt"]
    endpoint = f"repos/{repo}/actions/runs/{run}/attempts/{number}/jobs?per_page=100"
    result = subprocess.run(
        ["gh", "api", "--hostname", "github.com", "--paginate", endpoint, "--jq",
         ".jobs[] | {name,head_sha,run_id,run_attempt,id,status,conclusion}"],
        stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL, stdout=subprocess.PIPE,
        timeout=min(15, spec["timeout_seconds"]), check=True, text=True,
    )
    rows = [json.loads(line) for line in result.stdout.splitlines() if line]
    results = {}
    for name in needed:
        matches = [row for row in rows if row["name"] == name]
        if not matches:
            continue
        job = matches[0]
        if (len(matches) != 1 or job["head_sha"] != spec["revision"]
                or job["run_id"] != run or job["run_attempt"] != number
                or type(job["id"]) is not int or job["id"] <= 0):
            results[name] = terminal(-1, "ambiguous or mismatched job")
        elif job["status"] == "completed":
            evidence = f"https://github.com/{repo}/actions/runs/{run}/job/{job['id']}"
            conclusion = job.get("conclusion")
            state = conclusion if conclusion in ("success", "cancelled", "failure", "timed_out", "skipped") else "inconclusive"
            results[name] = terminal(1 if state == "success" else -1, state, evidence)
    return results


def observe(path):
    path = path.resolve()
    spec, key, names = plan(path)
    folder = path.parent / "rounds" / key
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    report = folder / "result.json"
    digest = hashlib.sha256(json.dumps(spec, sort_keys=True).encode()).hexdigest()
    with exclusive(folder):
        now = int(time())
        data = (json.loads(report.read_text()) if report.exists() else
                dict(attempt=key, plan=digest, started_at=now, checks={}, value=0))
        if data["plan"] != digest or data["attempt"] != key:
            raise ValueError("Changed requirements need a fresh attempt")
        checks = data["checks"]
        if data.get("finished_at"):
            if set(checks) != set(names):
                raise ValueError("Incomplete evidence")
            return verdict(checks, names)
        if (path.parent / "paused").exists():
            return 0
        timeout = spec["timeout_seconds"]
        if not 0 <= now - data["started_at"] < timeout:
            for name in names:
                checks.setdefault(name, terminal(-1, "timed out"))
        local = [s for s in spec.get("local", []) if f"local/{s}" not in checks]
        if local:
            try:
                head = subprocess.check_output(
                    ["git", "-C", str(path.parent / spec["checkout"]), "rev-parse", "HEAD"],
                    stderr=subprocess.DEVNULL, timeout=5, text=True,
                ).strip()
            except (OSError, subprocess.SubprocessError):
                head = None
            for suite in local:
                file = folder / suite / "fiote-status.json"
                if head != spec["revision"] or file.resolve() != file:
                    outcome = terminal(-1, "wrong checkout or evidence path")
                else:
                    outcome = local_status(file, f"{key}/{suite}", now, timeout)
                if outcome:
                    checks[f"local/{suite}"] = outcome
        needed = [j for j in spec.get("jobs", []) if f"actions/{j}" not in checks]
        if needed:
            try:
                found = actions(spec, needed)
            except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError):
                # A transient API outage cannot turn a pending sibling green.
                found = {}
            for name, outcome in found.items():
                checks[f"actions/{name}"] = outcome
        data["value"] = verdict(checks, names)
        if data["value"]:
            data["finished_at"] = int(time())
        publish(report, data)
        return data["value"]


def verdict(checks, names):
    if any(name not in checks for name in names):
        return 0
    return 1 if all(checks[n]["value"] == 1 and checks[n].get("evidence") for n in names) else -1


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("installation", type=Path)
    try:
        print(observe(parser.parse_args().installation))
    except (OSError, KeyError, TypeError, ValueError, subprocess.SubprocessError):
        print(-1)
