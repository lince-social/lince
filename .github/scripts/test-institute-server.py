import http.client
import json
import os
from pathlib import Path
import secrets
import signal
import socket
import subprocess
import sys
import tempfile
import time


def check(executable, root):
    host = "institute.lince.social"
    origin = f"https://{host}"
    env = os.environ.copy()
    env["HOME"] = str(root)
    for key in ("XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME", "XDG_RUNTIME_DIR"):
        folder = root / key
        folder.mkdir(mode=0o700)
        env[key] = str(folder)
    for key in ("LINCE_DATA_DIR", "LINCE_INTERFACE_DATA", "LINCE_SOCIAL_CONFIG"):
        env.pop(key, None)
    password = secrets.token_urlsafe(32)
    password_file = root / "initial-admin-password"
    password_file.write_text(password)
    password_file.chmod(0o600)
    with socket.socket() as reservation:
        reservation.bind(("127.0.0.1", 0))
        address, port = reservation.getsockname()

    def request(path, status, headers, body=None):
        connection = http.client.HTTPConnection(address, port, timeout=10)
        try:
            connection.request("GET" if body is None else "POST", path, body, headers)
            response = connection.getresponse()
            data = response.read()
            if response.status != status:
                raise RuntimeError(f"{path} returned {response.status}, expected {status}")
            return json.loads(data) if status == 200 else None, response.getheader("Set-Cookie")
        finally:
            connection.close()

    server = subprocess.Popen([
        executable, "--directory", root / "data", "--listen-addr", f"{address}:{port}",
        "--peer-port", "0", "--server", "--facade", "--facade-origin", origin,
        "--initial-admin-password-file", password_file,
    ], cwd=root, env=env, stdin=subprocess.DEVNULL)
    try:
        proxy = {"Host": host, "X-Forwarded-Proto": "https"}
        deadline = time.monotonic() + 60
        while server.poll() is None:
            try:
                session, _ = request("/session", 200, proxy)
                assert session["ready"] is False
                break
            except ConnectionRefusedError:
                if time.monotonic() >= deadline:
                    raise TimeoutError("The institute server did not open the HTTP listener")
                time.sleep(0.2)
        else:
            raise RuntimeError(f"The institute server exited with {server.returncode}")
        source, _ = request("/source", 200, proxy)
        assert source["source"] == subprocess.check_output([executable, "--source"], env=env, text=True).strip()
        assert source["license"] == "AGPL-3.0-only"
        request("/session", 403, {"Host": host})
        headers = {**proxy, "Origin": origin, "Content-Type": "application/json"}
        credentials = json.dumps({"username": "user", "password": password})
        request("/login", 403, {**headers, "Origin": "https://other.example"}, credentials)
        login, cookie = request("/login", 200, headers, credentials)
        assert login["ready"] and cookie.startswith("__Host-lince_facade=") and "; Secure" in cookie
        session, _ = request("/session", 200, {**proxy, "Cookie": cookie.split(";", 1)[0]})
        assert session["ready"] is True
    finally:
        if server.poll() is None:
            server.send_signal(signal.SIGINT)
            try:
                server.wait(timeout=15)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait()
                raise
    if server.returncode:
        raise RuntimeError(f"The institute server exited with {server.returncode}")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as scratch:
        check(Path(sys.argv[1]).resolve(), Path(scratch))
    print("Institute server login and proxy checks passed")
