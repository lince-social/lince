"""Run a verified Actions artifact with a fresh profile for every measured trial."""
import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import signal
import shutil
import socket
import struct
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import verify

MEDIA = ("single", "multiple", "stalled", "hidden")
STUDIES = {
    "room": ("Welcome", "With behavior"),
    "clock": ("Working clock", "In wind"),
    "wind": ("Wind", "Selected design"),
    "swing": ("Train swing", "Before decision"),
    "chair": ("Chair", "Chair response"),
    "bridge": ("Bridge", "Centered crossing"),
    "rain": ("Wait for rain", "Committed rain"),
    "hill": ("Hillside", "Whole hillside"),
    "home": ("Furnished hillside", "Site and visit"),
}


def plans(args):
    suite = args.suite
    if suite in ("media", "all"):
        for mode in MEDIA:
            yield dict(name=mode, mode=mode)
    if suite in ("idle", "all"):
        yield dict(name="idle", mode="idle")
    if suite in ("proxy", "all"):
        for size in ([10000] if args.short else [10000,100000,1000000]):
            yield dict(name=f"proxy-{size}", mode="proxy", population=size)
    if suite in ("adoption", "all"):
        yield dict(name="adoption", mode="adoption")
    for category in ("motion","live"):
        if suite not in (category,"all") and not (suite=="studies" and category=="motion"):
            continue
        names = list(STUDIES) if category=="motion" else ["room","swing"]
        if args.study:
            names = [args.study]
        elif suite=="motion":
            names = ["room"]
        if suite == "studies":
            names.remove("room")
        for name in names:
            scales = [1,10,100]
            if args.short and name not in ("room","swing"):
                scales = [1,100] if name=="hill" else [1]
            if args.scale:
                scales = [args.scale]
            for copies in scales:
                for rep in ([args.repetition-1] if args.repetition else range(1 if args.short else 5)):
                    for side in ("passive","enabled"):
                        yield dict(name=f"{category}-{name}-{copies}-{rep+1}-{side}", mode=category,
                                   study=name, copies=copies, rep=rep+1, side=side)


def case(plan):
    mode = plan["mode"]
    lines = ["case ws110_geist_" + plan["name"].replace("-", "_"),
             'data "shared-scene"', "output 1920x1080 scale 1",
             "timeout 90", "patience 0", "settle 10", "resources"]
    software = plan["host"] == "software"
    if mode in MEDIA:
        lines += ['place "Square"', 'wait for group "Square"', "settle 10",
                  'place "display/start"', "sleep 3"]
        if software and mode == "single":
            lines.append('snapshot "generated"')
        lines += ["sleep 8", 'place "display/end"']
    elif mode == "idle":
        lines += ['place "display/control"', "settle 10", 'place "display/idle"']
    else:
        lines += ['place "Laboratory"', 'wait for button "Geist" in "Laboratory"',
                  'click button "Geist" in "Laboratory"', 'wait for button "Run experiment"']
        if mode == "adoption":
            lines += ['click button "Run experiment"', 'wait for label "Laboratory status" value "Welcome · 1 push*"']
            for i in range(3 if plan["short"] else 101):
                if i:
                    lines += ['click button "Undo Keep"', 'wait for label "Laboratory status" value "Restored previous bundle*"']
                lines += ['click button "Keep result"', 'wait for label "Laboratory status" value "Kept *"',
                          'place "display/adoption"', "sleep 0.12"]
        else:
            button,label = STUDIES[plan.get("study","room")]
            if mode=="live" and plan["study"]=="room":
                button = "Synchronize"
            if button != "Welcome":
                lines += [f'click button "{button}" in "Laboratory"', 'wait for label "Laboratory status" value "Draft *"']
            lines += ['click button "Run experiment"', f'wait for label "Geist scene view" value "{label}"',
                      'wait for button "Next step" in "Laboratory"', "settle 10", 'place "display/scale"']
            pixels = software and (mode=="proxy" or mode=="live" and plan["side"]=="enabled")
            if pixels:
                lines.append('snapshot "before"')
            lines += [f'place "display/{mode}"', "sleep 0.25", 'place "display/scale"']
            if pixels:
                lines.append('snapshot "after"')
    return "\n".join(lines + ["settle 10", "resources", ""])


def write(path, data):
    path.write_text(json.dumps(data,indent=2,sort_keys=True) + "\n")


def runner_digests():
    folder = Path(__file__).resolve().parent
    for filename in ("run.py","verify.py"):
        yield hashlib.sha256((folder/filename).read_bytes()).hexdigest(),filename


