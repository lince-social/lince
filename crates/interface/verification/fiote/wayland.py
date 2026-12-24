#!/usr/bin/env python3
"""Drive a windowed Lince with real Wayland input on a disposable, headless seat."""

import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import tempfile
import time
from urllib.parse import parse_qs, urlencode, urlsplit


def wait_for(description, check, timeout=12):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        result = check()
        if result:
            return result
        time.sleep(0.12)
    raise RuntimeError(f"Timed out waiting for {description}")


def decline_sign_in(link):
    """Exercise the real local callback without logging into an account."""
    url = urlsplit(link.decode())
    fields = parse_qs(url.query)
    callback = urlsplit(fields["redirect_uri"][0])
    if (url.hostname != "auth.openai.com" or callback.scheme != "http"
            or callback.hostname != "127.0.0.1" or not callback.port
            or callback.path != "/auth/callback"):
        raise RuntimeError("Unexpected sign-in destination")
    query = urlencode({"error": "access_denied", "state": fields["state"][0]})
    connection = http.client.HTTPConnection("127.0.0.1", callback.port, timeout=5)
    try:
        connection.request("GET", f"{callback.path}?{query}")
        if connection.getresponse().status != 200:
            raise RuntimeError("The local sign-in callback rejected the decline")
    finally:
        connection.close()


