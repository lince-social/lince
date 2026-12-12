"""Run a revision's prebuilt Geist programs with no user profile or compiler.

Use --relocate once on a fresh bundle when the host lacks the build system's
dynamic linker. Use --full for withheld studies and the entire interface suite.
All effects and histories stay in a disposable Cell.
"""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import re
import runpy
import subprocess
import sys
import tempfile
import time
import traceback


def digest(path):
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


def require(condition, detail):
    if not condition:
        raise AssertionError(str(detail))


def prepare(programs, bundle, relocate):
    for relative, expected in programs["sha256"].items():
        path = bundle / relative
        require(path.resolve().is_relative_to(bundle), relative)
        require(digest(path) == expected, f"Binary hash mismatch for {relative}")
    if relocate:
        libraries = bundle / "lib"
        loader = libraries / "ld-linux-x86-64.so.2"
        require(loader.is_file(), "Missing test loader")
        for name in programs["programs"]:
            subprocess.run([str(loader), "--library-path", str(libraries),
                            str(bundle / "patchelf"), "--set-interpreter", str(loader),
                            "--force-rpath", "--set-rpath", str(libraries),
                            str(bundle / name)], check=True)


def scratch(directory):
    env = os.environ.copy()
    for name in list(env):
        if name.startswith(("LINCE_", "XDG_", "SSH_", "GITHUB_", "ACTIONS_", "GH_")):
            del env[name]
    for name in ("HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME",
                 "XDG_CACHE_HOME", "XDG_RUNTIME_DIR", "TMPDIR"):
        path = directory / name
        path.mkdir(mode=0o700, parents=True, exist_ok=True)
        env[name] = str(path)
    env.update(RUST_MIN_STACK="33554432", RUST_BACKTRACE="1", WGPU_BACKEND="vulkan")
    return env


