import argparse
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import tempfile
import time
from contextlib import contextmanager, suppress


def require(condition, message):
    if not condition:
        raise ValueError(message)


@contextmanager
def running(command, env, log):
    with log.open("xb") as output:
        process = subprocess.Popen(command, cwd=env["HOME"], env=env, start_new_session=True,
                                   stdout=output, stderr=subprocess.STDOUT)
        try:
            yield process
        finally:
            if process.poll() is None:
                with suppress(ProcessLookupError):
                    os.killpg(process.pid, signal.SIGTERM)
                try:
                    process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    with suppress(ProcessLookupError):
                        os.killpg(process.pid, signal.SIGKILL)
                    process.wait()


def run(command, env, timeout=10):
    return subprocess.run(command, cwd=env["HOME"], env=env, capture_output=True,
                          text=True, timeout=timeout)


def nested(binary, revision, weston, env, out):
    client = weston.with_name("weston-presentation-shm")
    require(client.is_file(), f"Missing {client}")
    server = [weston, "--backend=headless", "--renderer=gl", "--fake-seat",
              "--no-config", "--socket=park-parent", "--width=1920", "--height=1080"]
    display = Path(env["XDG_RUNTIME_DIR"]) / "park-parent"
    with running(server, {k: v for k, v in env.items() if k != "LD_LIBRARY_PATH"}, out / "weston.log") as parent:
        deadline = time.monotonic() + 10
        while not display.is_socket():
            require(parent.poll() is None and time.monotonic() < deadline, "Check weston.log")
            time.sleep(.1)
        home = Path(env["HOME"])
        session = dict(env, WAYLAND_DISPLAY=display.name, LINCE_PARK_UWSM=shutil.which("touch"),
                       NOTIFY_SOCKET=str(home / "notify"))
        profile = str(home / "session")
        command = [binary, "--directory", profile, "--park-nested", "--park-outputs", "2",
                   "--park-duration", "6", "--", client, "-d", "16"]
        query = [binary, "--park-status", "--directory", profile]
        with running(command, session, out / "nested.log") as process:
            deadline = time.monotonic() + 25
            samples = []
            while len(samples) < 2:
                require(process.poll() is None and time.monotonic() < deadline,
                        "No moving client in the private session, check nested.log")
                result = run(query, session, 3)
                if result.returncode == 0:
                    row = json.loads(result.stdout)
                    require(row["pid"] == process.pid and row["revision"] == revision
                            and row["host"] == "nested" and row["active"] and not row["locked"],
                            "Unexpected session identity or state")
                    if row["clients"]["presented"] > 0:
                        samples.append(row)
                        (out / f"status-{len(samples)}.json").write_text(result.stdout)
                if len(samples) < 2:
                    time.sleep(1 if samples else .2)
            require(process.wait(timeout=15) == 0, "Nested session failed to exit cleanly")
        require(not (home / "finalize").exists(), "Nested session attempted to finalize the parent")
        require(run(query, session).returncode != 0, "Session still answers after exit")
    check_frames(*samples)


def check_frames(first, last):
    require(len(last["outputs"]) == 2 and all(o["composed"] > 0 for o in last["outputs"]),
            "Both virtual outputs must draw")
    progress = {key: last["clients"][key] - first["clients"][key]
                for key in ("commits", "frames_done", "presented", "releases")}
    print("Two virtual displays", last["gpu"]["name"], progress)
    require(all(n > 0 for n in progress.values()), "Client stalled")
    require(not any(last["clients"][key] for key in ("dispatch_errors", "import_failures", "x_exited"))
            and not last["stage"]["inputs_dropped"] and not last["stage"]["input_overruns"],
            "Client or input failure")


def headless(binary, revision, env, out):
    report = out / "cases.json"
    command = [binary, "drive", "--suite", "park", "--host", "headless", "--revision",
               revision, "--limit", "90", "--report", report]
    with running(command, env, out / "driver.log") as driver:
        exit_code = driver.wait(timeout=400)
    data = json.loads(report.read_text())
    cases = data["cases"]
    for case in cases:
        print(case["case"], case.get("steps_run", 0), "steps", case.get("failure") or "OK")
    require(exit_code == 0 and data["host"] == "headless" and data["suite"] == "park"
            and not data["stopped"] and data["passed"] == data["total"] == len(cases) == 4
            and all(c["passed"] and c.get("steps_run") == c["steps_total"] > 0 for c in cases),
            "Incomplete interface checks, see cases.json and driver.log")


def check(binary, revision, weston, root, out):
    keys = ("PATH", "LD_LIBRARY_PATH", "NIX_LD", "NIX_LD_LIBRARY_PATH", "VK_DRIVER_FILES",
            "XKB_CONFIG_ROOT", "FONTCONFIG_FILE", "FONTCONFIG_PATH", "LP_NUM_THREADS")
    env = {k: os.environ[k] for k in keys if k in os.environ}
    for key in ("HOME", "TMPDIR", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME",
                "XDG_CACHE_HOME", "XDG_RUNTIME_DIR"):
        (root / key).mkdir(mode=0o700)
        env[key] = str(root / key)
    env.update(LANG="C.UTF-8", LINCE_DISCOVERY_INTERNET="0", RUST_MIN_STACK="33554432",
               ALSA_CONFIG_PATH="/dev/null", PULSE_SERVER="unix:/dev/null", PIPEWIRE_REMOTE="private")
    stamp = run([binary, "--build-info"], env)
    stamp.check_returncode()
    (out / "build.json").write_text(stamp.stdout)
    info = json.loads(stamp.stdout)
    require(info["revision"] == revision and info["profile"] == "release" and info["optimized"]
            and info["features"]["park"] and not info["instrumented"], "Wrong Park release")
    missing = root / "no-session"
    require(run([binary, "--park-status", "--directory", missing], env).returncode != 0
            and not missing.exists(), "Status opened an absent session")
    for flags in (["--park-duration"], ["--park-duration", "0"], ["--park-outputs", "0"],
                  ["--park-outputs", "5"], ["--park-duration", "1", "--park-duration", "2"]):
        bad = run([binary, "--park-nested", *flags], env)
        require(bad.returncode != 0 and ("positive integer" in bad.stderr or "at most" in bad.stderr),
                f"Expected an early rejection of {flags}")
    failures = []
    checks = [(headless, (binary, revision, env, out))]
    if weston:
        checks.append((nested, (binary, revision, weston, env, out)))
    for test, arguments in checks:
        try:
            test(*arguments)
        except (OSError, ValueError, KeyError, subprocess.TimeoutExpired) as error:
            failures.append(f"{test.__name__}: {error}")
    require(not failures, "\n".join(failures))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("revision")
    parser.add_argument("--weston", type=Path, help="Also exercise two virtual displays and a Wayland client")
    args = parser.parse_args()
    os.umask(0o077)
    target = Path(__file__).resolve().parents[3] / "target"
    target.mkdir(exist_ok=True)
    output = Path(tempfile.mkdtemp(prefix="park-check-", dir=target))
    print(output, flush=True)
    with tempfile.TemporaryDirectory(prefix="park-", dir="/tmp") as scratch:
        check(args.binary.resolve(strict=True), args.revision, args.weston and args.weston.absolute(),
              Path(scratch), output)
