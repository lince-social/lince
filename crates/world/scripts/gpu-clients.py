#!/usr/bin/env python3
"""The GPU's clients and clock, sampled passively while a measured run goes on (the 3D workstream's
diagnosis of H2's GPU spikes, DW-22).

Every PERIOD (default 1 ms) it reads, by CLOCK_MONOTONIC (the Stage's own clock for its frame
records):
- the clock the driver requests and the actual clock (i915 `gt_cur_freq_mhz`, `gt_act_freq_mhz`;
  xe `freq0/cur_freq`, `act_freq`) and the RC6 residency;
- every DRM client's render-engine time (`drm-engine-render` in `/proc/<pid>/fdinfo/<fd>`, the time
  its contexts ran on the engine), found by scanning `/proc` for open `/dev/dri` files at the start
  and every half second.

Nothing is written to any process or device: the files are only read (the owner's desktop programs
are never touched). One sweep of eight clients costs about 80 us; at 1 kHz, about 8 % of a core.

  gpu-clients.py <out.json> [--period-ms 1] [--seconds S]   (stops at S, or at SIGTERM / SIGINT)
"""
import glob
import json
import os
import re
import signal
import sys
import time

RX_ID = re.compile(rb'drm-client-id:\s+(\d+)')
RX_PDEV = re.compile(rb'drm-pdev:\s+(\S+)')
RX_RENDER = re.compile(rb'drm-engine-render:\s+(\d+)')


def card_files():
    """The requested clock, the actual clock and RC6 residency files of the first DRM card."""
    for card in sorted(glob.glob('/sys/class/drm/card[0-9]')):
        for req, act, rc6 in (('gt_cur_freq_mhz', 'gt_act_freq_mhz', 'gt/gt0/rc6_residency_ms'),
                              ('device/tile0/gt0/freq0/cur_freq', 'device/tile0/gt0/freq0/act_freq',
                               'device/tile0/gt0/gtidle/idle_residency_ms')):
            try:
                fds = [os.open(os.path.join(card, f), os.O_RDONLY) for f in (req, act)]
            except OSError:
                continue
            try:
                fds.append(os.open(os.path.join(card, rc6), os.O_RDONLY))
            except OSError:
                fds.append(None)
            return card, fds
    return None, [None, None, None]


def number(fd):
    if fd is None:
        return 0
    try:
        b = os.pread(fd, 32, 0)
    except OSError:
        return 0
    v = 0
    for c in b:
        if 48 <= c <= 57:
            v = v * 10 + c - 48
        else:
            break
    return v


class Clients:
    """DRM clients by (pdev, client id): one open fdinfo each, with the process that holds it."""

    def __init__(self):
        self.fds = {}
        self.info = {}

    def scan(self):
        for path in glob.glob('/proc/[0-9]*/fd/*'):
            try:
                if not os.readlink(path).startswith('/dev/dri/'):
                    continue
            except OSError:
                continue
            parts = path.split('/')
            pid, n = parts[2], parts[4]
            info = '/proc/%s/fdinfo/%s' % (pid, n)
            try:
                fd = os.open(info, os.O_RDONLY)
                b = os.pread(fd, 4096, 0)
            except OSError:
                continue
            m, p = RX_ID.search(b), RX_PDEV.search(b)
            if not m or not RX_RENDER.search(b):
                os.close(fd)
                continue
            key = '%s/%s' % (p.group(1).decode() if p else '-', m.group(1).decode())
            if key in self.fds:
                os.close(fd)
                continue
            try:
                comm = open('/proc/%s/comm' % pid).read().strip()
            except OSError:
                comm = '?'
            self.fds[key] = fd
            self.info[key] = {'pid': int(pid), 'comm': comm}

    def read(self):
        out = {}
        for key, fd in list(self.fds.items()):
            try:
                b = os.pread(fd, 4096, 0)
            except OSError:
                b = b''
            m = RX_RENDER.search(b)
            if m is None:
                # The process went (or closed the file): stop reading it.
                os.close(fd)
                del self.fds[key]
                continue
            out[key] = int(m.group(1))
        return out


def main():
    args = sys.argv[1:]
    if not args:
        sys.exit(__doc__)
    out = args[0]
    period = 1e-3
    seconds = None
    i = 1
    while i < len(args):
        if args[i] == '--period-ms':
            period = float(args[i + 1]) / 1e3
            i += 2
        elif args[i] == '--seconds':
            seconds = float(args[i + 1])
            i += 2
        else:
            sys.exit('unknown argument ' + args[i])
    stop = [False]

    def on_signal(*_):
        stop[0] = True

    signal.signal(signal.SIGTERM, on_signal)
    signal.signal(signal.SIGINT, on_signal)
    card, (req_fd, act_fd, rc6_fd) = card_files()
    clients = Clients()
    clients.scan()
    t_start = time.monotonic_ns()
    next_scan = t_start + 500_000_000
    t, req, act, rc6, render = [], [], [], [], {}
    k = 0
    while not stop[0]:
        now = time.monotonic_ns()
        if seconds is not None and now - t_start >= seconds * 1e9:
            break
        if now >= next_scan:
            clients.scan()
            next_scan = now + 500_000_000
        r = clients.read()
        t.append(now)
        req.append(number(req_fd))
        act.append(number(act_fd))
        rc6.append(number(rc6_fd))
        for key, v in r.items():
            col = render.get(key)
            if col is None:
                col = render[key] = [None] * k
            col.append(v)
        k += 1
        for col in render.values():
            if len(col) < k:
                col.append(None)
        # Sleep to the next tick of the period (never a busy loop).
        wake = t_start + int(k * period * 1e9)
        dt = (wake - time.monotonic_ns()) / 1e9
        if dt > 0:
            time.sleep(dt)
    json.dump({'card': card, 'period_ms': period * 1e3, 'clients': clients.info,
               'samples': {'t': t, 'req_mhz': req, 'act_mhz': act, 'rc6_ms': rc6, 'render_ns': render}},
              open(out, 'w'))


if __name__ == '__main__':
    main()