def exercise(binary, pointer, root, chromium):
    # No inherited connection to a real display, clipboard, portal or Lince.
    env = os.environ.copy()
    for key in ("WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY", "SWAYSOCK", "NIRI_SOCKET",
                "XAUTHORITY", "LINCE_DATA_DIR", "LINCE_INTERFACE_DATA", "LINCE_TEST_AGENT_BIN",
                "LINCE_PARK_UWSM"):
        env.pop(key, None)
    env.update(HOME=str(root), XDG_RUNTIME_DIR=str(root / "run"), XDG_SESSION_TYPE="wayland",
               XDG_CURRENT_DESKTOP="sway", TMPDIR=str(root / "tmp"),
               DBUS_SESSION_BUS_ADDRESS=f"unix:path={root}/no-bus")
    for name in ("CONFIG", "CACHE", "STATE", "DATA"):
        env[f"XDG_{name}_HOME"] = str(root / name.lower())
    for name in ("run", "tmp", "config", "cache", "state", "data", "cell", "bin"):
        (root / name).mkdir(mode=0o700)

    # Exercise the fallback opener. Keep only a digest, never the private URL.
    handler = root / "bin/browser"
    handler.write_text(r"""#!/bin/sh
case "$1" in
    https://auth.openai.com/*) printf %s "$1" | sha256sum >> "$XDG_RUNTIME_DIR/opened" ;;
    *) exit 1 ;;
esac
if [ "$FIOTE_TEST_CHROMIUM" = 1 ]; then
    unset XDG_DATA_DIRS XDG_CONFIG_DIRS BROWSER
    exec chromium --ozone-platform=wayland --disable-gpu --no-first-run --incognito \
        --no-default-browser-check --password-store=basic --disable-background-networking \
        --disable-sync --disable-extensions --disable-component-update --disable-default-apps \
        --host-resolver-rules="MAP * ~NOTFOUND" --proxy-server=http://127.0.0.1:9 \
        --user-data-dir="$HOME/chromium" "$1"
fi
""")
    handler.chmod(0o700)
    env.update(PATH=f"{root}/bin:{env['PATH']}", BROWSER=str(handler),
               FIOTE_TEST_CHROMIUM="1" if chromium else "0")
    if chromium:
        # Let the real xdg-open resolve BROWSER without consulting installed handlers.
        env.update(XDG_CURRENT_DESKTOP="generic", XDG_DATA_DIRS=str(root / "data"),
                   XDG_CONFIG_DIRS=str(root / "config"))
    else:
        (root / "bin/xdg-open").symlink_to(handler)
    (root / "bin/gio").symlink_to(handler)
    config = root / "sway.conf"
    config.write_text("""xwayland disable
output * mode 1440x960
default_border none
seat seat0 fallback true
focus_follows_mouse no
for_window [app_id="(?i).*chrom.*"] floating enable
""")

    children = []
    failures = []

    def launch(*args, **extra):
        child = sp.Popen(args, env={**env, **extra}, stdout=sp.DEVNULL, stderr=sp.DEVNULL)
        children.append(child)
        return child

    def run(*args):
        return sp.check_output(args, env=env, timeout=5)

    def move(x, y, *actions):
        run(pointer, "abs", str(x), str(y), "1440", "960", "wait", "100", *actions)

    def click(x, y):
        move(x, y, "click", "wait", "200")

    def ctrl(key):
        run("wtype", "-M", "ctrl", "-k", key, "-m", "ctrl", "-s", "100")

    def clipboard():
        # An empty selection is normal while the first owner is being installed.
        return sp.run(["wl-paste", "--no-newline"], env=env, timeout=4,
                      stdout=sp.PIPE, stderr=sp.DEVNULL).stdout

    def external_copy(text):
        launch("wl-copy", "--foreground", "--type", "text/plain", text)
        wait_for("external clipboard owner", lambda: clipboard() == text.encode())

    def check_copy(description, matches):
        # A broken clipboard must not hide menu or browser regressions.
        try:
            wait_for(description, lambda: matches(clipboard()), timeout=3)
        except RuntimeError:
            failures.append(description)
            print(f"FAIL  {description}")
            return False
        print(f"PASS  {description}")
        return True

    def front(node):
        if node.get("focused") and node.get("pid"):
            return node
        for child in node["nodes"] + node["floating_nodes"]:
            if focused := front(child):
                return focused
        return {}

    def focused():
        return front(json.loads(run("swaymsg", "-t", "get_tree")))

    def lince_ready():
        if app.poll() is not None:
            raise RuntimeError(f"Lince exited early (status {app.returncode})")
        return "Lince Stage" in (focused().get("name") or "")

    def check_browser(digest, paste):
        wait_for("Chromium", lambda: "chrom" in (focused().get("app_id") or "").lower())
        time.sleep(1)
        ctrl("l")
        if paste:
            run("wtype", "-k", "BackSpace")
            ctrl("v")
            ctrl("a")
        external_copy("clipboard control")
        ctrl("c")
        check_copy("Paste in Chromium" if paste else "Chromium address",
                   lambda data: hashlib.sha256(data).hexdigest() == digest)
        run("swaymsg", "-q", "kill")
        wait_for("Lince focus", lince_ready)
        time.sleep(0.4)

    def check_menu(name, anchor, region):
        # Sample only the popup rows, away from the caret and the anchor's focus ring.
        def menu():
            return run("grim", "-g", region, "-t", "ppm", "-")

        closed = menu()
        for action in ("second click", "Escape"):
            click(*anchor)
            wait_for(f"{name} menu opening", lambda: menu() != closed)
            if action == "Escape":
                run("wtype", "-k", "Escape")
            else:
                click(*anchor)
            wait_for(f"{name} menu closing by {action}", lambda: menu() == closed)
            print(f"PASS  {name} menu closed by {action}")

    try:
        launch("sway", "-c", config, WLR_BACKENDS="headless", WLR_HEADLESS_OUTPUTS="1",
               WLR_RENDERER="pixman", WLR_LIBINPUT_NO_DEVICES="1")
        runtime = root / "run"
        display = wait_for("private Wayland socket", lambda: next(
            (p for p in runtime.glob("wayland-*") if p.is_socket()), None))
        env["WAYLAND_DISPLAY"] = str(display)
        env["SWAYSOCK"] = str(wait_for("private Sway socket", lambda: next(
            (p for p in runtime.glob("sway-ipc.*.sock") if p.is_socket()), None)))
        # Keep both seat capabilities present between short-lived input clients.
        launch("wtype", "-s", "180000")
        launch(pointer, "abs", "720", "480", "1440", "960", "wait", "180000")
        app = launch(binary, "--no-tray", "--directory", root / "cell")
        # First launch migrates a fresh database before mapping the window.
        wait_for("Lince window", lince_ready, timeout=60)
        time.sleep(0.6)

        move(4, 956, "wait", "350")
        click(26, 938)  # Edit
        click(87, 80)   # Sand store
        click(153, 240)
        run("wtype", "-d", "45", "fiote")
        time.sleep(0.4)
        ctrl("a")
        ctrl("c")
        check_copy("Copy from the store", lambda data: data == b"fiote")
        title = ("grim", "-g", "539,164 112x28", "-t", "ppm", "-")
        background = run(*title)
        click(162, 343)
        wait_for("Fiote Castle", lambda: run(*title) != background, timeout=30)
        time.sleep(0.3)
        click(370, 79)  # Done editing
        time.sleep(0.5)

        click(670, 386)
        external_copy("from outside")
        ctrl("v")
        run("wtype", "-d", "40", " plus typing")
        ctrl("a")
        ctrl("c")
        check_copy("External paste, typing and copy back", lambda data: data == b"from outside plus typing")
        run("wtype", "-k", "BackSpace")

        check_menu("New thread", (700, 348), "580,405 380x70")
        click(401, 276)  # Thread 1
        time.sleep(0.4)
        # Test both targets. A tooltip on the initials used to intercept
        # pointer input while clicks on the adjacent plus worked.
        check_menu("Conversation face", (551, 172), "558,216 286x68")
        check_menu("Conversation plus", (569, 172), "558,216 286x68")

        click(606, 337)   # Connect a provider
        time.sleep(0.4)
        click(616, 267)   # Continue with ChatGPT
        opened = runtime / "opened"
        wait_for("browser handoff", lambda: opened.exists() and opened.stat().st_size)
        digest = opened.read_text().split()[0]
        if chromium:
            check_browser(digest, paste=False)
        external_copy("before Copy link")
        click(650, 290)   # Copy link
        copied = check_copy("Copy link matches browser handoff",
                            lambda data: hashlib.sha256(data).hexdigest() == digest)
        link = clipboard() if copied else None
        click(562, 290)   # Open again
        wait_for("same URL on retry", lambda: len(opened.read_text().splitlines()) == 2
                 and opened.read_text().splitlines()[1].split()[0] == digest)
        print("PASS  Open again used the original URL")
        if chromium:
            check_browser(digest, paste=copied)
        # Sample the button labels away from hover/focus decoration.
        move(1000, 420, "wait", "250")
        buttons = ("grim", "-g", "544,284 147x12", "-t", "ppm", "-")
        pending = run(*buttons)
        if link and hashlib.sha256(link).hexdigest() == digest:
            decline_sign_in(link)
            wait_for("Continue after declining sign-in", lambda: run(*buttons) != pending)
            click(613, 290)
            wait_for("new sign-in link", lambda: len(opened.read_text().splitlines()) == 3)
            fresh = opened.read_text().splitlines()[2].split()[0]
            if fresh == digest:
                raise RuntimeError("New sign-in reused the declined link")
            print("PASS  Decline and retry created a fresh sign-in link")
            if chromium:
                check_browser(fresh, paste=False)
            move(1000, 420, "wait", "250")
            wait_for("active sign-in", lambda: run(*buttons) == pending)
        click(723, 290)   # Cancel
        wait_for("Cancel to close sign-in", lambda: run(*buttons) != pending)
        print("PASS  Cancel closed sign-in")
        if failures:
            raise SystemExit(f"{len(failures)} clipboard checks failed")
    finally:
        for child in reversed(children):
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(timeout=3)
                except sp.TimeoutExpired:
                    child.kill()
                    child.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("lince", type=Path)
    parser.add_argument("virtual_pointer", type=Path)
    parser.add_argument("--chromium", action="store_true",
                        help="Use xdg-open and a disposable Chromium profile with a dead proxy")
    args = parser.parse_args()
    for program in ("sway", "swaymsg", "wtype", "grim", "wl-copy", "wl-paste", "sha256sum",
                    *(("chromium", "xdg-open") if args.chromium else ())):
        if not shutil.which(program):
            parser.error(f"Missing executable: {program}")
    with tempfile.TemporaryDirectory(prefix="fiote-seat-", dir="/tmp") as directory:
        exercise(args.lince.resolve(strict=True), args.virtual_pointer.resolve(strict=True),
                 Path(directory), args.chromium)
