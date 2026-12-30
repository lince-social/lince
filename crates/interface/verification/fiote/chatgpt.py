import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
from urllib.parse import parse_qs, urlsplit


def handoff(link):
    url = urlsplit(link)
    query = parse_qs(url.query, strict_parsing=True)
    redirect = urlsplit(query["redirect_uri"][0])
    if (url.scheme != "https" or url.netloc != "auth.openai.com"
            or url.path != "/api/accounts/authorize"
            or redirect.scheme != "http" or redirect.hostname != "127.0.0.1"
            or not redirect.port or redirect.path != "/auth/callback"
            or query["client_id"] != ["dynamic_agent_client"]
            or query["response_type"] != ["code"]
            or query["code_challenge_method"] != ["S256"]
            or "login_hint" in query or "id_token_hint" in query):
        raise ValueError("Expected a new ChatGPT authorization request")
    parts = (link, query["state"][0], query["nonce"][0], query["code_challenge"][0])
    with (Path(os.environ["XDG_RUNTIME_DIR"]) / "opened").open("a") as log:
        log.write(json.dumps([hashlib.sha256(p.encode()).hexdigest() for p in parts]) + "\n")


def environment(root):
    home = root / "home"
    programs = root / "bin"
    programs.mkdir()
    opener = programs / "xdg-open"
    opener.write_text('#!/bin/sh\nexec "$TEST_PYTHON" -I "$TEST_HANDLER" --handoff "$1"\n')
    opener.chmod(0o700)
    env = dict(HOME=str(home), PATH=str(programs), TMPDIR=str(root.parent),
               DBUS_SESSION_BUS_ADDRESS=f"unix:path={root}/no-bus",
               TEST_PYTHON=sys.executable, TEST_HANDLER=str(Path(__file__).resolve()),
               LANG="C.UTF-8", RUST_MIN_STACK="33554432")
    if "LD_LIBRARY_PATH" in os.environ:
        env["LD_LIBRARY_PATH"] = os.environ["LD_LIBRARY_PATH"]
    for key in ("RUNTIME_DIR", "CONFIG_HOME", "DATA_HOME", "STATE_HOME", "CACHE_HOME"):
        path = home / key
        path.mkdir(parents=True, mode=0o700)
        env["XDG_" + key] = str(path)
    return env


def step_error(phase, steps, failure):
    line = failure.get("line")
    if isinstance(line, int) and 1 <= line <= len(steps):
        return RuntimeError(f"{phase} line {line} failed at {steps[line - 1]}")
    return RuntimeError(f"{phase} failed to complete")


def exercise(binary, root, env, phase, start):
    run = root / phase
    run.mkdir()
    template = Path(__file__).with_suffix(".case.in").read_text()
    case = run / "connect.case"
    script = template.replace("@phase@", phase).replace("@start@", start)
    case.write_text(script)
    command = [binary, "drive", "--host", "null", "--limit", "80", "--one", run, case]
    journal = run / "journal.jsonl"
    deadline = time.monotonic() + 90
    with subprocess.Popen(command, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                          stderr=subprocess.DEVNULL) as process:
        try:
            while process.poll() is None:
                if journal.is_file():
                    with journal.open() as log:
                        first = log.readline()
                    if first.endswith("\n"):
                        raise step_error(phase, script.splitlines(), json.loads(first))
                if time.monotonic() >= deadline:
                    raise RuntimeError(f"{phase} timed out waiting for the scratch driver")
                time.sleep(0.2)
        finally:
            if process.poll() is None:
                process.kill()
    result = run / "result.json"
    if not result.exists():
        raise RuntimeError(f"{phase} failed to open the scratch Cell ({process.returncode})")
    report = json.loads(result.read_text())
    if (process.returncode or not report["passed"] or report["failed_steps"]
            or not report["steps_run"] or report["steps_run"] != report["steps_total"]):
        raise step_error(phase, script.splitlines(), report.get("failure") or {})
    opened = Path(env["XDG_RUNTIME_DIR"]) / "opened"
    requests = [json.loads(line) for line in opened.read_text().splitlines()]
    opened.unlink()
    if len(requests) != 3 or requests[0] != requests[1]:
        raise RuntimeError(f"{phase} must reopen the same sign-in request")
    print(f"ChatGPT {phase} passed {report['steps_run']} steps", flush=True)
    return [requests[0], requests[2]]


def verify(binary, root):
    env = environment(root)
    cell = root / "home/connect/cell"
    attempts = exercise(binary, root, env, "cold", 'place "Fiote Castle"')
    retained = [cell / name for name in ("lince.db.owner", ".lince-writer/decision.json",
                                         "fiote/native-host-id", "fiote/context/default.json")]
    original = [p.read_bytes() for p in retained]
    for name in ("default-fiote.json", "development-fiote.json"):
        if not json.loads((cell / "fiote" / name).read_text()):
            raise RuntimeError("Expected saved Fiote identities before database replacement")
    previous = root / "previous"
    previous.mkdir()
    for suffix in ("", "-wal", "-shm", "-journal"):
        source = cell / ("lince.db" + suffix)
        if not suffix or source.exists():
            source.rename(previous / source.name)
    attempts.extend(exercise(binary, root, env, "replaced",
                             'relaunch\nwait for label "New thread" in "Fiote Castle"'))
    if [p.read_bytes() for p in retained] != original or not (cell / "lince.db").is_file():
        raise RuntimeError("The new database should preserve local writer and Fiote configuration")
    if any(len(set(values)) != len(attempts) for values in zip(*attempts)):
        raise RuntimeError("A new login must use fresh authorization parameters")


if __name__ == "__main__":
    if sys.argv[1] == "--handoff":
        handoff(sys.argv[2])
    else:
        try:
            with tempfile.TemporaryDirectory(prefix="lince-drive-") as folder:
                verify(Path(sys.argv[1]).resolve(strict=True), Path(folder).resolve())
        except RuntimeError as error:
            raise SystemExit(f"ChatGPT connection check failed. {error}") from None
