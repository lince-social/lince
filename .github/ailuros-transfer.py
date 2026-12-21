"""Exercise the offline owner commands of the packaged release in the empty installation."""
import hashlib
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path


def check(root):
    env = os.environ.copy()
    for key in ("HOME", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME",
                "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
        folder = root / key
        folder.mkdir(mode=0o700)
        env[key] = str(folder)

    def run(directory, *args, refusal=None):
        proc = subprocess.run(
            ["/opt/lince/bin/lince", "--directory", directory, *args], env=env,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, timeout=60,
        )
        if refusal is None:
            ok = proc.returncode == 0
        else:
            ok = proc.returncode > 0 and refusal in proc.stderr
        if not ok:
            raise RuntimeError(f"{args} expected {refusal or 'success'}, got "
                               f"{proc.returncode}\n{proc.stdout}\n{proc.stderr}")
        return proc.stdout

    source, dest = root / "desk", root / "spare"
    source.mkdir()
    dest.mkdir()
    run(source, "organ", "list")
    assert (source / "lince.db").is_file()
    asset = Path("assets") / "plate.txt"
    (source / asset.parent).mkdir()
    (source / asset).write_bytes(b"plate 1")
    (source / "credentials").write_bytes(b"private synthetic marker")
    proposal = root / "proposal.json"
    spec = {
        "replacement": "host",
        "sockets": [{
            "placement": "host", "identity": "spare", "port": "rack-1",
            "capabilities": ["host"], "drivers": ["gpu"], "permitted": [], "minimum_kbps": 1000,
        }],
    }
    proposal.write_text(json.dumps(spec))

    def status(directory):
        return run(directory, "--module-transfer", "status").splitlines()[0]

    def frozen():
        for directory in (source, dest):
            assert "read-only" in status(directory)
            # A new process really tries to open a writing Store independently of status.
            run(directory, "organ", "list", refusal="read-only")
        assert not (dest / "lince.db").exists()

    def command(verb, *args, refusal=None):
        return run(source, "--module-transfer", verb, "--exchange-with", dest,
                   *args, refusal=refusal)

    def prepare():
        msg = command("prepare", "--proposal", proposal)
        match = re.search(r"Verified transfer ([0-9a-f]{32})\.", msg)
        assert match, msg
        transfer = match[1]
        folder = dest / ".lince-writer" / transfer
        raw = (folder / "inventory.json").read_bytes()
        inventory = json.loads(raw)
        assert inventory["id"] == transfer and inventory["generation"] == 1
        assert inventory["proposal"] == spec
        assert inventory["before_replay"] == inventory["recovered"]["records"]
        assert set(inventory["files"]) == {str(asset), "records.sqlite"}
        for name, entry in inventory["files"].items():
            data = (folder / name).read_bytes()
            assert entry == {"bytes": len(data), "sha384": hashlib.sha384(data).hexdigest()}
        assert (folder / asset).read_bytes() == (source / asset).read_bytes()
        assert hashlib.sha384(raw).hexdigest() in status(source)
        frozen()
        return transfer, folder

    initial = status(source)
    assert "generation 1 · edits enabled" in initial
    old, folder = prepare()
    (folder / asset).write_bytes(b"plate 2")
    command("retire", "--transfer-id", old, refusal="mismatch for assets/plate.txt")
    frozen()
    command("cancel", "--transfer-id", old)
    assert status(source) == initial and "read-only" in status(dest)
    run(source, "organ", "list")
    (source / asset).write_bytes(b"plate 3")
    current, _ = prepare()
    assert old != current
    command("retire", "--transfer-id", old, refusal="Stale generation")
    frozen()
    command("retire", "--transfer-id", current)
    assert f"{current} WriterRetired" in status(source)
    command("cancel", "--transfer-id", current, refusal="retired generation")
    command("restore", "--transfer-id", current, refusal="Power off")
    command("restore", "--transfer-id", current, "--powered-off", refusal="different boot")
    frozen()
    spec["sockets"][0]["identity"] = "desk"
    proposal.write_text(json.dumps(spec))
    args = ("--transfer-id", current, "--proposal", proposal)
    assert "new generation" in command("return", *args)
    command("return", *args, refusal="Return already recorded")
    command("restore", "--transfer-id", current, "--powered-off", refusal="different boot")
    frozen()
    return {"revision": os.environ["REVISION"], "installation": os.environ["MODE"],
            "cancelled": old, "retired": current, "source": status(source),
            "destination": status(dest), "passed": True}


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as scratch:
        report = check(Path(scratch))
    print(json.dumps(report, indent=2))