def verify_bundle(bundle, revision):
    if not re.fullmatch("[0-9a-f]{40}",revision) or (bundle/"revision").read_text().strip() != revision:
        raise SystemExit("Wrong artifact revision")
    files = {"lince","revision","build"}
    for line in (bundle/"SHA256SUMS").read_text().splitlines():
        digest, filename = line.split()
        if filename not in files:
            raise SystemExit("Unexpected artifact member")
        path = bundle/filename
        if path.is_symlink() or not path.is_file():
            raise SystemExit("Expected an ordinary artifact file")
        with path.open("rb") as f:
            if hashlib.file_digest(f,"sha256").hexdigest() != digest:
                raise SystemExit(f"Corrupt artifact member {filename}")
        files.remove(filename)
    if files:
        raise SystemExit(f"Unchecked artifact members {files}")
    records = [(line.split()[1:]) for line in (bundle/"build").read_text().splitlines()
               if line.startswith("script ")]
    if records != [list(digest) for digest in runner_digests()]:
        raise SystemExit("Runner or verifier differs from this Actions build")


def parent_socket(args):
    if args.host == "software":
        if os.environ.get("GITHUB_ACTIONS") != "true" or not args.short:
            raise SystemExit("Software rehearsal is restricted to Actions")
        return None
    if not args.isolated:
        raise SystemExit("Reserve the whole machine and pass --isolated before measuring")
    endpoint = args.socket or os.environ.get("WAYLAND_DISPLAY")
    if not endpoint:
        raise SystemExit("Missing Wayland socket")
    path = Path(os.environ.get("XDG_RUNTIME_DIR","/")) / endpoint
    if not path.is_socket() or path.stat().st_uid != os.getuid():
        raise SystemExit("Expected the current user's Wayland socket")
    with socket.socket(socket.AF_UNIX) as sock:
        sock.connect(str(path))
        pid,uid,_ = struct.unpack("3i",sock.getsockopt(socket.SOL_SOCKET,socket.SO_PEERCRED,12))
    exe = Path(f"/proc/{pid}/exe").readlink().name.lower()
    if uid != os.getuid() or not any(s in exe for s in (("niri",) if args.host=="niri" else ("lince","park"))):
        raise SystemExit("Selected host does not match the compositor")
    return path.resolve()


def throttle():
    values = {}
    for file in Path("/sys/devices/system/cpu").glob("cpu*/thermal_throttle/*throttle_count"):
        try:
            values[str(file)] = int(file.read_text())
        except (ValueError,OSError):
            pass
    return values


