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
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import requirements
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
COMPARISONS = {"board":("Inspect design","Rerouted board"),**STUDIES}


def plans(args):
    suite = args.suite
    if suite in ("requirements", "all"):
        for fixture in requirements.FIXTURES:
            yield dict(name="ui-"+fixture, mode="requirements", fixture=fixture)
    if suite in ("memory", "all"):
        studies = [args.study]*2 if args.study else ["room","swing"]
        yield dict(name="memory-"+(args.study or "mixed"), mode="memory",
                   studies=studies*5, warm_opens=4)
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
    if suite in ("workflow","all"):
        for name in ([args.study] if args.study else COMPARISONS):
            scales = [1,10,100] if not args.short else ([1,100] if name=="board" else [1])
            for copies in ([args.scale] if args.scale else scales):
                yield dict(name=f"workflow-{name}-{copies}",mode="workflow",study=name,copies=copies)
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


def remaining(trials, start_at):
    for index, trial in enumerate(trials):
        if trial["name"] == start_at:
            if trial.get("side") == "enabled":
                index -= 1
            return trials[index:]
    raise ValueError(f"Unknown trial {start_at}")


def case(plan):
    mode = plan["mode"]
    if mode=="requirements":
        return requirements.case(plan)
    lines = ["case ws110_geist_" + plan["name"].replace("-", "_"),
             'data "shared-scene"', "output 1920x1080 scale 1",
             "timeout 90", "patience 0", "settle 10", "resources"]
    headless = plan["host"] in verify.HEADLESS
    if mode=="memory":
        lines.append('place "display/memory"')
        for name in plan["studies"]:
            button,label = STUDIES[name]
            lines += ['place "Laboratory"', 'wait for button "Geist" in "Laboratory"',
                      'click button "Geist" in "Laboratory"', 'wait for button "Run experiment"']
            if name!="room":
                lines += [f'click button "{button}" in "Laboratory"',
                          'wait for label "Laboratory status" value "Draft *"']
            lines += ['click button "Run experiment" in "Laboratory"',
                      f'wait for label "Geist scene view" value "{label}"',
                      'hover button "Next step" in "Laboratory"', "settle 5", 'place "display/memory"',
                      'click button "Remove this Castle from the workspace" in "Laboratory"',
                      'wait gone group "Laboratory"', "settle 5", 'place "display/memory"']
    elif mode in MEDIA:
        lines += ['place "Square"', 'wait for group "Square"', "settle 10",
                  'place "display/start"', "sleep 3"]
        if headless and mode == "single":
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
            button,label = COMPARISONS[plan.get("study","room")]
            if mode=="live" and plan["study"]=="room":
                button = "Synchronize"
            if button != "Welcome":
                lines += [f'click button "{button}" in "Laboratory"', 'wait for label "Laboratory status" value "Draft *"']
            target = label if mode=="workflow" else "Next step"
            lines += ['click button "Run experiment"', f'wait for label "Geist scene view" value "{label}"',
                      f'hover button "{target}" in "Laboratory"', "settle 10", 'place "display/scale"']
            board = mode=="workflow" and plan["study"]=="board"
            pixels = headless and (board or mode=="proxy" or mode=="live" and plan["side"]=="enabled")
            if pixels:
                lines.append('snapshot "before"')
            lines += [f'place "display/{mode}"', "sleep 0.25"]
            if board and headless:
                lines += ['click button "Original board" in "Laboratory"',
                          'wait for label "Geist scene view" value "Original board"',
                          'hover button "Rerouted board" in "Laboratory"', 'settle 5']
            lines.append('place "display/scale"')
            if pixels:
                lines.append('snapshot "after"')
    return "\n".join(lines + ["settle 10", "resources", ""])


def write(path, data):
    path.write_text(json.dumps(data,indent=2,sort_keys=True) + "\n")