def journey(lince, env, directory, output):
    (directory / "cell").mkdir(mode=0o700)
    argv = [str(lince), "geist", "--directory", str(directory / "cell")]
    elapsed = []
    with (output / "headless.log").open("w") as log:
        with subprocess.Popen(argv + ["--stream"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=log, text=True, env=env) as process:
            def send(verb, **kwargs):
                before = time.monotonic_ns()
                process.stdin.write(json.dumps({"do": verb, **kwargs}) + "\n")
                process.stdin.flush()
                response = process.stdout.readline()
                require(response, "Cell closed. See headless.log")
                data = json.loads(response)
                elapsed.append((verb, time.monotonic_ns() - before))
                require(not isinstance(data, dict) or "error" not in data, data)
                return data

            try:
                report = send("coverage")
                (output / "coverage.json").write_text(json.dumps(report, indent=2))
                require(report["missing"] == 0, report["families"])
                require(report["unavailable"] > 0, "Disconnected clients must be visible")
                lab = send("describe", owner="laboratory")
                spec = dict(method="study.thermistor/1", trust_local=True,
                            input="B44 teaching load in the one-node stage 148 thermal ladder",
                            parameters=json.dumps(["5", "10", "0.004", "5", "128"]))
                result = send("model", task={"study": spec})
                page = send("read", call={"owner":"laboratory","member":"output",
                                         "version":1,"subject":result["output"]})
                require(page["done"] and len(page["bytes"]) == result["bytes"] > 0, page)
                config = lab["commands"]["config"]
                config.update(hidden=[3], epochs=2)
                channel = dict(name="signal", unit="1", kind="Real", min=-1, max=1)
                snap = dict(schema=dict(identity="fresh feature", revision=1, inputs=[channel],
                                        outputs=[dict(channel, name="answer")]), values=[0.25])
                def train(operation):
                    return send("train", operation=operation)
                samples = [dict(episode=i, input=[i/10], target=[0.25]) for i in range(8)]
                project = train({"Prepare": dict(snapshot=snap, period_ns=1000000,
                                                 config=config, rows=samples)})
                created = train({"Create": dict(project=project, method="Demonstrations",
                                                lifetime="Persistent")})
                task = {"id": created["id"]}
                train({"Enqueue": task})
                started = train({"Start": task})
                require(started["epoch"] == 1, started)
                end = train({"Wait": task})
                require(end["status"] == "Completed", end)
                def external(path):
                    send("provider", name="teacher", socket=str(path))
                    description = send("train", provider="teacher", operation="DescribeProvider")
                    job = send("train", provider="teacher", operation={"Create": dict(
                        project=project, method={"Provider": description}, lifetime="Persistent")})
                    job_id = {"id": job["id"]}
                    send("train", provider="teacher", operation={"Start": job_id})
                    trained = train({"Wait": job_id})
                    require(trained["status"] == "Completed", trained)
                    require(send("model", task={"job": job["id"]})["artifact"], "No external artifact")
                    candidate = dict(name="live provider", reads={}, budget_ms=5000,
                                     runtime={"service": dict(provider="teacher",
                                              inputs=[{"read":"/event/x"}], outputs=["y"])},
                                     result={"read":"/model/y"})
                    value = send("preview", draft=candidate, event={"x":0.5})
                    require(value["decision"]["result"] == -0.25, value)
                    send("provider", name="teacher", socket=None)
                runpy.run_path(str(Path(__file__).with_name("geist_provider.py")))["serve"](external, env)
                artifact = send("model", task={"job": created["id"]})["artifact"]
                require(artifact and len(artifact) == 64, artifact)
                draft = dict(name="independent observation", reads={}, budget_ms=60000,
                             runtime={"model": dict(artifact=artifact, inputs=[{"read":"/event/x"}],
                                                    outputs=["y"])}, result={"read":"/model/y"})
                event = dict(x=0.25)
                proposed = send("preview", draft=draft, event=event)
                key = send("install", draft=draft)["binding"]
                send("change", binding=key, change="enable")
                result = send("invoke", binding=key, ticket="first", event=event)
                require(result["decision"]["result"] == proposed["decision"]["result"], result)
                require(math.isfinite(result["decision"]["result"]), "Invalid inference")
                require(send("invoke", binding=key, ticket="first", event=event) == result,
                        "A retry changed the decision")
                send("change", binding=key, change="release")
                (output / "job.json").write_text(json.dumps({"artifact":artifact,"head":end,
                                                           "ticket":result,"timings_ns":elapsed}))
            finally:
                process.stdin.close()
                process.wait(timeout=60)
        require(process.returncode == 0, process.returncode)
        replay = subprocess.run(argv, env=env, text=True, input=json.dumps(
            {"do":"replay", "binding":key, "ticket":"first"}),
            stdout=subprocess.PIPE, stderr=log, check=True, timeout=60)
        answer = json.loads(replay.stdout)
        require(answer["matches"] and answer["external_calls"] == 0, answer)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--full", action="store_true")
    parser.add_argument("--relocate", action="store_true")
    parser.add_argument("--revision")
    parser.add_argument("--only", action="append", default=[])
    args = parser.parse_args()
    bundle = args.bundle.resolve()
    output = args.output.resolve()
    require(output.is_relative_to(Path("target").resolve()), "Write evidence under target/")
    output.mkdir(mode=0o700, parents=True, exist_ok=True)
    build = json.loads((bundle / "suite.json").read_text())
    require(not args.revision or args.revision == build["revision"], "Wrong suite revision")
    prepare(build, bundle, args.relocate)
    report = {"revision":build["revision"], "machine":platform.platform(),
              "hardware_budgets":"unmeasured", "full":args.full, "runs":[]}
    def stage(name, argv=None):
        if args.only and name not in args.only:
            return
        print("Running", name, flush=True)
        started = time.monotonic_ns()
        status = {"case":name, "started_ns":time.time_ns()}
        try:
            # Unix socket names include the entire path. Keep temporary Cell
            # profiles short even when the evidence directory is deeply nested.
            with tempfile.TemporaryDirectory(prefix="geist-", dir="/tmp") as raw:
                root = Path(raw)
                env = scratch(root)
                env["LINCE_GEIST_TEST_WORKER"] = str(bundle / "lince-laboratory-worker")
                if argv:
                    with (output / (name + ".log")).open("w") as log:
                        result = subprocess.run(argv, env=env, stdout=log, stderr=subprocess.STDOUT,
                                                timeout=7200 if args.full else 1800)
                    status["exit_code"] = result.returncode
                    if name.startswith("test-"):
                        counts = re.search(
                            r"test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed; "
                            r"(\d+) ignored; (\d+) measured; (\d+) filtered out",
                            (output / (name + ".log")).read_text(errors="replace"),
                        )
                        if counts:
                            status["tests"] = dict(zip(
                                ("passed", "failed", "ignored", "measured", "filtered"),
                                map(int, counts.groups()),
                            ))
                    require(result.returncode == 0, f"{name} exited {result.returncode}")
                else:
                    journey(bundle / "lince", env, root, output)
            status["outcome"] = "pass"
        except Exception:
            status.update(outcome="fail", exception=traceback.format_exc())
            print(status["exception"], file=sys.stderr, flush=True)
        status["elapsed_ns"] = time.monotonic_ns() - started
        report["runs"].append(status)
        (output / "report.json").write_text(json.dumps(report, indent=2))

    def drive(name, suite):
        stage(name, [bundle / "lince","drive","--host","null","--suite",suite,
                     "--report",output / (name + ".json"),"--limit","600"])
    # Keep the owner's mandatory case first even before a non-interface study.
    drive("protein", "protein")
    for program in ("lingua", "particle"):
        if program not in build["programs"]:
            continue
        if program == "lingua":
            for operation in ("check", "fmt"):
                for plan in ("Geist.lingua", "geist"):
                    stage(f"lingua-{operation}-{plan}", [bundle / "lingua", operation,
                                                       Path("institute/trails") / plan])
        else:
            stage(program, [bundle / program])
    for name, meta in sorted(build["programs"].items()):
        if not name.startswith("test-"):
            continue
        flags = ["--test-threads=1"]
        if meta["kind"] != "test":
            filters = {
                "geist": [], "plan": [], "dynamics": ["areas", "articulation", "jointed"],
                "journal": ["delegation", "query"], "kernel": ["master", "activity"],
                "karma": ["occurrence", "geist"], "store": ["karma"],
                "content": ["behavior"], "workspace": ["scene", "behavior", "areas"],
            }
            flags += filters.get(Path(meta["source"]).parts[1], ["geist"])
        if args.full and name.startswith("test-laboratory-"):
            flags += ["--include-ignored"]
        stage(name, [bundle / name, *flags])
    stage("upgrade", [sys.executable, "-IB", Path("crates/store/tests/geist_upgrade.py")])
    stage("provider", [sys.executable, "-IB", Path(__file__).with_name("geist_provider.py")])
    stage("headless")
    drive("geist", "geist")
    if args.full:
        drive("interface", "all")
    failed = [r["case"] for r in report["runs"] if r["outcome"] != "pass"]
    require(report["runs"] and not failed, f"Failed cases {failed}")
    print("Evidence", output / "report.json")


if __name__ == "__main__":
    main()