def execute(args, plan, display, out):
    out.mkdir(mode=0o700)
    write(out/"plan.json",plan)
    script = out/"test.case"
    script.write_text(case(plan))
    with tempfile.TemporaryDirectory(prefix="geist-",dir="/tmp") as folder:
        root = Path(folder).resolve()
        home = root/"lince-drive-110/home"
        run = root/"lince-drive-110/case-0"
        run.mkdir(parents=True,mode=0o700)
        home.mkdir(mode=0o700)
        env = dict(PATH="/usr/bin:/bin", LANG="C.UTF-8", HOME=str(home), TMPDIR=str(root),
                   GEIST_HOST=plan["host"], GEIST_SIDE=plan.get("side",""),
                   GEIST_COPIES=str(plan.get("copies",1)), GEIST_POPULATION=str(plan.get("population",0)),
                   LINCE_GEIST_DISPLAY=plan["mode"], LINCE_DISCOVERY_INTERNET="0", WGPU_BACKEND="vulkan",
                   ALSA_CONFIG_PATH="/dev/null", PIPEWIRE_REMOTE="private-no-devices",
                   PULSE_SERVER="unix:/dev/null", RUST_MIN_STACK="33554432")
        for key in ("RUNTIME_DIR","DATA_HOME","STATE_HOME","CACHE_HOME","CONFIG_HOME"):
            where = home/key.lower()
            where.mkdir(mode=0o700)
            env["XDG_"+key] = str(where)
        if display:
            (home/"allow-test-window").touch(mode=0o600)
            env.update(LINCE_WS110_PARK="private-1080",WAYLAND_DISPLAY=str(display))
        else:
            env["VK_DRIVER_FILES"] = str(next(Path("/usr/share/vulkan/icd.d").glob("lvp_icd*.json")))
        if plan["short"]:
            env["GEIST_SHORT"] = "1"
        limit = 480 if plan["mode"] == "adoption" else 240
        cmd = ["timeout","-k","8",str(limit+10),str(args.bundle/"lince"),"drive","--one",str(run),
               "--host","headless","--limit",str(limit),str(script)]
        before = throttle()
        with (out/"drive.log").open("wb") as log:
            with subprocess.Popen(cmd,cwd=home,env=env,stdout=log,stderr=log,start_new_session=True) as proc:
                try:
                    _,status,rusage = os.wait4(proc.pid,0)
                    proc.returncode = os.waitstatus_to_exitcode(status)
                except BaseException:
                    if proc.poll() is None:
                        os.killpg(proc.pid, signal.SIGTERM)
                    raise
        after = throttle()
        usage = dict(exit=proc.returncode,peak_kib=rusage.ru_maxrss,system_s=rusage.ru_stime,
                     user_s=rusage.ru_utime,bytes_read=rusage.ru_inblock*512,
                     cpu_throttle_deltas={k:v-before[k] for k,v in after.items() if k in before})
        write(out/"usage.json",usage)
        for filename in ("journal.jsonl","result.json"):
            if (run/filename).is_file():
                shutil.copyfile(run/filename,out/filename)
        if proc.returncode:
            if (out/"result.json").is_file():
                failure = json.loads((out/"result.json").read_text()).get("failure") or {}
                print("Driver failure",failure.get("line"),failure.get("step"),
                      str(failure.get("reason"))[:300],file=sys.stderr)
            if not display:
                print((out/"drive.log").read_text(errors="replace")[-1200:],file=sys.stderr)
            raise ValueError(f"Driver exited {proc.returncode}")
        result = json.loads((out/"result.json").read_text())
        metrics = verify.measure(plan,result,usage)
        def picture(name):
            pic = next(Path(s["detail"]["picture"]) for s in result["steps"] if s["step"]==f'snapshot "{name}"')
            if not pic.resolve().is_relative_to(root):
                raise ValueError("Screenshot outside private profile")
            return pic
        if not display:
            if plan["mode"] == "single":
                metrics["pixels"] = verify.screen(picture("generated"))
            if plan["mode"] == "proxy" or plan["mode"] == "live" and plan["side"]=="enabled":
                metrics["pixels"] = verify.changed(picture("before"),picture("after"),metrics["visible"])
        write(out/"metrics.json",metrics)
        return metrics


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host",choices=["software","niri","park"],required=True)
    parser.add_argument("--socket",help="Wayland socket if not inherited")
    parser.add_argument("--isolated",action="store_true")
    parser.add_argument("--suite",choices=["all","motion","live","studies","media","proxy","adoption","idle"],required=True)
    parser.add_argument("--study",choices=STUDIES)
    parser.add_argument("--scale",type=int,choices=(1,10,100))
    parser.add_argument("--repetition",type=int,choices=range(1,6))
    parser.add_argument("--short",action="store_true",help="Rehearsal only")
    parser.add_argument("--revision",required=True)
    parser.add_argument("--bundle",type=Path,required=True)
    parser.add_argument("--out",type=Path,required=True)
    args = parser.parse_args()
    if args.study and (args.suite not in ("live","motion")
                       or args.suite=="live" and args.study not in ("room","swing")):
        parser.error("Choose motion playback or a room or swing live controller")
    if (args.scale or args.repetition) and (args.suite not in ("motion","live") or args.short):
        parser.error("--scale and --repetition select full motion or live trials only")
    os.umask(0o077)
    def interrupted(*_):
        raise KeyboardInterrupt
    signal.signal(signal.SIGTERM, interrupted)
    args.bundle = args.bundle.resolve()
    args.out = args.out.resolve()
    verify_bundle(args.bundle,args.revision)
    target = Path(__file__).resolve().parents[3]/"target"
    if not args.out.is_relative_to(target) or args.out == target:
        raise SystemExit("Reports must stay under the repository target directory")
    args.out.mkdir(parents=True,exist_ok=False)
    with (target/"geist-display.lock").open("a") as lock:
        fcntl.flock(lock,fcntl.LOCK_EX | fcntl.LOCK_NB)
        display = parent_socket(args)
        cpu = next((line.split(":",1)[1].strip() for line in Path("/proc/cpuinfo").read_text().splitlines()
                    if line.startswith("model name")),"unknown")
        memory = int(Path("/proc/meminfo").read_text().splitlines()[0].split()[1])
        write(args.out/"machine.json",dict(cpu=cpu,total_kib=memory,kernel=platform.release(),host=args.host,
              revision=args.revision,short=args.short,build=(args.bundle/"build").read_text(),
              digests=(args.bundle/"SHA256SUMS").read_text()))
        results, failures = [], []
        for p in plans(args):
            p.update(host=args.host,short=args.short,revision=args.revision,cpu=cpu,total_kib=memory)
            try:
                print("Starting",p["name"],flush=True)
                result = execute(args,p,display,args.out/p["name"])
                results.append(result)
                print(json.dumps(result),flush=True)
            except (ValueError,OSError,KeyError,TypeError,StopIteration) as e:
                failures.append(dict(case=p["name"],error=str(e)))
                print(f"{p['name']} failed: {e}",file=sys.stderr,flush=True)
                if display:
                    break
        summary = verify.aggregate(results)
        summary["failures"] = failures
        write(args.out/"summary.json",summary)
        if failures or not results or summary["misses"]:
            raise SystemExit(1)


if __name__ == "__main__":
    main()