def runner_digests():
    folder = Path(__file__).resolve().parent
    for filename in ("run.py","verify.py","requirements.py"):
        yield hashlib.sha256((folder/filename).read_bytes()).hexdigest(),filename
    for source in requirements.SOURCES:
        filename = source+".case"
        yield hashlib.sha256((requirements.FOLDER/filename).read_bytes()).hexdigest(),filename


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
    if args.host in verify.HEADLESS and args.socket is not None:
        raise SystemExit("A headless renderer cannot use a compositor socket")
    if args.host == "software":
        if os.environ.get("GITHUB_ACTIONS") != "true" or not args.short:
            raise SystemExit("Software rehearsal is restricted to Actions")
        return None
    if not args.isolated:
        raise SystemExit("Reserve the whole machine and pass --isolated before starting")
    if args.host=="intel":
        if not args.short:
            raise SystemExit("Headless Intel verification requires --short and cannot measure a display")
        return None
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


def nix_libraries(build,roots,preferred):
    # The release records its own DT_NEEDED entries in CI. Vulkan and the
    # Wayland client can also be loaded dynamically. Select native x86-64
    # objects from the active system, never arbitrary store versions.
    required = {s.split()[1] for s in build.splitlines() if s.startswith("soname ")}
    if any(not re.fullmatch(r"[a-zA-Z0-9+_.-]+",name) for name in required):
        raise SystemExit("Invalid release library name")
    required.update(("libvulkan.so.1","libxkbcommon.so.0","libwayland-client.so.0","libfontconfig.so.1"))
    optional = {"libwayland-cursor.so.0","libasound.so.2","libpipewire-0.3.so.0","libpulse.so.0",
                "libseat.so.1","libinput.so.10","libudev.so.1","libdbus-1.so.3"}
    remaining = required | optional
    paths = []
    for directory in dict.fromkeys([*preferred,*(r/"lib" for r in roots)]):
        if not remaining:
            break
        if not directory.is_dir():
            continue
        for candidate in sorted(remaining):
            lib = directory/candidate
            if not lib.is_file():
                continue
            with lib.open("rb") as source:
                header = source.read(20)
            if header[:6]!=b"\x7fELF\x02\x01" or header[18:20]!=b"\x3e\x00":
                continue
            remaining.remove(candidate)
            if not paths or paths[-1]!=directory:
                paths.append(directory)
    if remaining & required:
        raise SystemExit("Missing display libraries in the active system: "+", ".join(sorted(remaining & required)))
    return paths


def system_environment(build):
    system = Path("/run/current-system/sw")
    ld = system/"share/nix-ld/lib"
    if not (ld/"ld.so").is_file():
        return {"PATH":"/usr/bin:/bin"}
    path = str(system/"bin")+":/bin"
    # Only query the current generation. Do this once outside any measured
    # process, with a private home and no inherited credentials.
    with tempfile.TemporaryDirectory(prefix="geist-host-",dir="/tmp") as tmp:
        listed = subprocess.check_output([str(system/"bin/nix-store"),"--query","--requisites",
                                          str(Path("/run/current-system").resolve())],
                    env=dict(PATH=path,HOME=tmp,TMPDIR=tmp,LANG="C.UTF-8"),cwd=tmp,text=True,timeout=30)
    roots = sorted({Path(p) for p in listed.splitlines() if Path(p).parent==Path("/nix/store")})
    mesa = Path("/run/opengl-driver")
    icd = mesa/"share/vulkan/icd.d/intel_icd.x86_64.json"
    fonts = Path("/etc/fonts/fonts.conf")
    xkb = next((p/"share/X11/xkb" for p in [system,*roots]
                if (p/"share/X11/xkb/rules/evdev").is_file()),None)
    if not icd.is_file() or not fonts.is_file() or xkb is None:
        raise SystemExit("Missing Intel ICD, system font configuration or keyboard layout data")
    loader = ld/"ld.so"
    preferred = [ld,system/"lib",mesa/"lib",loader.resolve().parent]
    libs = nix_libraries(build,roots,preferred)
    search = ":".join(str(p) for p in dict.fromkeys([*preferred,*libs]))
    return dict(PATH=path,NIX_LD=str(loader),NIX_LD_LIBRARY_PATH=search,LD_LIBRARY_PATH=search,
                VK_DRIVER_FILES=str(icd),XKB_CONFIG_ROOT=str(xkb),FONTCONFIG_FILE=str(fonts),
                FONTCONFIG_PATH=str(fonts.parent),XDG_DATA_DIRS=f"{system}/share:{mesa}/share")


