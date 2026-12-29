"""Run the shipped Fiote suite and inspect the same executable on a rendered desktop."""

import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
from uuid import uuid4

from attempt import recording


HERE = Path(__file__).resolve().parent
CASES = Path("crates/interface/cases")


def journeys(paths):
    """Index by case name since a restart names its producer, independent of file order."""
    result = {}
    for path in sorted(paths):
        name = re.search(r"^case (\w+)$", path.read_text(), re.M)[1]
        if name in result:
            raise ValueError(f"Duplicate case {name} in {path} and {result[name]}")
        result[name] = path
    return result


def check(path, expected, host, errors):
    try:
        report = json.loads(path.read_text())
        cases = report["cases"]
        if not isinstance(cases, list) or not all(
            isinstance(case, dict) and isinstance(case.get("case"), str) for case in cases
        ):
            raise ValueError("invalid case list")
    except (OSError, ValueError, KeyError, TypeError) as error:
        errors.append(f"Could not read {path.name} ({error})")
        return
    passed = sum(case.get("passed") is True for case in cases)
    if (report.get("host") != host or report.get("stopped") is not False
            or report.get("total") != len(cases) or report.get("passed") != passed):
        errors.append(f"{path.name} did not complete on the {host} host")
    actual = {case["case"] for case in cases}
    if actual != set(expected) or len(cases) != len(expected):
        errors.append(f"{path.name} has a different case list. Check the binary revision. "
                      f"Missing {sorted(set(expected) - actual)}, extra {sorted(actual - set(expected))}")
    # Crashes and blocked dependants have a reason but no step counters.
    steps = sum(n for case in cases if type(n := case.get("steps_run")) is int and n > 0)
    print(f"{path.name}  {passed}/{len(cases)} passed in {steps} recorded steps", flush=True)
    for case in cases:
        if case.get("passed") is not True:
            problem = case.get("failure")
            if not isinstance(problem, dict):
                problem = {}
            errors.append(f"{case['case']} line {problem.get('line') or '?'} — "
                          f"{str(problem.get('reason') or 'no result')[:300]}")
            continue
        count = case.get("steps_run")
        if (type(count) is not int or count <= 0 or count != case.get("steps_total")
                or case.get("failed_steps") != 0 or not isinstance(case.get("steps"), list)
                or len(case["steps"]) != count):
            errors.append(f"{case['case']} left unfinished steps")
            continue
        if host == "headless":
            for step in case["steps"]:
                if not isinstance(step, dict) or not isinstance(step.get("step"), str):
                    errors.append(f"{case['case']} has an incomplete step")
                elif step["step"].startswith("snapshot "):
                    detail = step.get("detail")
                    picture = detail.get("picture") if isinstance(detail, dict) else None
                    if not isinstance(picture, str) or not Path(picture).is_file() or not Path(picture).stat().st_size:
                        errors.append(f"{case['case']} line {step.get('line', '?')} did not save its picture")


def agent_journeys(peer, home, review):
    agent = home / "fiote-test-agent"
    shutil.copy2(peer, agent)
    (home / "work" / "next").mkdir(parents=True)
    for template in HERE.glob("program*.case.in"):
        folder = "login" if "login" in template.name else "narrow" if "narrow" in template.name else "work"
        work = home / folder
        work.mkdir(exist_ok=True)
        (review / template.stem).write_text(
            template.read_text().replace("@agent@", str(agent)).replace("@work@", str(work))
        )


def check_agent(home, errors):
    # Sign-in and Check must never send a prompt. A denied file must stay absent.
    for folder, expected in {
        "work": {"session/prompt": 5},
        "narrow": {"session/prompt": 1},
        "login": {"authenticate": 1, "logout": 1, "session/new": 4,
                  "session/set_config_option": 2, "session/prompt": 0},
    }.items():
        log = home / folder / "requests"
        requests = log.read_text().splitlines() if log.exists() else []
        if folder == "work":
            second = home / "work" / "next" / "requests"
            if second.is_file():
                requests.extend(second.read_text().splitlines())
        for method, count in expected.items():
            if requests.count(method) != count:
                errors.append(f"Agent {folder} received {requests.count(method)} {method}, expected {count}")
        if folder == "work" and "session/load" not in requests:
            errors.append("The agent did not resume its saved session")
    for name in ["narrow/hello.txt", "login/signin"]:
        if (home / name).exists():
            errors.append(f"Unexpected agent file {name}")
    hello = home / "work" / "hello.txt"
    if not hello.exists() or hello.read_text().rstrip("\n") != "Hello from the agent":
        errors.append("The approved edit did not reach the agent's working folder")
    answer = home / "work" / "answer"
    if not answer.exists() or '"choice":"right"' not in answer.read_text():
        errors.append("The agent did not receive the selected answer")
    sessions = home / "work" / "sessions"
    lines = sessions.read_text().splitlines() if sessions.exists() else []
    second = home / "work" / "next" / "sessions"
    if second.is_file():
        lines.extend(second.read_text().splitlines())
    folders = [json.loads(line).get("cwd") for line in lines]
    if not folders or folders[0] != str(home / "work") or folders[-1] != str(home / "work" / "next"):
        errors.append("The program did not open sessions in the original and updated folders")


