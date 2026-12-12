"""Exercise the downloaded Linux application using two local pseudoterminals."""

import json
import os
from pathlib import Path
import pty
import select
import struct
import subprocess
import sys
from tempfile import TemporaryDirectory
import tty


def varint(value):
    data = bytearray()
    while value > 127:
        data.append((value & 127) | 128)
        value >>= 7
    data.append(value)
    return bytes(data)


def message(key, body):
    return bytes([key]) + varint(len(body)) + body


def read_exact(fd, size):
    data = bytearray()
    while len(data) < size:
        if not select.select([fd], [], [], 4)[0]:
            raise TimeoutError("Missing serial frame")
        part = os.read(fd, size - len(data))
        assert part, "Radio closed before response"
        data.extend(part)
    return bytes(data)


def read_frame(fd):
    header = read_exact(fd, 4)
    assert header[:2] == b"\x94\xc3", header
    size = int.from_bytes(header[2:], "big")
    assert 0 < size <= 512
    return read_exact(fd, size)


def write_frame(fd, data):
    os.write(fd, b"\x94\xc3" + struct.pack(">H", len(data)) + data)


def configure(fd, node):
    request = read_frame(fd)
    assert request[0] == 0x18, "expected ToRadio.want_config_id"
    os.write(fd, b"debug output\r\n\x94\xc3\x03\x00")
    write_frame(fd, message(0x1a, b"\x08" + varint(node)))
    write_frame(fd, b"\x38" + request[1:])


def relay(outgoing, incoming, sender, destination, note=False):
    data = read_frame(outgoing)
    assert data[0] == 0x0a, "expected ToRadio.packet"
    # The prost encoder puts the destination first. No sender is set by a client.
    start = 3 if data[1] & 128 else 2
    packet = data[start:]
    assert data == message(0x0a, packet)
    assert packet.startswith(b"\x15" + struct.pack("<I", destination))
    assert b"\x08\x80\x02\x12" in packet, "expected PRIVATE_APP"
    assert b"Meet at the library" not in packet
    payload = b"\x0d" + struct.pack("<I", sender) + packet
    if note:
        changed = bytearray(payload)
        changed[changed.index(b"LR\x01") + 24] ^= 1
        write_frame(incoming, message(0x12, changed))
    write_frame(incoming, message(0x12, payload))
    if note:
        write_frame(incoming, message(0x12, payload))


def check(binary, root):
    prefix = [binary] if binary.name == "lince-radio" else [binary, "radio"]
    env = os.environ.copy()
    env.pop("LINCE_DATA_DIR", None)
    env.pop("LINCE_INTERFACE_DATA", None)
    env["HOME"] = str(root)
    for suffix in ["DATA_HOME", "STATE_HOME", "CACHE_HOME", "CONFIG_HOME", "RUNTIME_DIR"]:
        path = root / suffix
        path.mkdir(mode=0o700)
        env["XDG_" + suffix] = str(path)
    dirs = [root / "left", root / "right"]
    for i, directory in enumerate(dirs, start=1):
        (directory / "keys").mkdir(parents=True, mode=0o700)
        (directory / "keys/organ-ed25519-v1.key").write_bytes(bytes([i]) * 32)

    def invoke(i, *args, body=None, expected=True):
        result = subprocess.run(
            [*prefix, "--data", dirs[i], *args],
            env=env, input=body, text=True, capture_output=True, timeout=10,
        )
        assert (result.returncode == 0) == expected, result.stderr
        return result.stdout.strip()

    a, b = 0xa1234567, 0xb1234567
    a_card, b_card = (invoke(i, "identity") for i in range(2))
    invoke(0, "pair", "b", "!ffffffff", b_card, expected=False)
    invoke(0, "pair", "b", f"!{b:08x}", b_card)
    invoke(1, "pair", "a", f"!{a:08x}", a_card)
    invoke(0, "send", "b", body="x" * 141, expected=False)
    text = "Meet at the library " + "é" * 60
    assert len(text.encode()) == 140
    note = invoke(0, "send", "b", body=text)
    invoke(0, "sync", root / "missing", "1", expected=False)
    assert json.loads(invoke(0, "status"))["pending"][0]["id"] == note

    pairs = [pty.openpty(), pty.openpty()]
    processes = []
    try:
        for i, (_, slave) in enumerate(pairs):
            tty.setraw(slave)
            processes.append(subprocess.Popen(
                [*prefix, "--data", dirs[i], "sync", os.ttyname(slave), "4"],
                env=env, stdout=subprocess.PIPE, text=True,
            ))
        left, right = (master for master, _ in pairs)
        configure(right, b)
        configure(left, a)
        relay(left, right, a, b, note=True)
        relay(right, left, b, a)
        for process in processes:
            out, _ = process.communicate(timeout=8)
            assert process.returncode == 0, out
    finally:
        for process in processes:
            if process.poll() is None:
                process.kill()
                process.wait()
        for pair in pairs:
            for fd in pair:
                os.close(fd)

    inbox = json.loads(invoke(1, "inbox"))
    assert len(inbox) == 1 and inbox[0]["id"] == note and inbox[0]["text"] == text
    status = json.loads(invoke(0, "status"))
    assert not status["pending"] and status["delivered"][0]["id"] == note
    invoke(0, "forget", "b")
    invoke(0, "send", "b", body="no longer paired", expected=False)
    print("Two simulated radios passed pairing, disconnect, maximum-size note, tamper, replay, receipt and revocation checks")


if __name__ == "__main__":
    with TemporaryDirectory(prefix="lince-radio-") as tmp:
        check(Path(sys.argv[1]).absolute(), Path(tmp))