def renderer_environment(host,build):
    if host=="software":
        return dict(VK_DRIVER_FILES=str(next(Path("/usr/share/vulkan/icd.d").glob("lvp_icd*.json"))))
    env=system_environment(build)
    if host=="intel":
        icd=Path(env.get("VK_DRIVER_FILES","/usr/share/vulkan/icd.d/intel_icd.x86_64.json"))
        if icd.name!="intel_icd.x86_64.json" or not icd.is_file():
            raise SystemExit("Missing system Intel Vulkan driver")
        env["VK_DRIVER_FILES"]=str(icd)
    return env


def throttle():
    values = {}
    for file in Path("/sys/devices/system/cpu").glob("cpu*/thermal_throttle/*throttle_count"):
        try:
            values[str(file)] = int(file.read_text())
        except (ValueError,OSError):
            pass
    return values


def execute(args, plan, display, runtime, out):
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
        env.update(runtime)
        if display:
            (home/"allow-test-window").touch(mode=0o600)
            env.update(LINCE_WS110_PARK="private-1080",WAYLAND_DISPLAY=str(display))
        else:
            verify.require(plan["host"] in verify.HEADLESS and plan["short"] and
                           not env.keys() & {"WAYLAND_DISPLAY","DISPLAY","LINCE_WS110_PARK"},
                           "Expected isolated headless rehearsal")
            if plan["mode"]=="requirements":
                if plan["fixture"]=="protein-filter":
                    requirements.native(args.bundle/"lince",home,env,out)
                env["GEIST_PRIVATE_CROPS"]="headless-synthetic"
        if plan["short"]:
            env["GEIST_SHORT"] = "1"
        limit = 480 if plan["mode"] in ("adoption","memory") else 240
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
        if plan["mode"]=="requirements":
            controls = requirements.readback(plan,result,root,out)
        metrics = verify.measure(plan,result,usage)
        if plan["mode"]=="requirements":
            metrics.update(controls)
        def picture(name):
            pic = next(Path(s["detail"]["picture"]) for s in result["steps"] if s["step"]==f'snapshot "{name}"')
            if not pic.resolve().is_relative_to(root):
                raise ValueError("Screenshot outside private profile")
            return pic
        if not display:
            if plan["mode"] == "single":
                metrics["pixels"] = verify.screen(picture("generated"))
            if (plan["mode"]=="proxy" or plan["mode"]=="live" and plan["side"]=="enabled"
                    or plan["mode"]=="workflow" and plan["study"]=="board"):
                metrics["pixels"] = verify.changed(picture("before"),picture("after"),metrics["visible"])
        write(out/"metrics.json",metrics)
        return metrics


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host",choices=[*verify.HEADLESS,"niri","park"],required=True)
    parser.add_argument("--socket",help="Wayland socket if not inherited")
    parser.add_argument("--isolated",action="store_true")
    parser.add_argument("--suite",choices=["all","requirements","memory","workflow","motion","live","studies","media","proxy","adoption","idle"],required=True)
    parser.add_argument("--study",choices=COMPARISONS)
    parser.add_argument("--only",help="Repeat one named media, proxy or requirements case")
    parser.add_argument("--start-at",help="Continue an interrupted full Park run from this case or pair in a fresh directory")
    parser.add_argument("--scale",type=int,choices=(1,10,100))
    parser.add_argument("--repetition",type=int,choices=range(1,6))
    parser.add_argument("--short",action="store_true",help="Rehearsal only")
    parser.add_argument("--revision",required=True)
    parser.add_argument("--bundle",type=Path,required=True)
    parser.add_argument("--out",type=Path,required=True)
    args = parser.parse_args()
    if args.study and (args.suite not in ("live","motion","memory","workflow")
                       or args.study=="board" and args.suite!="workflow"
                       or args.suite in ("live","memory") and args.study not in ("room","swing")):
        parser.error("Select a workflow, a moving study or a room or swing live or memory trial")
    if args.repetition and (args.suite not in ("motion","live") or args.short):
        parser.error("--repetition selects full motion or live trials only")
    if args.scale and (args.suite not in ("motion","live","workflow") or args.short):
        parser.error("--scale selects a full motion, live or workflow trial")
    trials = list(plans(args))
    if args.start_at is not None:
        if args.host != "park" or args.short or args.suite != "all" or args.only is not None:
            parser.error("--start-at requires the full Park suite")
        try:
            trials = remaining(trials,args.start_at)
        except ValueError as error:
            parser.error(str(error))
    if args.only is not None:
        if args.suite not in ("media","proxy","requirements") or not any(c["name"]==args.only for c in trials):
            parser.error("Choose a named media, proxy or requirements trial in the selected suite")
        trials = [c for c in trials if c["name"]==args.only or c["name"]=="ui-protein-filter"]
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
        build = (args.bundle/"build").read_text()
        runtime = renderer_environment(args.host,build)
        if args.host in verify.HEADLESS:
            try:
                from PIL import Image, ImageChops
            except ImportError as error:
                raise SystemExit("Run with Python 3.11+ and Pillow for headless pixel checks") from error
        cpu = next((line.split(":",1)[1].strip() for line in Path("/proc/cpuinfo").read_text().splitlines()
                    if line.startswith("model name")),"unknown")
        memory = int(Path("/proc/meminfo").read_text().splitlines()[0].split()[1])
        write(args.out/"machine.json",dict(cpu=cpu,total_kib=memory,kernel=platform.release(),host=args.host,
              revision=args.revision,short=args.short,headless=display is None,build=build,runtime=runtime,
              digests=(args.bundle/"SHA256SUMS").read_text()))
        results, failures = [], []
        # Use monotonic time for costs. The UTC interval only identifies
        # overlap with the separately launched controller and host programs.
        started_ns=time.time_ns()
        suite_start=time.monotonic_ns()
        for index,p in enumerate(trials,1):
            p.update(host=args.host,short=args.short,revision=args.revision,cpu=cpu,total_kib=memory)
            started=time.monotonic_ns()
            try:
                print(f"Starting {index}/{len(trials)}",p["name"],flush=True)
                result = execute(args,p,display,runtime,args.out/p["name"])
                result["elapsed_ns"]=time.monotonic_ns()-started
                results.append(result)
                print(json.dumps({k:v for k,v in result.items() if k!="scene_flips"}),flush=True)
            except (ValueError,OSError,KeyError,TypeError,IndexError,StopIteration,KeyboardInterrupt) as e:
                if isinstance(e,KeyboardInterrupt):
                    failures.append(dict(case=p["name"],error="Interrupted"))
                    break
                failures.append(dict(case=p["name"],error=str(e)))
                print(f"{p['name']} failed: {e}",file=sys.stderr,flush=True)
                if display:
                    break
        summary = verify.aggregate(results)
        summary["failures"] = failures
        attempted={x["case"] for x in results+failures}
        summary.update(elapsed_ns=time.monotonic_ns()-suite_start,planned=len(trials),
                       started_ns=started_ns,finished_ns=time.time_ns(),
                       unattempted=[p["name"] for p in trials if p["name"] not in attempted])
        write(args.out/"summary.json",summary)
        if failures or not results or summary["misses"] or summary["unattempted"]:
            raise SystemExit(1)


if __name__ == "__main__":
    main()
