"""An opt-in local teacher, controller and trainer for Geist.

Start this process yourself with a fresh socket in a private directory.

    python3 crates/laboratory/examples/geist_service.py "$XDG_RUNTIME_DIR/geist.sock" --gain=-0.5

Open Laboratory → Geist → Model tools or Use selection. Enter the absolute
path in External trainer or model socket. Preview external sends one example.
Keep external mapping saves its reviewed contract without local weights.
Enter the socket again at the owning feature to review and run it live.

Teach from this proposal adds a single reviewed label. Demonstrate externally
records a simulated episode. Label externally supplies labels for existing
inputs. Train externally fits a local candidate from the training partition.

A decision or prediction
scales each observed coordinate by gain, cycling inputs for additional outputs.
Replace policy() with your own model. Fit trains a separate dense policy on the
supplied training partition using Python's standard library. Lince receives
weights to review. Fitting never changes the running teacher.

The resumable Provider method sends Describe on each connection and checks
the provider revision before sending Train. One request fits one epoch.
The JSON continuation is private optimizer state for deterministic SGD.
No script or native code is deserialized. Changing the provider or its
shuffle algorithm requires a new revision and a new approval.
"""

import argparse
import math
import json
import os
import random
import select
import socket
import socketserver
import struct
import threading
from pathlib import Path


LIMIT = 32 << 20
PROVIDER = {
    "id": "geist.example.python",
    "revision": "1",
    "checkpoint_format": "dense-sgd-json-1",
    "max_rows": 262144,
}


def policy(inputs, outputs, gain):
    if not 1 <= len(inputs) <= 4096 or not 1 <= outputs <= 4096:
        raise ValueError("Invalid policy dimensions")
    return [gain * inputs[i % len(inputs)] for i in range(outputs)]


def fit(rows, config, client, epoch=None, prior=None):
    """Train a bounded tanh MLP. Use a dedicated framework for larger jobs."""
    n = len(rows[0]["input"])
    m = len(rows[0]["target"])
    widths = [n, *config["hidden"], m]
    epochs = config["epochs"] if epoch is None else 1
    batch = config["batch"]
    lr = config["learning_rate"]
    masks = config["masks"]
    loss = config["loss"]
    if not 2 <= len(widths) <= 17 or any(not 1 <= w <= 4096 for w in widths):
        raise ValueError("Invalid network dimensions")
    if not (1 <= epochs <= 4096 and 1 <= batch <= 4096 and 0 < lr <= 1):
        raise ValueError("Invalid training settings")
    if loss not in ("Mse", "CrossEntropy"):
        raise ValueError("Expected Mse or CrossEntropy")
    layers = list(zip(widths, widths[1:]))
    size = sum((a + 1) * b for a, b in layers)
    if size > 131072 or size * epochs * len(rows) > 20000000:
        raise ValueError("Choose fewer examples, epochs or neurons for this Python demo")
    rng = random.Random(config["seed"])
    weights = []
    biases = []
    for a, b in layers:
        bound = math.sqrt(6.0 / (a + b))
        weights.append([rng.uniform(-bound, bound) for _ in range(a * b)])
        biases.append([0.0] * b)
    if prior is not None:
        if prior["widths"] != widths:
            raise ValueError("Checkpoint architecture changed")
        for name, layers_in in (("weights", weights), ("biases", biases)):
            saved = prior[name]
            if len(saved) != len(layers_in) or any(
                len(got) != len(expected) or not all(math.isfinite(v) for v in got)
                for got, expected in zip(saved, layers_in)
            ):
                raise ValueError("Invalid checkpoint weights")
            layers_in[:] = saved
    if epoch is not None:
        rng = random.Random(f"{config['seed']}:{epoch}")
    order = list(range(len(rows)))
    for _ in range(epochs):
        rng.shuffle(order)
        for start in range(0, len(rows), batch):
            # A closed stream signals cancellation between optimizer steps.
            if select.select([client], [], [], 0)[0] and not client.recv(1, socket.MSG_PEEK):
                raise ConnectionAbortedError
            group = order[start:start + batch]
            dw = [[0.0] * len(w) for w in weights]
            db = [[0.0] * len(b) for b in biases]
            for index in group:
                row = rows[index]
                values = [row["input"]]
                for layer, (a, b) in enumerate(layers):
                    w = weights[layer]
                    x = values[-1]
                    y = [biases[layer][j] + sum(x[k] * w[a * j + k] for k in range(a))
                         for j in range(b)]
                    values.append([math.tanh(v) for v in y] if layer + 1 < len(layers) else y)
                target = row["target"]
                output = values[-1]
                if loss == "CrossEntropy":
                    mask = masks[index] if masks else [True] * m
                    top = max(v for v, ok in zip(output, mask) if ok)
                    exps = [math.exp(v - top) if ok else 0.0 for v, ok in zip(output, mask)]
                    total = sum(exps)
                    delta = [p / total - t for p, t in zip(exps, target)]
                else:
                    delta = [2.0 * (y - t) / m for y, t in zip(output, target)]
                for layer in reversed(range(len(layers))):
                    a, b = layers[layer]
                    x = values[layer]
                    previous = [0.0] * a
                    for j in range(b):
                        db[layer][j] += delta[j]
                        for k in range(a):
                            dw[layer][j * a + k] += x[k] * delta[j]
                            previous[k] += delta[j] * weights[layer][j * a + k]
                    if layer:
                        delta = [d * (1 - v * v) for d, v in zip(previous, x)]
            for params, gradients in ((weights, dw), (biases, db)):
                for p, g in zip(params, gradients):
                    for i, grad in enumerate(g):
                        p[i] -= lr * grad / len(group)
    return {"Weights": {"widths": widths, "weights": weights, "biases": biases}}


