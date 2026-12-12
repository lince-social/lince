"""Exercise the actual servers inside two temporary network namespaces."""
import contextlib
import grp
import os
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile
import time

IP = "10.42.0.1"
HERE = Path(__file__).resolve()


def run(*args):
    subprocess.run(args, check=True, timeout=20)


def dns(name, qtype, tcp=False):
    query = struct.pack("!HHHHHH", 327, 256, 1, 0, 0, 0)
    for label in name.split("."):
        query += bytes([len(label)]) + label.encode()
    query += struct.pack("!BHH", 0, qtype, 1)
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM if tcp else socket.SOCK_DGRAM) as s:
        s.settimeout(3)
        s.connect((IP, 53))
        if tcp:
            s.sendall(struct.pack("!H", len(query)) + query)
            with s.makefile("rb") as stream:
                raw = stream.read(int.from_bytes(stream.read(2), "big"))
        else:
            s.send(query)
            raw = s.recv(4096)
    assert raw[:2] == query[:2] and raw[2] & 128
    return raw[3] & 15, raw


def client():
    # Give the UDP test socket a temporary source address to receive broadcast replies.
    mac = bytes.fromhex(subprocess.check_output(["ip", "-o", "link", "show", "client0"], text=True).split("link/ether ")[1].split()[0].replace(":", ""))
    transaction = os.urandom(4)
    header = struct.pack("!BBBB4sHH16x16s192x4s", 1, 1, 6, 0, transaction,
                         0, 32768, mac, bytes.fromhex("63825363"))
    run("ip", "addr", "add", "10.42.0.99/24", "dev", "client0")
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
        s.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1)
        s.setsockopt(socket.SOL_SOCKET, socket.SO_BINDTODEVICE, b"client0")
        s.bind(("", 68))
        s.settimeout(2)

        def exchange(kind, extra=b""):
            msg = header + bytes([53, 1, kind, 55, 4, 1, 3, 6, 15]) + extra + b"\xff"
            for _ in range(4):
                s.sendto(msg.ljust(300, b"\0"), ("255.255.255.255", 67))
                try:
                    packet = s.recv(4096)
                    break
                except TimeoutError:
                    continue
            else:
                raise AssertionError("No DHCP reply")
            assert packet[0] == 2 and packet[4:8] == transaction
            opts = {}
            pos = 240
            while pos < len(packet) and packet[pos] != 255:
                key = packet[pos]
                pos += 1
                if key:
                    length = packet[pos]
                    pos += 1
                    opts[key] = packet[pos:pos+length]
                    pos += length
            return packet[16:20], opts

        lease, offer = exchange(1)
        assert offer[53] == b"\x02" and 100 <= lease[-1] <= 199
        bound, ack = exchange(3, bytes([50, 4]) + lease + bytes([54, 4]) + offer[54])
        assert ack[53] == b"\x05" and lease == bound
        assert ack[6] == ack[3] == socket.inet_aton(IP) and ack[15] == b"home.arpa"
    addr = socket.inet_ntoa(lease)
    run("ip", "addr", "del", "10.42.0.99/24", "dev", "client0")
    run("ip", "address", "add", addr + "/24", "dev", "client0")

    for tcp in [False, True]:
        for name, ip in [("lince", IP), ("library", "10.42.0.2")]:
            status, packet = dns(name + ".home.arpa", 1, tcp)
            assert status == 0 and packet.endswith(socket.inet_aton(ip)), packet
    status, ptr = dns("2.0.42.10.in-addr.arpa", 12)
    assert status == 0 and b"library" in ptr
    assert dns("missing.home.arpa", 1)[0] == 3
    assert dns("outside.example", 1)[0] != 0
    print("Leased", addr, "and verified local UDP, TCP, PTR and negative DNS answers offline.")


@contextlib.contextmanager
def service(*args):
    with subprocess.Popen(args) as p:
        try:
            yield p
        finally:
            p.terminate()
            try:
                p.wait(timeout=3)
            except subprocess.TimeoutExpired:
                p.kill()


def test(binary, tools):
    if socket.if_nameindex() != [(1, "lo")]:
        raise RuntimeError("Run in an empty network namespace")
    run("ip", "link", "set", "lo", "up")
    with tempfile.TemporaryDirectory() as base, service("unshare", "--net", "sleep", "50") as peer:
        directory = Path(base) / "plan"
        prefix = [binary] if binary.name == "lince-lan" else [binary, "lan"]
        create = [*prefix, "create", directory, "--interface", "lan0", "--address", IP, "--host", "library=10.42.0.2"]
        run(*create)
        assert subprocess.run(create, capture_output=True).returncode != 0
        share = Path(base) / "share"
        run(*prefix, "create", share, "--interface", "lan0", "--address", IP, "--share-uplink", "192.168.1.1")
        run(tools/"hickory-dns", "-c", share/"hickory.toml", "-z", share, "--validate")
        assert "IPMasquerade=ipv4" in (share/"20-lince-lan.network").read_text()
        run("ip", "link", "add", "lan0", "type", "veth", "peer", "name", "client0")
        run("ip", "link", "set", "client0", "netns", str(peer.pid))
        run("ip", "addr", "add", IP + "/24", "dev", "lan0")
        run("ip", "link", "set", "lan0", "up")
        enter = ["nsenter", "-t", str(peer.pid), "-n"]
        run(*enter, "ip", "link", "set", "client0", "up")
        # A one-ID user namespace has no "nobody" UID. The packaged unit runs as
        # a non-root dynamic user. This override is confined to the throwaway test.
        upstream = Path(base) / "upstream"
        run(*prefix, "create", upstream, "--interface", "wan0", "--address", "192.168.1.1",
            "--domain", "provider.example", "--host", "public=192.168.1.10")
        mapping = Path("/proc/self/uid_map").read_text().split()
        if len(mapping) == 3 and mapping[-1] == "1":
            extra = "drop_privileges = false\n"
        else:
            group = grp.getgrgid(65534).gr_name
            extra = f'group = "{group}"\n'
        for folder in (directory, share, upstream):
            config = folder / "hickory.toml"
            config.write_text(extra + config.read_text())
        with service(tools/"hickory-dns", "-c", directory/"hickory.toml", "-z", directory), \
                service(tools/"dora", "-c", directory/"dora.yaml", "-d", directory/"leases.db",
                        "--external-api", "127.0.0.1:9928"):
            time.sleep(0.5)
            run(*enter, sys.executable, HERE, "client")

        # A second authority on an isolated address stands in for the upstream resolver.
        run("ip", "address", "add", "192.168.1.1/24", "dev", "lo")
        with service(tools/"hickory-dns", "-c", upstream/"hickory.toml", "-z", upstream), \
                service(tools/"hickory-dns", "-c", share/"hickory.toml", "-z", share):
            time.sleep(0.5)
            run(*enter, sys.executable, HERE, "forward")


if __name__ == "__main__":
    if sys.argv[1:] == ["client"]:
        client()
    elif sys.argv[1:] == ["forward"]:
        for name, expected in [("lince.home.arpa", IP), ("public.provider.example", "192.168.1.10")]:
            status, packet = dns(name, 1)
            assert status == 0 and packet.endswith(socket.inet_aton(expected)), packet
        print("Verified opt-in forwarding and priority for the local zone.")
    else:
        test(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
