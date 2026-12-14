"""Prepare real recorder scripts and expected digest manifests only. Never starts a trial."""
import argparse
import ctypes
import hashlib
import functools
import json
from pathlib import Path
import runpy
from types import SimpleNamespace

root = Path(__file__).resolve().parent
g = runpy.run_path(str(root / "workflows.py"))
button, edit, wait, q = (g[key] for key in ("button", "edit", "wait", "q"))
recorder = "camera -12000 0 zoom 1"
origin = "camera 0 0 zoom 1"
fields = {
    "profile": "Park profile, hardware, build and revision",
    "owner": "Workflow owner", "id": "Workflow 1–10", "scale": "Scale 1, 10 or 100",
    "memory_mib": "Session limit in MiB", "max_slowdown": "Maximum mixed / warm",
    "inputs": "Input revision list, posting and occurrence counts",
    "contract": "Contract and expected observations",
}
readings = ("Refresh Hz", "Stage CPU p50 ms", "Input p95 ms", "Continuous rest sources",
            "Observed values and concurrent activity", "Failed assertions, or none")
phases = ("Cold", "Warm", "Mixed")
ledger = dict(receipts=1000, postings=2000, period_ms=50, population=500000,
              units=1000, net=0, log="reconcile-load.jsonl")
audit_input = "Mixed only, read-only audit of 1000 successive receipts (2000 postings) every 50 ms target"


def table(load):
    status = "Shared geometry status"
    tail = "100000 occurrences of one definition in one instance table,*"
    a = g["workspaces"]() + [button("Shared geometry")]
    if load:
        a += [button("Show 100,000 occurrences"),
              wait(status, "Showed 100,000 occurrences: " + tail),
              f'expect label "{status}" other ""', button("Edit one source")]
    else:
        a += [wait(status, "Edited one source: " + tail + "Edited the definition to revision 2 and moved occurrence 50000*"),
              button("Edit one source")]
    revision = 2 if load else 3
    return a + [wait(status, "Edited one source: " + tail +
                     f"Edited the definition to revision {revision} and moved occurrence 50000: one row for the occurrence, none for the 99999 others.*"),
                f'expect label "{status}" other ""', button("Close shared geometry")] + g["done"]()


@functools.lru_cache(None)
def b3(s):
    """BLAKE3 as in workflow_record.rs, over the exact field bytes, no newline."""
    data = s.encode("utf-8")
    try:
        import blake3
    except ImportError:
        import shutil, subprocess
        cli = shutil.which("b3sum")
        if cli:
            return subprocess.check_output([cli], input=data).decode().split()[0]
        library = next(Path("/nix/store").glob("*-libblake3-*/lib/libblake3.so"), None)
        if not library:
            raise SystemExit("Need Python blake3, b3sum, or libblake3 in /nix/store")
        lib = ctypes.CDLL(str(library))
        ptr, n = ctypes.c_void_p, ctypes.c_size_t
        state = (ctypes.c_uint64 * 512)()    # room for the public C hasher, 8-byte aligned
        output = (ctypes.c_ubyte * 32)()
        for fn, types, args in (
            (lib.blake3_hasher_init, [ptr], [state]),
            (lib.blake3_hasher_update, [ptr, ptr, n], [state, data, len(data)]),
            (lib.blake3_hasher_finalize, [ptr, ptr, n], [state, output, len(output)]),
        ):
            fn.argtypes, fn.restype = types, None
            fn(*args)
        return bytes(output).hex()
    return blake3.blake3(data).hexdigest()


def lines(a):
    return "\n".join(a) + "\n"


def digest(a):
    return hashlib.sha256(lines(a).encode()).hexdigest()


def field(key, s):
    if (not s or s.strip() != s or not s.isprintable() or "{home}" in s
            or "*" in s or len(s.encode()) > dict(profile=512, owner=128).get(key, 2048)):
        raise ValueError(f"Invalid {key} field: {s!r}")
    return s