def live_timings(report, folder):
    """Keep UI timings without the draft, provider messages or clipboard."""
    observations = []
    for case in json.loads(report.read_text())["cases"]:
        total = None
        for step in case.get("steps", []):
            name = step.get("step")
            if name == "key Enter":
                total = 0.0
            if total is None:
                continue
            duration = step.get("ms")
            if not isinstance(duration, (int, float)):
                total = None
                continue
            total += duration
            if name == 'wait gone button "Stop" in "Fiote Castle"':
                observations.append(dict(case=case["case"], line=step["line"],
                                         elapsed_ms=round(total), passed=case["passed"]))
                total = None
    (folder / "fiote-live-timings.json").write_text(json.dumps(observations, indent=2))


def verify(args, home):
    errors = []
    env = dict(os.environ, HOME=str(home), TMPDIR=str(home), RUST_MIN_STACK="33554432")
    for key in ["CONFIG_HOME", "DATA_HOME", "CACHE_HOME", "STATE_HOME", "RUNTIME_DIR"]:
        env["XDG_" + key] = str(home / key)
    (home / "RUNTIME_DIR").mkdir(mode=0o700)
    for key in ["LINCE_DATA_DIR", "LINCE_INTERFACE_DATA", "DISPLAY", "WAYLAND_DISPLAY"]:
        env.pop(key, None)

    def drive(report, *options):
        with report.open("w") as output:
            status = subprocess.run([args.binary, "drive", *options], env=env, stdout=output)
        if status.returncode:
            errors.append(f"{report.name} driver exited with {status.returncode}")

    native = journeys(path for path in CASES.glob("fiote-*.case")
                      if os.name == "posix" or path.name != "fiote-mcp.case")
    logic = args.logic_report or args.out / "fiote-cases.json"
    if not args.logic_report:
        drive(logic, "--host", "null", "--suite", "fiote")
    check(logic, native, "null", errors)

    review = home / "review"
    subprocess.run([sys.executable, "-B", HERE / "review.py", review], env=env, check=True)
    agent_journeys(args.agent, home, review)
    # The expanded tour and Protein walks add drawing checks to the originals.
    extra = journeys(review.glob("*.case"))
    if set(extra).intersection(native) != {"fiote_tour", "fiote_protein"}:
        raise ValueError("Unexpected overlap between drawing and native Fiote cases")
    controls = journeys([CASES / "protein-filter.case", *CASES.glob("edit-panel*.case"),
                         *HERE.glob("look-*.case")])
    walks = controls | native | extra
    report = args.out / "fiote-pictures.json"
    drive(report, "--host", "headless", "--patient", "--pictures", args.out, *walks.values())
    check(report, walks, "headless", errors)
    check_agent(home, errors)
    if args.ollama_port:
        live = home / "live-list.case"
        live.write_text((HERE / "live-list.case.in").read_text().replace("@port@", str(args.ollama_port)))
        paths = [live, HERE / "live-list-reopen.case"]
        if args.live_workspace:
            placement = home / "live-placement.case"
            placement.write_text((HERE / "live-placement.case.in").read_text().replace(
                "@port@", str(args.ollama_port)))
            paths.extend([HERE / "live-copy.case", HERE / "live-copy-reopen.case", placement])
        trial = journeys(paths)
        report = args.out / "fiote-live.json"
        drive(report, "--host", "headless", "--pictures", args.out, *trial.values())
        check(report, trial, "headless", errors)
        live_timings(report, args.out)
    return errors


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--agent", type=Path, help="ACP test peer from the same build")
    parser.add_argument("--out", type=Path)
    parser.add_argument("--attempt", default=uuid4().hex, help="Unique ID for the status Command")
    parser.add_argument("--logic-report", type=Path, help="Reuse the logic report from the CI build step")
    parser.add_argument("--ollama-port", type=int, help="Also exercise a dedicated local Ollama server")
    parser.add_argument("--live-workspace", action="store_true",
                        help="Also exercise placement, Undo and independent copies on the local model")
    args = parser.parse_args()
    if args.live_workspace and not args.ollama_port:
        parser.error("--live-workspace requires --ollama-port")
    if args.ollama_port is not None and not 0 < args.ollama_port <= 65535:
        parser.error("Ollama needs a valid port on 127.0.0.1")
    if args.agent is None:
        args.agent = args.binary.with_name("lince-acp-test-agent")
        if not args.agent.is_file():
            args.agent = Path("target/debug/lince-acp-test-agent")
    if not args.out:
        Path("target").mkdir(exist_ok=True)
        args.out = Path(tempfile.mkdtemp(prefix="fiote-verification.", dir="target"))
    args.out = args.out.resolve()
    args.out.mkdir(parents=True, exist_ok=True)
    # The directory also holds pictures and driver reports. Reserve it for
    # one attempt so a retry cannot replace a previous run's evidence.
    try:
        with (args.out / ".fiote-attempt").open("x") as reservation:
            reservation.write(args.attempt)
    except FileExistsError:
        parser.error("Use a fresh output directory for each attempt")
    print(f"Fiote attempt {args.attempt} in {args.out}", flush=True)
    with recording(args.out, args.attempt) as errors:
        for path in [args.binary, args.agent]:
            if not path.is_file() or not os.access(path, os.X_OK):
                parser.error(f"Expected an executable at {path}")
        args.binary = args.binary.resolve()
        try:
            parent = "/tmp" if sys.platform == "linux" else None
            with tempfile.TemporaryDirectory(prefix="fiote-", dir=parent) as folder:
                errors.extend(verify(args, Path(folder)))
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            errors.append(f"Verification interrupted ({error})")
    for message in errors:
        print(message, file=sys.stderr)
    return int(bool(errors))


if __name__ == "__main__":
    sys.exit(main())
