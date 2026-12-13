"""Run training over the private worker protocol across a real Cell restart."""
from contextlib import contextmanager
import json
from pathlib import Path
import secrets
import select
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time


def require(condition, detail):
    if not condition:
        raise AssertionError(detail)


def identity(prefix):
    return prefix + "_" + secrets.token_hex(13).upper()


@contextmanager
def worker(program, root):
    path = root / "lab.sock"
    argv = [program, "geist", "--directory", root / "cell", "--worker-socket", path]
    with subprocess.Popen(argv, stdin=subprocess.DEVNULL) as process:
        try:
            deadline = time.monotonic() + 60
            while not path.exists() and process.poll() is None and time.monotonic() < deadline:
                time.sleep(0.02)
            require(path.is_socket() and process.poll() is None, "Worker did not start")
            require(path.stat().st_mode & 0o077 == 0, "Worker socket is not private")
            yield path
        finally:
            if process.poll() is None:
                process.send_signal(signal.SIGINT)
                try:
                    process.wait(timeout=30)
                except subprocess.TimeoutExpired:
                    process.kill()
                    raise
        require(process.returncode == 0 and not path.exists(), "Worker did not close cleanly")


def exchange(path, channel, work, block=None, denied=False):
    nonce = identity("bridge")
    message = json.dumps(dict(version=2, nonce=nonce, channel=channel, work=work, block=block)).encode()
    with socket.socket(socket.AF_UNIX) as connection:
        connection.settimeout(90)
        connection.connect(str(path))
        connection.sendall(struct.pack(">I", len(message)) + message)
        with connection.makefile("rb") as stream:
            size, = struct.unpack(">I", stream.read(4))
            require(0 < size <= 64 << 20, size)
            answer = json.loads(stream.read(size))
    require(answer["nonce"] == nonce and answer["version"] == 2, "Mismatched worker reply")
    if denied:
        require("result" not in answer and answer.get("error"), answer)
        return answer["error"]
    require("error" not in answer, answer.get("error"))
    return answer["result"]


def exercise(program, root):
    channel = identity("channel")
    instance = identity("run")
    describe = dict(do="describe", owner="laboratory")

    def train(name, args, block=None, denied=False):
        return exchange(path, channel, dict(do="train", operation={name: args}), block, denied)

    with worker(program, root) as path:
        config = exchange(path, channel, describe)["commands"]["config"]
        config.update(hidden=[3], epochs=3)
        feature = dict(name="observation", unit="1", kind="Real", min=-1, max=1)
        schema = dict(identity="operator example", revision=1, inputs=[feature],
                      outputs=[dict(feature, name="correction")])
        project = train("Prepare", dict(snapshot=dict(schema=schema, values=[0.25]),
                        period_ns=1000000, config=config,
                        rows=[dict(episode=i, input=[i/10], target=[0.25]) for i in range(8)]))
        created = train("Create", dict(project=project, method="Demonstrations", lifetime="Persistent"))
        job = dict(id=created["id"])
        queued = train("Enqueue", job)
        train("Start", job, denied=True)
        first = dict(instance=instance, cursor=queued["cursor"])
        started = train("Start", job, first)
        require(started["epoch"] == 1 and started["status"] == "Running", started)
        require(started["cursor"] > first["cursor"], "Worker did not advance")

    with worker(program, root) as path:
        exchange(path, identity("channel"), describe, denied=True)
        exchange(path, channel, dict(do="list"), denied=True)
        # Losing a reply and reconnecting must never grant a second epoch.
        for operation in ("Inspect", "Start"):
            replay = train(operation, job, first)
            require(replay["cursor"] == started["cursor"] and replay["epoch"] == 1, replay)
        train("Step", job, first, denied=True)
        live = dict(instance=instance, cursor=started["cursor"])
        train("Step", job, dict(live, instance=identity("run")), denied=True)
        second = train("Step", job, live)
        require(second["epoch"] == 2 and second["status"] == "Running", second)
        last = dict(instance=instance, cursor=second["cursor"])
        complete = train("Step", job, last)
        require(complete["epoch"] == 3 and complete["status"] == "Completed", complete)
        require(train("Step", job, last)["cursor"] == complete["cursor"], "Duplicate epoch")
        artifact = exchange(path, channel, dict(do="model", task=dict(job=job["id"])))["artifact"]
        require(len(artifact) == 64, artifact)
        print(json.dumps(dict(epochs=complete["epoch"], artifact=artifact, cursor=complete["cursor"])))


def scheduler(program, root):
    """A one-shot command must not consume an activation meant for --serve."""
    argv = [program, "geist", "--directory", root / "cell"]

    def once(command):
        result = subprocess.run(argv, input=json.dumps(command), capture_output=True,
                                timeout=60, text=True)
        require(result.returncode == 0, result.stderr)
        return json.loads(result.stdout)

    draft = dict(name="Unattended schedule", runtime="rule", reads={}, budget_ms=5000,
                 wake=dict(period_ms=50, limit=2), result={"read": "/event/index"})
    key = once(dict(do="install", draft=draft))["binding"]
    enabled = once(dict(do="change", binding=key, change="enable"))
    history = dict(do="history", binding=key, after=0)
    time.sleep(0.15)
    require(once(history) == [], "A command process started its own scheduler")
    with subprocess.Popen(argv + ["--serve"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True) as process:
        try:
            deadline = time.monotonic() + 60
            while True:
                process.stdin.write(json.dumps(history) + "\n")
                process.stdin.flush()
                ready, _, _ = select.select([process.stdout], [], [], max(0, deadline - time.monotonic()))
                require(ready, "No response from supervised Cell")
                rows = json.loads(process.stdout.readline())
                require(isinstance(rows, list), rows)
                if len(rows) >= 2 and all(row["status"] == "passed" for row in rows):
                    break
                require(time.monotonic() < deadline, rows)
                time.sleep(0.05)
            process.stdin.close()
            # EOF leaves --serve supervising the Cell until interrupted.
            time.sleep(0.2)
            require(process.poll() is None, "The supervisor exited at EOF")
            process.send_signal(signal.SIGINT)
            require(process.wait(timeout=30) == 0, "Supervisor shutdown failed")
        finally:
            if process.poll() is None:
                process.kill()
    reopened = once(history)
    require(reopened == rows, ("The two-tick run was not preserved", rows, reopened))
    expected = [f"wake:{enabled['epoch']}:{i}" for i in range(2)]
    require([r["ticket"] for r in rows] == expected, rows)
    require(all(r["status"] == "passed" for r in rows), rows)
    for ticket in expected:
        result = once(dict(do="replay", binding=key, ticket=ticket))
        require(result["matches"] and not result["external_calls"], result)
    require(once(dict(do="change", binding=key, change="release"))["status"] == "released", key)
    print(json.dumps(dict(tickets=expected, status="released")))


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="geist-worker-", dir="/tmp") as directory:
        run = scheduler if sys.argv[2:] == ["--scheduler"] else exercise
        run(sys.argv[1], Path(directory))
