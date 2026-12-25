"""Wait for runner storage to settle before measuring durable edits."""
import argparse
from pathlib import Path
from time import monotonic_ns, sleep
from typing import NamedTuple


class Sample(NamedTuple):
    ns: int
    stalled_us: int
    avg10_pct: float
    writeback_kib: int


def snapshot():
    pressure = Path("/proc/pressure/io").read_text().splitlines()
    memory = Path("/proc/meminfo").read_text().splitlines()
    line, = (row for row in pressure if row.startswith("some "))
    fields = dict(field.split("=") for field in line.split()[1:])
    writeback, = (row for row in memory if row.startswith("Writeback:"))
    _, amount, unit = writeback.split()
    sample = Sample(monotonic_ns(), int(fields["total"]), float(fields["avg10"]), int(amount))
    if unit != "kB" or sample.writeback_kib < 0 or sample.stalled_us < 0 or not 0 <= sample.avg10_pct <= 100:
        raise ValueError("invalid kernel storage counters")
    return sample


def settled(seconds, read=snapshot, pause=sleep):
    # After artifact extraction we have seen three quiet seconds while the
    # kernel's ten-second pressure average was still over 50 percent.
    previous = read()
    quiet = 0
    for second in range(1, seconds + 1):
        pause(1)
        current = read()
        elapsed_ns = current.ns - previous.ns
        stalled_us = current.stalled_us - previous.stalled_us
        if elapsed_ns <= 0 or stalled_us < 0:
            raise ValueError("storage measurement moved backwards")
        stall_pct = 100 * stalled_us * 1000 / elapsed_ns
        idle = stall_pct < 1 and current.avg10_pct < 1 and current.writeback_kib == 0
        quiet = quiet + 1 if idle else 0
        print(f"before launch {second} s, I/O stall {stall_pct:.3f}%, "
              f"avg10 {current.avg10_pct:.2f}%, writeback {current.writeback_kib} KiB, quiet {quiet}/10")
        if quiet == 10:
            return True
        previous = current
    return False


def ready(mode, wait=settled):
    seconds = 120 if mode == "paired" else 30
    try:
        if wait(seconds):
            return True
        print(f"Storage did not settle within {seconds} seconds.")
    except (OSError, KeyError, ValueError) as error:
        print(f"Cannot verify storage pressure ({error}).")
    if mode == "paired":
        print("Paired comparison blocked before either version started.")
        return False
    print("Proceeding with the unpaired correctness run only.")
    return True


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=["paired", "diagnostic"])
    raise SystemExit(0 if ready(parser.parse_args().mode) else 75)
