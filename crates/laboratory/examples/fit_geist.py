#!/usr/bin/env python3
"""Fit a two-reading policy with Python alone and export inert ONNX.

Run without arguments for an independent difference-policy example. For
custom data pass --stdin with JSON rows [angle_rad, rate_rad_s, score].
Positive scores prefer negative torque. --tanh bounds confidence. The
default output is the worker's Import argument. --onnx emits raw bytes,
and --linear emits a policy for geist_worker.py using the same port order.
"""

import argparse
import json
import math
import struct
import sys


def fit(rows):
    """Three-variable least squares via pivoted Gaussian elimination."""
    if not isinstance(rows, list) or not 3 <= len(rows) <= 16384:
        raise ValueError("Provide 3 to 16384 independent observations")
    matrix = [[0.0] * 4 for _ in range(3)]
    for row in rows:
        if (not isinstance(row, list) or len(row) != 3 or
                not all(type(x) in (float, int) and -1e5 <= x <= 1e5 for x in row)):
            raise ValueError("Each row must contain three bounded real numbers")
        x, y, score = row
        v = (x, y, 1, score)
        for i in range(3):
            for j in range(4):
                matrix[i][j] += v[i] * v[j]
    for i in range(3):
        pivot = max(range(i, 3), key=lambda j: abs(matrix[j][i]))
        matrix[i], matrix[pivot] = matrix[pivot], matrix[i]
        scale = matrix[i][i]
        if abs(scale) < 1e-9:
            raise ValueError("Vary the two readings independently")
        matrix[i] = [x / scale for x in matrix[i]]
        for j in range(3):
            if j != i:
                m = matrix[j][i]
                matrix[j] = [a - m * b for a, b in zip(matrix[j], matrix[i])]
    return tuple(f32(row[3]) for row in matrix)


def f32(number):
    value = struct.unpack("<f", struct.pack("<f", number))[0]
    if not math.isfinite(value):
        raise ValueError("Coefficient exceeds the f32 range")
    return value


# The producer uses the public ONNX protobuf field numbers, without any
# runtime or generated bindings from the consumer under test.
def varint(number):
    out = bytearray()
    while number >= 128:
        out.append(128 | (number & 127))
        number >>= 7
    out.append(number)
    return bytes(out)


def field(number, value):
    if isinstance(value, int):
        return varint(number << 3) + varint(value)
    if isinstance(value, str):
        value = value.encode("utf-8")
    return varint((number << 3) | 2) + varint(len(value)) + value


def port(name, width):
    shape = field(1, field(1, 1)) + field(1, field(1, width))
    tensor = field(1, 1) + field(2, shape)
    return field(1, name) + field(2, field(1, tensor))


def constant(name, dimensions, values):
    dims = b"".join(field(1, n) for n in dimensions)
    packed = struct.pack("<" + "f" * len(values), *values)
    return dims + field(2, 1) + field(8, name) + field(9, packed)


def node(operation, inputs, output):
    args = b"".join(field(1, name) for name in inputs)
    return field(1, args + field(2, output) + field(3, operation.lower()) + field(4, operation))


def model(a, b, c, bounded):
    graph = node("MatMul", ["hinge", "weights"], "projection")
    graph += node("Add", ["projection", "bias"], "scores" if bounded else "logits")
    if bounded:
        graph += node("Tanh", ["scores"], "logits")
    graph += field(2, "independent fitted policy")
    graph += field(5, constant("weights", [2, 3], [0, a, -a, 0, b, -b]))
    graph += field(5, constant("bias", [3], [0, c, -c]))
    graph += field(11, port("hinge", 2)) + field(12, port("logits", 3))
    return (field(1, 8) + field(2, "Python least squares") + field(5, 1) +
            field(7, graph) + field(8, field(2, 13)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stdin", action="store_true")
    parser.add_argument("--tanh", action="store_true")
    kind = parser.add_mutually_exclusive_group()
    kind.add_argument("--onnx", action="store_true")
    kind.add_argument("--linear", action="store_true")
    args = parser.parse_args()
    if args.linear and args.tanh:
        parser.error("The plain linear provider has no tanh layer")
    rows = [[x, y, x - y] for x in (-2, 2) for y in (-3, 3)]
    if args.stdin:
        data = sys.stdin.buffer.read(1048577)
        if len(data) > 1048576:
            raise ValueError("At most 1 MiB of demonstrations")
        rows = json.loads(data)
    a, b, c = fit(rows)
    if args.linear:
        print(json.dumps({"weights": [[0, 0], [a, b], [-a, -b]], "bias": [0, c, -c]}))
        return
    payload = model(a, b, c, args.tanh)
    if args.onnx:
        sys.stdout.buffer.write(payload)
        return
    examples = []
    for x, y in [(1, 0), (0, 1), (1, 1)]:
        score = f32(f32(f32(x * a) + f32(y * b)) + c)
        if args.tanh:
            score = f32(math.tanh(score))
        examples.append({"input": [x, y], "output": [0, score, -score]})
    print(json.dumps({"Onnx": {"bytes": list(payload), "examples": examples}}, allow_nan=False))


if __name__ == "__main__":
    main()
