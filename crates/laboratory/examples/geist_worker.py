"""A deterministic Geist v2 scalar or dense linear calculator.

Save a fixed Command that runs this file with Python. No arguments reads one
JSON frame on stdin and writes one result. --listen PATH serves a private
local socket, and --client PATH forwards a stdin request to the same service.
Pass --linear PATH to the calculator to load {"weights":[[...]],"bias":[...]}.
Column order and row order are lexically sorted input and output keys. The
optional --stats PATH contains counters only and never any customer values.
Pipe and socket byte counts identify actual transfers at each boundary. Socket
counts include the four-byte length prefix. Frame assembly counts just the
explicit copy into the outgoing contiguous buffer, excluding codec internals.
A listener without --linear also accepts the granted media-v1 profile.
It copies or mirrors RGBA, stamps the reference image, halves the stereo
signal and reports the peak and ordinal. No input data is saved.
"""
import time
STARTED = time.monotonic_ns()

import argparse
import json
import math
import os
import socket
import struct
import sys
from pathlib import Path

VERSION = 2
MAX = 8 << 20
COUNTERS = dict(process_launches=1, connections=0, calls=0, model_loads=0,
                input_bytes=0, output_bytes=0, inference_ns=0, failures=0,
                conversion_ns=0, startup_ns=0, stdin_bytes=0, stdout_bytes=0,
                socket_read_bytes=0, socket_write_bytes=0, frame_assembly_copy_bytes=0)


def require(test):
    if not test:
        raise ValueError("invalid worker request")


def fields(pairs):
    values = dict(pairs)
    require(len(values) == len(pairs))
    return values


def decode(blob):
    require(0 < len(blob) <= MAX)
    return json.loads(blob.decode(), object_pairs_hook=fields,
                      parse_constant=lambda _: require(False))


def encode(value):
    return json.dumps(value, separators=(",", ":"), allow_nan=False).encode()


def exact(stream, n):
    buf = bytearray(n)
    view = memoryview(buf)
    while view:
        got = stream.recv_into(view)
        if not got:
            raise EOFError
        view = view[got:]
    return buf


def read_frame(stream, limit):
    size, = struct.unpack(">I", exact(stream, 4))
    require(0 < size <= limit)
    encoded = exact(stream, size)
    COUNTERS["input_bytes"] += size
    COUNTERS["socket_read_bytes"] += 4 + size
    return decode(encoded)


def send_frame(stream, message, limit):
    raw = encode(message)
    require(len(raw) <= limit)
    frame = struct.pack(">I", len(raw)) + raw
    stream.sendall(frame)
    COUNTERS["output_bytes"] += len(raw)
    COUNTERS["socket_write_bytes"] += len(frame)
    COUNTERS["frame_assembly_copy_bytes"] += len(frame)


def scalar(x):
    require(type(x) in (float, int) and math.isfinite(x))
    return x


def load_model(path):
    if path is None:
        return None
    with path.open("rb") as source:
        model = decode(source.read(MAX + 1))
    rows, bias = model["weights"], model["bias"]
    require(0 < len(rows) == len(bias) <= 256)
    require(0 < len(rows[0]) <= 256)
    for row, offset in zip(rows, bias):
        require(len(row) == len(rows[0]))
        scalar(offset)
        for coefficient in row:
            scalar(coefficient)
    COUNTERS["model_loads"] += 1
    return rows, bias


def apply(request, model):
    require(request["op"] == "infer" and request["version"] == VERSION)
    require(request["remaining_ms"] > 0)
    require(request["ticket"] and request["schema"])
    convert = time.monotonic_ns()
    inputs = request["inputs"]
    outputs = sorted(request["outputs"])
    require(0 < len(inputs) <= 256 and 0 < len(outputs) <= 256)
    x = [scalar(inputs[k]) for k in sorted(inputs)]
    start = time.monotonic_ns()
    COUNTERS["conversion_ns"] += start - convert
    if model is None:
        result = x
    else:
        rows, bias = model
        require(len(rows[0]) == len(x))
        result = [scalar(offset + sum(a * b for a, b in zip(row, x)))
                  for row, offset in zip(rows, bias)]
    COUNTERS["inference_ns"] += time.monotonic_ns() - start
    require(len(outputs) == len(result))
    COUNTERS["calls"] += 1
    response = {k: request[k] for k in ("version", "schema", "revision", "session", "ticket")
                if k in request}
    response.update(outputs=dict(zip(outputs, result)), cost_microusd=0)
    return response


def publish(path):
    if path:
        tmp = path.with_name(path.name + "." + str(os.getpid()) + ".tmp")
        tmp.write_bytes(encode(COUNTERS))
        tmp.replace(path)