def payload(number, scale, suffix="", first_w10=False):
    fn = g["specs"][number][0]
    args = SimpleNamespace(reuse_place=not first_w10, baseline=False, suffix=suffix)
    a = fn(scale, args)
    # A status wait can finish before the Stage has applied the announcing transaction.
    # Leave the result on screen through three display periods before changing the camera.
    body=[]
    pending=False
    for step in a:
        if step.startswith("camera ") and pending:
            body.append("sleep 0.05")
            pending=False
        if step.startswith("click "):
            pending=True
        body.append(step.replace("closed housing contains","closed housing bounds fit"))
    if pending:
        body.append("sleep 0.05")
    return body


def scope(args, number, scale):
    _, units, expected, _ = g["specs"][number]
    # W10 input identity excludes first-use form creation and the fresh output suffix.
    sha = digest(payload(number, scale))
    load = "" if args.ci else audit_input + " | "
    s = dict(id=number, scale=scale, memory_mib=args.memory_mib, max_slowdown=args.max_slowdown,
             profile=field("profile", args.profile),
             owner=field("owner", f"{args.owner} / 15.W{number:02}"),
             inputs=field("inputs", f"{args.revision} | {scale} {units} | {args.seed_id} | "
                          f"{load}1920x1080 1x | normalized steps sha256 {sha}"),
             contract=field("contract", f"{expected} 60 Hz, >=99% on time, Stage CPU median <=1 ms, "
                            "input p95 <=33 ms, no continuous wake source at rest."))
    return dict(s, input_digest=b3(s["inputs"]), contract_digest=b3(s["contract"]))


def status(row):
    s = row["scope"]
    return (f'{row["ordinal"]} intervals · 15.W{s["id"]:02} · {s["scale"]}× · '
            f'{row["phase"]} *')


def set_scope(s, phase):
    a = [recorder, 'wait for group "Workspace measurements"']
    if phase == "Cold":
        for key, name in fields.items():
            a += edit(name, str(s[key]))
    else:
        for key in ("id", "scale"):
            a += edit(fields[key], s[key])
        a += [button("Restore workflow settings"),
              wait("Workflow status", "Restored the original inputs and limits.")]
        a += [f'expect field {q(name)} value {q(s[key])}' for key, name in fields.items()]
    return a


def export(filename):
    return g["package_path"]("New report file", "{home}/" + filename) + [
        button("Export measurements"), wait("Workflow status", "Exported measurements."), "settle 2"]


def row_steps(batch, row, at, prefixes, first_cold=False, audit=False, first_w10=False):
    s, phase = row["scope"], row["phase"]
    number, scale = s["id"], s["scale"]
    suffix = f'-{batch}-{phase[0].lower()}'
    if number == 10:
        row["w10_prefix"] = f"ws110-w10-{scale}x{suffix}"
        prefixes.append(row["w10_prefix"])
        row["placed_forms"] = first_w10
    body = payload(number, scale, suffix, first_w10=first_w10)
    row["payload_sha256"] = digest(body)
    a = set_scope(s, phase)
    name = f"15.W{number:02} · {phase} · {scale}×"
    running = wait("Workflow status", name + " running")
    if first_cold:
        row["initial_settle_line"] = at + len(a)
        a += ["settle 5"]
    row["start_action_line"] = at + len(a)
    a += [button(phase), running, origin]
    row["workflow_start_line"] = at + len(a)
    a += body
    row["workflow_end_line"] = at + len(a) - 1
    a += [recorder, 'wait for group "Workspace measurements"', running]
    row["stop_action_line"] = at + len(a)
    a += [button("Stop interval"), wait("Workflow status", name + " · *Record observations.")]
    row["workflow_clicks"] = sum(x.startswith("click ") for x in body)
    row["workflow_buttons"] = sum(x.startswith("click button ") for x in body)
    row["clicks_including_stop"] = row["workflow_clicks"] + 1
    row["assertions"] = sum(x.startswith(("wait ", "expect ")) for x in body)
    activity = "Isolated, check activity against runner."
    if phase == "Mixed":
        activity = "Check 100000 retained occurrences."
        if audit:
            activity += " Match 1000-receipt audits at 50 ms target cadence to reconcile-load.jsonl."
        else:
            activity += " CI null rehearsal, no inventory audit."
    row["observations"] = (f'{batch} lines {row["workflow_start_line"]}-{row["workflow_end_line"]}, '
                           f'{row["assertions"]} checks. {activity}')
    row["failures"] = "Pending driver and trace reconciliation. Physical readings unmeasured."
    a += [f'expect field {q(label)} value ""' for label in readings]
    for key, label in zip(("observations", "failures"), readings[-2:]):
        a += [f"click field {q(label)}", "type " + q(row[key]),
              f'expect field {q(label)} value {q(row[key])}']
    a += [button("Record observations"), wait("Workflow status", status(row)),
          wait("Last recorded interval", status(row))]
    row["settle_line"] = at + len(a)
    return a + ["settle 5"]


