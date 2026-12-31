import os
from pathlib import Path
import subprocess
import tempfile
import time

root = Path("results")
source = Path("cases/desk-sharing.case").read_text()
prologue = source.split('click button "Share workspace"')[0].replace("patience 12", "patience 5")
case = root / "window.case"
case.write_text(prologue + 'snapshot "window"\n')

def children(parent):
    for child in Path(f"/proc/{parent}/task/{parent}/children").read_text().split():
        yield child
        yield from children(child)

def stacks(parent, folder):
    for child in children(parent):
        if b"--one" not in Path(f"/proc/{child}/cmdline").read_bytes().split(b"\x00"):
            continue
        with (folder / "threads.txt").open("w") as out:
            for task in Path(f"/proc/{child}/task").iterdir():
                print(task.name, (task / "comm").read_text().strip(), (task / "wchan").read_text(), file=out)
        with (folder / "trace.txt").open("w") as out:
            os.dup2(out.fileno(), 1)
            os.dup2(out.fileno(), 2)
            os.execvp("gdb", [
                "gdb", "-nx", "-batch", "-iex", "set debuginfod enabled off", "-iex", "set auto-load off",
                "-p", child, "-ex", "set print frame-arguments none", "-ex", "thread apply all bt 36",
                "-ex", "quit 1",
            ])

for run in range(10):
    folder = root / str(run)
    folder.mkdir()
    with tempfile.TemporaryDirectory() as scratch, (folder / "log").open("w") as log:
        env = dict(os.environ)
        for key in ["HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME", "XDG_RUNTIME_DIR"]:
            d = Path(scratch) / key
            d.mkdir(mode=0o700)
            env[key] = str(d)
        p = subprocess.Popen([
            "./lince", "drive", "--host", "headless", "--pictures", str(folder / "shots"),
            "--report", str(folder / "result.json"), str(case),
        ], env=env, stdout=log, stderr=subprocess.STDOUT)
        deadline = time.monotonic() + 32
        while p.poll() is None:
            if list(folder.glob("shots/*/failed-*.png")) or time.monotonic() > deadline:
                stacks(p.pid, folder)
                break
            time.sleep(0.25)
        code = p.wait()
        print(f"Desk launch {run + 1} exited with {code}", flush=True)
        if code:
            raise SystemExit(code)