def media(stream, hello, stats):
    require(hello["version"] == VERSION and hello["requests"] == 1)
    require(hello["state"] == "explicit" and hello["cancel"] == "disconnect")
    require(hello["max_microusd"] == 0 and hello["max_header"] == 65536)
    layout = hello["layout"]
    require(layout["image"] == "rgba8-srgb" and layout["audio"] == "i16-le")
    require(layout["samples"] == 800 and layout["channels"] == 2 and layout["rate"] == 48000)
    w, h = layout["size"]
    pw, ph = layout["photo"]
    require(all(type(x) is int for x in (w, h, pw, ph)))
    require(0 < pw <= w <= 1920 and 0 < ph <= h <= 1080)
    require(layout["reply"] in ("reference", "percent") and 0 < layout["frames"] <= 36000)
    send_frame(stream, hello, 65536)
    base = {key: hello[key] for key in ("schema", "session")}
    config = read_frame(stream, 65536)
    require(config["op"] == "settings" and config["bytes"] == pw * ph * 4)
    require(all(config[k] == v for k, v in base.items()))
    require(config["instruction"] in ("copy", "mirror"))
    photo = exact(stream, config["bytes"])
    send_frame(stream, dict(base, op="ready"), 65536)
    last = -1
    while True:
        frame = read_frame(stream, 65536)
        require(frame["op"] == "process" and int(frame["remaining_ns"]) > 0)
        key = frame["key"]
        require(all(key[k] == v for k, v in base.items()))
        i = key["index"]
        require(last < i < layout["frames"] and key["interval"]["epoch"] == config["epoch"])
        require(int(key["first"]) == 800 * i and int(key["after"]) == 800 * (i + 1))
        pixels = exact(stream, w * h * 4)
        sound = exact(stream, 3200)
        COUNTERS["input_bytes"] += len(pixels) + len(sound)
        started = time.monotonic_ns()
        if config["instruction"] == "mirror":
            for row in range(h):
                part = memoryview(pixels)[row*w*4:(row+1)*w*4].cast("I")
                part[:] = memoryview(part[::-1].tobytes()).cast("I")
        for row in range(ph):
            start = row * w * 4
            pixels[start:start+pw*4] = photo[row*pw*4:(row+1)*pw*4]
        signed = struct.unpack("<1600h", sound)
        peak = min(1.0, max(map(abs, signed)) / 32767)
        result = struct.pack("<1600h", *(int(x / 2) for x in signed))
        if layout["reply"] == "reference":
            reply = dict(kind="frame", index=i, caption=str(i), score=peak)
        else:
            reply = dict(kind="percent", one_based=i+1, label=str(i), confidence_percent=peak*100)
        COUNTERS["inference_ns"] += time.monotonic_ns() - started
        send_frame(stream, dict(op="final", key=key, reply=reply), 65536)
        stream.sendall(pixels)
        stream.sendall(result)
        COUNTERS["output_bytes"] += len(pixels) + len(result)
        COUNTERS["calls"] += 1
        stats()
        last = i


def serve_one(stream, model, stats):
    stream.settimeout(45)
    first = read_frame(stream, MAX)
    if first["op"] == "hello" and first["codec"] == "media-v1":
        require(model is None)
        return media(stream, first, stats)
    if first["op"] == "hello":
        require(first["version"] == VERSION and first["codec"] == "json")
        require(first["state"] == "explicit" and first["cancel"] == "disconnect")
        require(first["requests"] == 1 and 4096 <= first["bytes"] <= MAX)
        limit = first["bytes"]
        send_frame(stream, first, 4096)
        while True:
            req = read_frame(stream, limit)
            require(all(req[k] == first[k] for k in ("session", "schema", "revision", "read_only", "max_microusd")))
            send_frame(stream, apply(req, model), limit)
            stats()
    else:
        send_frame(stream, apply(first, model), MAX)
        stats()


def main():
    p = argparse.ArgumentParser(description=__doc__)
    mode = p.add_mutually_exclusive_group()
    mode.add_argument("--listen")
    mode.add_argument("--client")
    p.add_argument("--linear", type=Path)
    p.add_argument("--stats", type=Path)
    args = p.parse_args()
    require(not (args.client and args.linear))
    model = load_model(args.linear)
    COUNTERS["startup_ns"] = time.monotonic_ns() - STARTED
    if args.listen:
        # A small selector-free worker. Each accepted connection has a bounded
        # idle timeout. This example uses one model and a fixed concurrency cap.
        import threading
        slots = threading.BoundedSemaphore(8)
        update = threading.Lock()

        def save():
            with update:
                publish(args.stats)

        def serve(conn):
            with conn:
                try:
                    serve_one(conn, model, save)
                except EOFError:
                    pass
                except (ValueError, TypeError, OSError, KeyError, OverflowError, RecursionError):
                    COUNTERS["failures"] += 1
                finally:
                    slots.release()
                    save()

        os.umask(0o077)
        with socket.socket(socket.AF_UNIX) as listener:
            listener.bind(args.listen)
            listener.listen(8)
            COUNTERS["startup_ns"] = time.monotonic_ns() - STARTED
            save()
            while True:
                conn, _ = listener.accept()
                if not slots.acquire(False):
                    conn.close()
                    continue
                COUNTERS["connections"] += 1
                threading.Thread(target=serve, args=(conn,), daemon=True).start()
    raw = sys.stdin.buffer.read(65537)
    require(len(raw) <= 65536)
    req = decode(raw)
    COUNTERS["stdin_bytes"] += len(raw)
    COUNTERS["input_bytes"] += len(raw)
    if args.client:
        with socket.socket(socket.AF_UNIX) as client:
            client.settimeout(min(300, req["remaining_ms"] / 1000))
            client.connect(args.client)
            COUNTERS["connections"] += 1
            send_frame(client, req, 65536)
            response = read_frame(client, 65536)
    else:
        response = apply(req, model)
    result = encode(response)
    require(len(result) <= 65536)
    COUNTERS["output_bytes"] += len(result)
    COUNTERS["stdout_bytes"] += len(result)
    if args.stats and sys.platform.startswith("linux"):
        # One-shot workers disappear before a supervisor can poll /proc.
        # Take the kernel high water mark after producing the output.
        import resource
        COUNTERS["worker_peak_rss_bytes"] = 1024 * resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
    publish(args.stats)
    sys.stdout.buffer.write(result)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, TypeError, OSError, EOFError, KeyError, OverflowError, RecursionError):
        sys.exit("Invalid request, unavailable calculator or expired connection")