def plan(args, batch, ids, scales, selected, previous=None):
    import re
    if not re.fullmatch("[a-z0-9][a-z0-9-]{0,39}", batch):
        raise ValueError("Use a short lower-case batch of letters, numbers and hyphens")
    if not ids or not scales or not selected:
        raise ValueError("Empty selection")
    previous = previous or {}
    rows = list(previous.get("rows", []))
    start = len(rows)
    if any(r["batch"] == batch or r["scope"]["profile"] != args.profile for r in rows):
        raise ValueError("Use a new batch name and the original profile")
    seen = {(r["scope"]["id"], r["scope"]["scale"], r["phase"]): r["scope"] for r in rows}
    showoff = previous.get("showoff", args.showoff or bool({1, 2, 4}.intersection(ids)))
    if not showoff and {1, 2, 4}.intersection(ids):
        raise ValueError("Begin the first case with --showoff to keep one profile for these IDs")
    case = "ws110_" + batch.replace("-", "_")
    header = [f"case {case}", 'data "shared-scene"', "output 1920x1080 scale 1",
              "timeout 30", "patience 10"]
    script = list(header)
    if showoff and not start:
        script += ['wait for group "Bracket"']
    script += [recorder]
    if not start:
        script += ['place "Workspace measurements"']
    script += ['wait for group "Workspace measurements"',
               wait("Last recorded interval", status(rows[-1]) if start else "No measurements recorded.")]
    forms = previous.get("w10_placed", False)
    out = args.output / batch
    pieces, exports, prefixes, env = [], [], [], {}
    if showoff:
        env["LINCE_WS110_SHOWOFF"] = "1"
    if 10 in ids:
        env["LINCE_WS110_SEED"] = "1"

    def cut(name, first):
        pieces.append((name + ".fragment", script[first:]))

    cut("00-prepare", len(header))
    table_range = {}
    # Complete all isolated rows before loading the table. No Show between Mixed rows.
    for phase in selected:
        first = len(script)
        if phase == "Mixed":
            table_range["load_line"] = len(script) + 1
            script.extend(table(True))
            table_range["ready_line"] = len(script)
        for number in ids:
            for scale in scales:
                key = (number, scale, phase)
                if key in seen:
                    raise ValueError(f"Duplicate phase {key}")
                s = scope(args, number, scale)
                if phase != "Cold" and seen.get((number, scale, phases[phases.index(phase)-1])) != s:
                    raise ValueError(f"Missing predecessor or changed scope for {key}")
                seen[key] = s
                row = dict(ordinal=len(rows)+1, batch=batch, scope=s, phase=phase,
                           segment_start_line=len(script)+1)
                script.extend(row_steps(batch, row, len(script)+1, prefixes,
                                        first_cold=(len(rows) == start and phase == "Cold"),
                                        audit=not args.ci, first_w10=(number == 10 and not forms)))
                forms = forms or number == 10
                row["segment_end_line"] = len(script)
                rows.append(row)
        if phase == "Mixed":
            table_range["verify_line"] = len(script) + 1
            script.extend(table(False))
            table_range["verified_through_line"] = len(script)
        filename = f"ws110-{batch}-{phase.lower()}.json"
        exports.append(dict(filename=filename, rows=len(rows), phase=phase,
                            start_line=len(script)+1))
        script += [recorder] + export(filename)
        exports[-1]["end_line"] = len(script)
        cut(f"{phases.index(phase)+1:02}-{phase.lower()}", first)
    if prefixes:
        env["LINCE_WS110_VERIFY"] = ",".join(prefixes)
    result = dict(case=case, batch=batch, case_sha256=digest(script),
                  script_steps=len(script)-len(header), first_step_line=len(header)+1,
                  showoff=showoff, w10_placed=forms, runner_env=env,
                  startup_rows=start, rows=rows, exports=exports, w10_prefixes=prefixes,
                  retained_table=table_range, rest_probe_seconds=5,
                  ledger_audit=ledger if not args.ci and "Mixed" in selected else None,
                  profile=args.profile, revision=args.revision,
                  owner=args.owner, seed_id=args.seed_id, memory_mib=args.memory_mib,
                  max_slowdown=args.max_slowdown,
                  case_clicks=sum(line.startswith("click ") for line in script),
                  fragments=[p for p, _ in pieces],
                  caveats={f"W{x:02}":g["specs"][x][3] for x in ids},
                  proof="Planned inputs only. A null replay cannot provide physical readings.")
    out.mkdir(parents=True, mode=0o700, exist_ok=True)
    for name, data in [(batch+".case", script), (batch+".fragment", script[len(header):]), *pieces]:
        (out/name).write_text(lines(data), encoding="utf-8")
    (out/(batch+".plan.json")).write_text(json.dumps(result, indent=2, ensure_ascii=False)+"\n")
    print(f"{out}/{batch}.case {len(rows)-start} rows {result['script_steps']} steps "
          f"{result['case_clicks']} clicks")


