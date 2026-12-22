"""Read one Fiote verification attempt as a numeric Karma Command."""

import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import sys
from tempfile import NamedTemporaryFile
from time import time


def publish(path, data):
    # A poll concurrent with publication sees either complete document.
    with NamedTemporaryFile("w", dir=path.parent, delete=False) as output:
        json.dump(data, output)
    os.replace(output.name, path)


@contextmanager
def recording(folder, attempt):
    path = folder / "fiote-status.json"
    data = dict(attempt=attempt, started_at=int(time()), finished_at=None, status="running")
    publish(path, data)
    errors = []
    completed = False
    try:
        yield errors
        completed = not errors
    finally:
        data.update(status="passed" if completed else "failed", finished_at=int(time()))
        publish(path, data)


def reading(path, attempt, max_age):
    try:
        data = json.loads(path.read_text())
        if not attempt or data["attempt"] != attempt:
            raise ValueError("different attempt")
        now = int(time())
        start, end = data["started_at"], data["finished_at"]
        if type(start) is not int or not 0 < start <= now:
            raise ValueError("invalid start time")
        if data["status"] == "running" and end is None and now - start <= max_age:
            return 0
        if type(end) is not int or not start <= end <= now or now - end > max_age:
            raise ValueError("missing, invalid or expired completion time")
        if data["status"] == "passed":
            return 1
        if data["status"] != "failed":
            raise ValueError("unknown status")
    except (KeyError, TypeError, OSError, ValueError) as error:
        print(f"Cannot verify {attempt} ({error})", file=sys.stderr)
    return -1


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    parser.add_argument("attempt")
    parser.add_argument("--max-age", required=True, type=int, help="Maximum age in seconds")
    args = parser.parse_args()
    print(reading(args.path, args.attempt, args.max_age))