def handle(message, gain, client):
    if set(message) == {"Describe"}:
        return {"Description": PROVIDER}
    if set(message) == {"Train"}:
        req = message["Train"]
        epoch, task, token = req["epoch"], req["task"], req["continuation"]
        if req["provider"] != PROVIDER or not 1 <= epoch <= req["config"]["epochs"]:
            raise ValueError("Request incompatible with this trainer")
        if len(req["rows"]) > PROVIDER["max_rows"]:
            raise ValueError("Too many examples")
        if (token is None) != (epoch == 1):
            raise ValueError("Missing or unexpected checkpoint")
        previous = None
        if token is not None:
            if len(token) > 8 << 20:
                raise ValueError("Oversized checkpoint")
            previous = json.loads(token)
            if previous["epoch"] != epoch - 1 or previous["task"] != task:
                raise ValueError("Checkpoint belongs to another training block")
        state = fit(req["rows"], req["config"], client, epoch, previous)["Weights"]
        state.update(task=task, epoch=epoch)
        continuation = json.dumps(state, separators=(",", ":"), allow_nan=False)
        if len(continuation) > 8 << 20:
            raise ValueError("Checkpoint exceeds the continuation limit")
        return {"Training": {**state, "provider": PROVIDER, "continuation": continuation}}
    if set(message) == {"Decide"}:
        req = message["Decide"]
        output = policy(req["input"], req["outputs"], gain)
        return {"Decision": {"ticket": req["ticket"], "action": {"Values": output}}}
    if set(message) == {"Predict"}:
        req = message["Predict"]
        if len(req["rows"]) * req["outputs"] > 4 << 20:
            raise ValueError("Too many predictions")
        return {"Predictions": [policy(r["input"], req["outputs"], gain) for r in req["rows"]]}
    if set(message) == {"Fit"}:
        req = message["Fit"]
        return fit(req["rows"], req["config"], client)
    raise ValueError("Unknown request")


class Handler(socketserver.StreamRequestHandler):
    def handle(self):
        self.connection.settimeout(600)
        while True:
            header = self.rfile.read(4)
            if len(header) != 4:
                return
            n, = struct.unpack(">I", header)
            if not 1 <= n <= LIMIT:
                return
            raw = self.rfile.read(n)
            if len(raw) != n:
                return
            request = json.loads(raw)
            if request["version"] != 1 or len(request["nonce"]) != 32:
                return
            response = {"version": 1, "nonce": request["nonce"]}
            try:
                response["message"] = handle(request["message"], self.server.gain, self.connection)
                data = json.dumps(response, separators=(",", ":"), allow_nan=False).encode()
                if len(data) > LIMIT:
                    raise ValueError("Reply exceeds the frame limit")
            except (ArithmeticError, IndexError, KeyError, TypeError, ValueError) as error:
                response["message"] = {"Error": str(error)[:256]}
                data = json.dumps(response).encode()
            self.wfile.write(struct.pack(">I", len(data)) + data)


class Server(socketserver.ThreadingMixIn, socketserver.UnixStreamServer):
    daemon_threads = True
    slots = threading.BoundedSemaphore(8)

    def process_request(self, request, address):
        if self.slots.acquire(blocking=False):
            super().process_request(request, address)
        else:
            self.shutdown_request(request)

    def process_request_thread(self, request, address):
        try:
            super().process_request_thread(request, address)
        finally:
            self.slots.release()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("socket", type=Path)
    parser.add_argument("--gain", type=float, default=-0.5)
    args = parser.parse_args()
    if not args.socket.is_absolute() or not math.isfinite(args.gain):
        parser.error("Expected an absolute socket path and finite gain")
    os.umask(0o177)
    with Server(str(args.socket), Handler) as server:
        identity = args.socket.lstat()
        server.gain = args.gain
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass
        finally:
            if args.socket.exists() and os.path.samestat(identity, args.socket.lstat()):
                args.socket.unlink()


if __name__ == "__main__":
    main()