def parse(spec, legal, cast):
    chosen = [cast(x.strip()) for x in spec.split(",")]
    if len(set(chosen)) != len(chosen) or any(x not in legal for x in chosen):
        raise ValueError(f"Select unique entries from {list(legal)}")
    return chosen


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--batch", default="all")
    p.add_argument("--output", type=Path, default=root/"measured")
    p.add_argument("--ids", default="1,2,3,4,5,6,7,8,9,10")
    p.add_argument("--scales", default="1,10,100")
    p.add_argument("--phases", default="Cold,Warm,Mixed")
    p.add_argument("--profile")
    p.add_argument("--revision")
    p.add_argument("--owner")
    p.add_argument("--seed-id")
    p.add_argument("--memory-mib", type=int)
    p.add_argument("--max-slowdown", type=float)
    p.add_argument("--previous", type=Path, help="Prior plan on this same saved profile")
    p.add_argument("--showoff", action="store_true", help="Begin in Showoff even for a partial first batch")
    p.add_argument("--ci", action="store_true", help="Null rehearsal with the same controls and no inventory background load")
    args = p.parse_args()
    previous = json.loads(args.previous.read_bytes()) if args.previous else {}
    if args.ci and args.previous:
        p.error("CI rehearsals require a fresh scratch HOME")
    args.revision = args.revision or previous.get("revision")
    if not args.revision:
        p.error("Provide the exact input --revision")
    if not args.profile:
        args.profile = previous.get("profile") or (
            ("CI null rehearsal" if args.ci else "Unverified Park candidate") + " | " + args.revision)
    args.owner = args.owner or previous.get("owner") or "Workspace 110 operator"
    args.seed_id = args.seed_id or previous.get("seed_id") or (
        "CI null rehearsal, no inventory seed required. Mixed 100000 retained occurrences."
        if args.ci else "Require seed 0x0019, 500000 receipts, 1000000 postings. Mixed 100000 retained occurrences.")
    if args.memory_mib is None:
        args.memory_mib = previous.get("memory_mib", 8192)
    if args.max_slowdown is None:
        args.max_slowdown = previous.get("max_slowdown", 1.25)
    if not 1 <= args.memory_mib <= 99999999 or not 0 < args.max_slowdown < 1e11 or len(str(args.max_slowdown)) > 12:
        p.error("Invalid memory or slowdown ceiling")
    ids = parse(args.ids, range(1,11), int)
    scales = parse(args.scales, (1,10,100), int)
    chosen = parse(args.phases, phases, str.title)
    if chosen != [phase for phase in phases if phase in chosen]:
        p.error("Select phases in Cold,Warm,Mixed order")
    plan(args, args.batch, ids, scales, chosen, previous)


if __name__ == "__main__":
    main()
