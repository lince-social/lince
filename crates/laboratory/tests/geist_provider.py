"""Exercise the shipping example over its actual framed Unix socket."""

import json
import os
from pathlib import Path
import secrets
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time


def require(ok, detail):
    if not ok:
        raise AssertionError(detail)


def exchange(path, message):
    nonce = list(secrets.token_bytes(32))
    request = json.dumps(dict(version=1, nonce=nonce, message=message)).encode()
    with socket.socket(socket.AF_UNIX) as connection:
        connection.settimeout(10)
        connection.connect(str(path))
        connection.sendall(struct.pack(">I", len(request)) + request)
        with connection.makefile("rb") as stream:
            size, = struct.unpack(">I", stream.read(4))
            require(0 < size <= 32 << 20, size)
            response = json.loads(stream.read(size))
    require(response["nonce"] == nonce and response["version"] == 1, response)
    return response["message"]


def serve(run, env=None):
    # Linux sockaddr_un has a 108-byte limit even when the checkout is deep.
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="geist-provider-") as tmp:
        path = Path(tmp) / "s"
        script = Path(__file__).resolve().parents[1] / "examples" / "geist_service.py"
        with subprocess.Popen([sys.executable, "-IB", script, path], env=env) as process:
            try:
                end = time.monotonic() + 10
                while not path.exists() and process.poll() is None and time.monotonic() < end:
                    time.sleep(0.01)
                require(process.poll() is None and path.is_socket(), "Example failed to start")
                require(path.stat().st_mode & 0o077 == 0, "Socket is not private")
                run(path)
            finally:
                if process.poll() is None:
                    process.send_signal(signal.SIGINT)
                    try:
                        process.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        raise
            require(process.returncode == 0, process.returncode)


def exercise(path):
    provider = exchange(path, {"Describe": {}})["Description"]
    rows = [dict(episode=i, input=[i / 10], target=[i / 20]) for i in range(8)]
    predictions = exchange(path, {"Predict": dict(rows=rows, outputs=1)})
    require(predictions["Predictions"] == [[-r["target"][0]] for r in rows], predictions)
    decision = exchange(path, {"Decide": dict(ticket="fresh", input=[2.0], outputs=1)})
    require(decision == {"Decision": {"ticket": "fresh", "action": {"Values": [-1.0]}}}, decision)
    config = dict(hidden=[4], epochs=2, batch=2, learning_rate=0.01, loss="Mse", masks=[], seed=42)
    task = list(os.urandom(32))
    request = dict(provider=provider, epoch=1, rows=rows, config=config, task=task, continuation=None)
    first = exchange(path, {"Train": request})["Training"]
    require(first["epoch"] == 1 and first["task"] == task, first)
    request.update(epoch=2, continuation=first["continuation"])
    second = exchange(path, {"Train": request})["Training"]
    require(second["epoch"] == 2 and second["weights"] != first["weights"], second)
    require(exchange(path, {"Train": request})["Training"] == second, "Nondeterministic resume")
    request["task"] = list(os.urandom(32))
    require("Error" in exchange(path, {"Train": request}), "Accepted a foreign checkpoint")
    require("Error" in exchange(path, {"Unknown": {}}), "Accepted an unknown operation")
    print("Provider passed prediction, control, continuation, retry and invalid request checks")


if __name__ == "__main__":
    serve(exercise)
