"""Verify real Stage submissions, presentation receipts and owner effects."""
import sys

HEADLESS = ("software", "intel")

(SERIAL, TARGET, LATCH, SUBMIT, FLIP, SHOWN, CPU, LATE, CONTINUOUS, PASSES,
 COVERED, GPU_DONE, TURN, GPU, LIMITED, SCENE, INSTANCES) = range(17)


def require(test, why):
    if not test:
        raise ValueError(why)


def percentile(values, pct=95):
    values = sorted(values)
    if values:
        return values[(len(values)*pct+99)//100-1]
    return None


def deadlines(rows, expected):
    # A second attempt for one target cannot replace a skipped refresh.
    targets = {r[TARGET] for r in rows if r[TARGET]}
    met = {r[TARGET] for r in rows if r[TARGET] and r[SHOWN] and not r[LATE] and r[SCENE]}
    due = max(expected,len(targets))
    return dict(expected=due,targets=len(targets),skipped=due-len(targets),on_time=len(met),
                on_time_ratio=len(met)/due,scene_draws=sum(int(r[SCENE]) for r in rows))


def active_presses(clicks, movement, rows):
    # The first acknowledgement can be an overlay. Require a new actual
    # laboratory submission containing this button's changed sample as well.
    before,after = movement["before"],movement["after"]
    require(not before["activations"] and len(after["activations"])==len(clicks),
            "Missing or repeated native activation")
    samples = []
    previous = prior_turn = 0
    for i,(press,activation) in enumerate(zip(clicks,after["activations"])):
        fired,requested,drawn,turn,paint = activation
        begin = press["stage_ns"]
        stop = clicks[i+1]["stage_ns"] if i+1<len(clicks) else movement["end_ns"]
        require(press["output"]==0 and begin<=fired<=paint<stop and turn>prior_turn
                and 0<requested==drawn<after["samples"],
                "Missing or wrong owner sample after Next step")
        frame = next((r for r in rows if r[SERIAL]>previous and r[SCENE]
                      and r[PASSES] and r[COVERED]>=press["seq"] and r[TURN]>=turn
                      and max(paint,press["answered_ns"])<=r[SUBMIT]<stop
                      and r[SUBMIT]<=r[FLIP]<=r[SHOWN]<stop),None)
        require(frame,"No presented controller scene for this press")
        previous,prior_turn=frame[SERIAL],turn
        samples.append([press["seq"],turn,previous,frame[FLIP]-begin,frame[SHOWN]-begin])
    return samples


def screen(path):
    # Independent headless readback. Each mirrored horizontal interval loses
    # red, each downwards interval gains green and its blue frame index stays fixed.
    from PIL import Image
    with Image.open(path) as raw:
        require(raw.size == (1920,1080),"Wrong headless output size")
        pic = raw.convert("RGB")
    matches = []
    for y in range(140,880,38):
        for x in range(200,1660,47):
            r,g,b = pic.getpixel((x,y))
            right,down = pic.getpixel((x+24,y)),pic.getpixel((x,y+24))
            if (r-right[0] >= 10 and down[1]-g >= 10
                    and abs(right[1]-g) <= 2 and abs(down[0]-r) <= 2
                    and abs(right[2]-b) <= 2 and abs(down[2]-b) <= 2):
                matches.append(b)
    require(len(matches) > 200, "No large mirrored generated frame on the headless output")
    require(max(matches.count(b) for b in set(matches)) > len(matches)*0.9,"Mixed picture indices")
    return dict(mirrored_regions=len(matches),single_frame=True)


def changed(before,after,visible):
    # Compare camera pixels only, excluding the caption, slider and buttons.
    from PIL import Image, ImageChops
    import math
    x,y,width,height = visible
    region = math.ceil(x),math.ceil(y),math.floor(x+width),math.floor(y+height)
    with Image.open(before) as a, Image.open(after) as b:
        require(a.size==b.size==(1920,1080),"Wrong native screenshot dimensions")
        delta = ImageChops.difference(a.crop(region).convert("RGB"),b.crop(region).convert("RGB"))
    moved = sum(max(rgb)>16 for rgb in delta.getdata())
    require(moved>0,"Camera did not change on screen")
    return dict(changed_pixels=moved,region=region)


def media(plan, start, end, rows, device, summary):
    mode = plan["mode"]
    s, probe = end["session"], end["probe"]
    require(start["oversize_refused"] and start["rgba_bytes"]==49_766_400,"Invalid RGBA admission")
    require(s["state"]=="ended" and s["source"]=="generated-v1" and s["audio"]=="private"
            and s["playback"] is None and not s["retained"],"Source failed or escaped the private route")
    require(end["released"]==1 and end["idle"]=="idle" and end["workers"]==0,"Incomplete Square release")
    require(s["settings"]["size"]==[1920,1080] and s["settings"]["frames"]==600
            and s["settings"]["max_age_ms"]==(500 if plan["host"]=="software" else 50),"Wrong source clock")
    require(probe["mode"]==mode and probe["slots_after_revoke"]==[0]*4,"Revoked slot survived")
    require(int(s["passes"])==600 and all(int(s[k])==0 for k in ("gaps","expired_events","refused","max_skew_ns")),
            "Lost input, skew, expired event or duplicate processing")
    audit = end["pulse_audit"]
    pulses = audit["deliveries"]
    summary["pulse_audit"] = audit
    require(probe["pulse_edges"] == audit["receipts"] == 5
            and end["karma"] == {"deliveries":5,"applied":5,"exact":True}
            and audit["pulses"] == audit["hits"] == "5"
            and [p["index"] for p in pulses] == [30, 150, 270, 390, 510]
            and [p.get("sequence") for p in pulses] == list(range(1, 6))
            and all(p.get("committed") is True and p["status"] == "committed" and p["effects"] == 1
                    and 0 <= p["after_capture_ns"] < s["settings"]["max_age_ms"] * 1_000_000
                    and p["execution_ns"] > 0 for p in pulses),
            f"Each pulse needs one ordered, committed Rule effect. Counters and receipts {audit}")
    require(all(s[k] is None for k in ("score","score_until_ns","pulses")),
            "Expired score projection remained readable")
    require(probe["extra_queue_refused"]==(mode=="multiple"),"Unexpected preview admission")
    require(probe["shared_auxiliary"]==(600 if mode=="multiple" else 0),"Auxiliary sample copy or gap")
    pool = probe["pool"]
    vi,vo,ai,ao = pool["peak_slots"]
    frame_bytes = 1920*1080*4
    require(vi==ai==ao==1 and 1<=vo<=3 and pool["peak_bytes"]==(vi+vo)*frame_bytes+(ai+ao)*3200,
            "Wrong in-flight slot accounting")
    require(pool["photo_bytes"]==16 and pool["audio_bytes"]==6*3200
            and int(s["reserved_bytes"])==start["rgba_bytes"]+pool["photo_bytes"]+pool["audio_bytes"]
            and probe["decoder_readback_bytes"]==0,"Unexpected extra frame or readback")
    require(device["upload_bytes_after_release"]==0,"Stage retained an upload slot after release")
    if mode=="hidden":
        require(not any(device.values()),"Hidden preview reserved Stage storage")
    else:
        require(device["texture_payload_bytes"]==frame_bytes and device["row_bytes"]==1920*4
                and device["peak_upload_bytes"]==3*frame_bytes and 1<=device["peak_queued"]<=3,
                "Wrong Stage texture, upload memory or queue depth")
    for route in ("private_audio","video"):
        c = s[route]
        require(int(c["published"])==600 and int(c["skipped"])==int(c["gaps"])==0 and c["peak_depth"]<=1,
                "Ordered media loss")
    require(s["preview"]["peak_depth"]<=2 and max(probe["peak_slots_at_result"])<=3,"Slot budget exceeded")
    samples = probe["results"]
    require([r[0] for r in samples]==list(range(600)),"Processing gap or duplicate")
    origin = samples[0][1] - 1_000_000_000//60
    for n,captured,done in samples:
        require(captured == origin+(n+1)*1_000_000_000//60 and captured<=done, "Capture clock drift")
    completions = [done-captured for _,captured,done in samples]
    require(max(completions)==int(s["max_capture_to_completion_ns"])
            and percentile(completions)==int(s["p95_capture_to_completion_ns"])
            and max(completions)<s["settings"]["max_age_ms"]*1_000_000,
            "Invalid completion clock or expired result")
    frames = {r[SERIAL]:r for r in rows}
    displayed = probe["presentations"]
    require(len(displayed)==int(s["host_presentations"]), "Missing presentation record")
    require(int(s["staged_bytes"])==frame_bytes*(len(displayed)+int(s["uploads_without_presentation"])),
            "Unaccounted upload or presentation")
    times, delays, timely, within = [], [], set(), 0
    previous = -1
    for i,out,serial,at in displayed:
        f = frames.get(serial)
        require(previous < i < 600 and out==0 and f and f[SHOWN]==at and f[PASSES]>0,
                "Wrong display, unconfirmed frame or duplicate host receipt")
        previous = i
        _,captured,done = samples[i]
        require(done <= at, "Negative presentation time")
        times.append(at-captured)
        delays.append(at-done)
        if at-captured <= 50_000_000:
            within += 1
            if not f[LATE] and f[TARGET]:
                timely.add(f[TARGET])
    require(within==int(s["presented_within_50_ms"]),"Counter mismatch for presented frames")
    if displayed:
        require(percentile(times)==int(s["p95_capture_to_host_presentation_ns"])
                and percentile(delays)==int(s["p95_completion_to_host_presentation_ns"]),
                "Inconsistent media percentiles")
        # Include every attempt within the active stream. A dropped picture
        # still consumed Stage time even when it earned no presentation credit.
        first,last=displayed[0][2],displayed[-1][2]
        cpu = [r[CPU] for r in rows if first<=r[SERIAL]<=last]
        require(cpu and all(t>0 for t in cpu),"Missing Stage CPU during media presentation")
        summary.update(cpu_p50_ns=percentile(cpu,50),cpu_frames=len(cpu))
        if summary["measured"] and summary["cpu_p50_ns"]>1_000_000:
            summary["misses"].append("media median Stage CPU over 1 ms")
    if mode=="hidden":
        require(not displayed and int(s["staged_bytes"])==0,"A hidden Square uploaded a picture")
    elif mode=="stalled":
        require(probe["stall_index"] is not None and int(s["preview"]["skipped"])>0 and vo==3,
                "Missing stalled preview or replacement")
    else:
        require(displayed,"No Square presentation")
        if summary["measured"]:
            if len(timely)<594:
                summary["misses"].append("fewer than 594 of 600 pictures met distinct display deadlines")
            if percentile(times)>50_000_000:
                summary["misses"].append("capture to presentation over 50 ms")
    summary.update(passes=600,pulses=5,displayed=len(times),on_time=len(timely),within_50ms=within,
                   capture_to_completion_p95_ns=percentile(completions),
                   completion_to_display_p95_ns=percentile(delays),capture_to_display_p95_ns=percentile(times),
                   staged_bytes=int(s["staged_bytes"]),reserved_bytes=int(s["reserved_bytes"]),pool=pool,stage=device,
                   stage_drops=int(s["stage_drops"]),upload_wait_ns=int(s["wait_for_upload_ns"]),
                   uploads_without_presentation=int(s["uploads_without_presentation"]),
                   queue_peak=s["preview"]["peak_depth"],preview_skipped=int(s["preview"]["skipped"]),
                   slots_after_revoke=probe["slots_after_revoke"],aux_shared=probe["shared_auxiliary"])


def process_memory(result,summary):
    raw = result["process_memory"]
    audits = [s["detail"] for s in result["steps"] if s["step"]=="resources"]
    require(len(audits)==2,"Missing process baseline or final audit")
    before,after = [a["status"]["rss_kib"] for a in audits]
    peak,child = raw["process_peak_kib"],raw["child_peak_kib"]
    pressure = raw["pressure"]
    require(before>0 and after>0 and peak and peak>0 and child is not None
            and raw["gpu_peak_active_bytes"]>=raw["gpu_active_bytes"]>=0
            and raw["gpu_peak_active_bytes"]>0,"Missing Linux process or GPU high water mark")
    require(all(pressure[k]==0 for k in ("active","reserved_bytes","reserved_cores",
                "reserved_tasks","late_releases")),"Worker leases or late releases after trial")
    # RUSAGE_CHILDREN covers reaped child processes. The launcher's cgroup
    # peak, where available, has different scope. Never add these together.
    summary["memory"] = dict(baseline_kib=before,final_kib=after,peak_kib=peak,
        peak_growth_kib=max(0,peak-before),remaining_growth_kib=after-before,
        child_peak_kib=child,worker=pressure,gpu_peak_active_bytes=raw["gpu_peak_active_bytes"],
        gpu_baseline_kib=audits[0]["gpu"]["stage_kib"],gpu_final_kib=audits[-1]["gpu"]["stage_kib"])
    if peak>8192*1024:
        summary["misses"].append("application high water mark over 8192 MiB")


def memory(plan,samples,summary):
    warm = plan["warm_opens"]
    require(warm==4 and len(plan["studies"])==10 and len(samples)==21,
            "Expected one baseline and ten complete open/close pairs")
    require(samples[0]["host"]["pressure"]["admissions"]==0 and samples[0]["views"]==0
            and samples[0]["scale"]==[0]*4,
            "Memory trial began with prior worker activity or a mounted view")
    # The Laboratory shelf mounts behavior_detail's lamp camera alongside the
    # Geist timeline. LayerMemory counts RGBA, depth, and a half-size overlay.
    cameras = [(480,240),(720,384)]
    target_bytes = sum(8*w*h+4*((w+1)//2)*((h+1)//2) for w,h in cameras)
    opened,closed = samples[1::2],samples[2::2]
    for i,(a,b) in enumerate(zip(opened,closed),1):
        worlds,world_bytes,slots,targets = a["scale"]
        require(a["views"]==1 and worlds==1 and world_bytes>0 and slots==len(cameras)
                and targets==target_bytes, f"Wrong mounted scene in pair {i}: {a['scale']}")
        require(b["views"]==0 and b["scale"]==[0]*4,
                f"Retained scene after closing pair {i}: {b['scale']}")
        for sample in (a,b):
            host = sample["host"]
            p = host["pressure"]
            require(p["admissions"]==i and p["peak_active"]==1 and not sample["children_running"]
                    and all(p[k]==0 for k in ("active","reserved_bytes","reserved_cores","reserved_tasks",
                                              "late_releases","refused","cancellations")),
                    f"Unexpected worker count or incomplete release in pair {i}")
            require(0<host["child_peak_kib"]<=1024*1024 and 0<p["peak_reserved_bytes"]<=1024**3
                    and (p["peak_worker_bytes"] is None or 0<p["peak_worker_bytes"]<=1024**3),
                    f"Missing worker RSS or exceeded job ceiling in pair {i}")
            require(sample["sample"]["rss_kib"]>0 and sample["sample"]["content"]
                    and sample["gpu_committed_bytes"]>0 and host["gpu_active_bytes"]>0,
                    f"Missing process or GPU accounting in pair {i}")
    plateau = {}
    for state,series in (("open",opened),("closed",closed)):
        values = {
            "rss_kib":[s["sample"]["rss_kib"] for s in series],
            "heap_kib":[s["sample"]["heap_in_use_kib"] for s in series],
            "gpu_active_bytes":[s["host"]["gpu_active_bytes"] for s in series],
            "gpu_committed_bytes":[s["gpu_committed_bytes"] for s in series],
            "drm_resident_kib":[s["sample"]["gpu_resident_kib"] for s in series],
            "row_nodes":[s["sample"]["content"]["row_nodes"] for s in series],
            "items":[s["sample"]["content"]["items"] for s in series],
            "fds":[s["fds"] for s in series],
        }
        plateau[state]={}
        for metric,seq in values.items():
            early,late = max(seq[:warm]),max(seq[warm:])
            plateau[state][metric]=dict(samples=seq,warm_max=early,mixed_max=late,
                                        ratio=late/early if early else None)
            if metric in {"rss_kib","gpu_active_bytes","gpu_committed_bytes"} and late*4>early*5:
                summary["misses"].append(f"{state} {metric} exceeds 1.25x warm maximum")
            if state=="closed" and metric in {"row_nodes","items","fds"} and late>early:
                summary["misses"].append(f"{metric} above the warm maximum after closing")
    summary.update(warm_opens=warm,studies=plan["studies"],plateau=plateau)


def workflow(plan,detail,rows,presses,summary):
    info = detail["info"]
    count = 4 if plan["short"] else 100
    copies = info["admitted"]
    require(info["requested"]==plan["copies"] and copies==min(plan["copies"],info["limit"]//info["peak_per_copy"])
            and copies>0 and info["rejected_instances"]==((copies+1)*info["peak_per_copy"]
                if copies<plan["copies"] else 0),"Wrong comparison population or missing refusal")
    if plan["study"]=="board":
        require((info["main"],info["alternate"],info["samples"])==("Rerouted board","Original board",1),
                "Not the before and after board views")
    table = {f[SERIAL]:f for f in rows}
    phases = {}
    prior_turn = prior_serial = prior_seq = 0
    for name,n in (("cold",2),("warm",count),("mixed",count)):
        operations = detail[name]
        require(len(operations)==n,"Wrong count of "+name+" view changes")
        targets,cpu,flips,displays,work = set(),[],[],[],[]
        for i,(begin,turn,serial,done,side,instances,triangles) in enumerate(operations):
            clicks = [p for p in presses if begin<=p["stage_ns"]<=done]
            require(len(clicks)==1,"Expected exactly one press per view change")
            p = clicks[0]
            f = table[serial]
            require(turn>prior_turn and serial>prior_serial and p["seq"]>prior_seq
                    and f[PASSES] and f[SCENE] and f[COVERED]>=p["seq"] and f[TURN]>=turn
                    and f[TARGET] and f[CPU]>0 and f[SHOWN] and f[FLIP]>=p["stage_ns"]
                    and f[SHOWN]>=p["stage_ns"],"Missing submitted, confirmed comparison frame")
            require(side==int(i%2==0) and instances==f[INSTANCES] and instances>0
                    and instances%copies==0 and triangles>0 and triangles%copies==0,
                    "Wrong board, view, instance count or triangle workload")
            if i==0:
                first = p["stage_ns"]
            prior_turn,prior_serial,prior_seq = turn,serial,p["seq"]
            if not f[LATE]:
                targets.add(f[TARGET])
            cpu.append(f[CPU])
            flips.append(f[FLIP]-p["stage_ns"])
            displays.append(f[SHOWN]-p["stage_ns"])
            work.append([instances,triangles])
        require(work==work[:2]*(n//2),"Changed workload inside a fixed comparison")
        last = table[prior_serial][SHOWN]
        phases[name]=dict(first_ns=first,last_ns=last,elapsed_ns=last-first,workloads=work[:2],
                          presses=n,distinct_on_time=len(targets),cpu_p50_ns=percentile(cpu,50),
                          flip_p95_ns=percentile(flips),visible_p95_ns=percentile(displays))
        if summary["measured"] and name!="cold":
            if len(targets)*100<n*99:
                summary["misses"].append(name+" comparisons under 99% distinct on-time targets")
            if phases[name]["cpu_p50_ns"]>1_000_000 or phases[name]["flip_p95_ns"]>33_000_000:
                summary["misses"].append(name+" comparison CPU or press budget")
    warm,mixed = phases["warm"],phases["mixed"]
    require(warm["workloads"]==mixed["workloads"] and warm["last_ns"]<mixed["first_ns"],
            "Warm and Mixed did not use the same ordered view changes")
    load = detail["load"]
    require(load["population"]==100000 and load["setup_ns"]>0 and load["period_ns"]==50_000_000
            and load["cache_hits"]==0,"Expected indexed, uncached regional work")
    overlapped = total = 0
    prior = 0
    for due,started,finished,visited,members,size in load["queries"]:
        require(warm["last_ns"]<due<=started<finished and started>=prior and visited>0
                and members==64 and 0<size<=32768,"Invalid comparison query or baseline contamination")
        prior = finished
        if mixed["first_ns"]<=started and finished<=mixed["last_ns"]:
            overlapped += 1
            total += size
    require(overlapped>0,"No real regional query completed during the measured Mixed interval")
    ratio = mixed["elapsed_ns"]/warm["elapsed_ns"]
    summary.update(requested=plan["copies"],admitted=copies,study=plan["study"],
                   views=[info["alternate"],info["main"]],phases=phases,mixed_over_warm=ratio,
                   overlapped_queries=overlapped,overlapped_bytes=total,missed_queries=load["missed"])
    if summary["measured"] and ratio>1.25:
        summary["misses"].append("mixed view changes exceeded 1.25 times warm elapsed time")


def measure(plan, result, usage):
    mode = plan["mode"]
    require(result["case"]=="ws110_geist_"+plan["name"].replace("-","_") and result["passed"]
            and result["steps_run"]==result["steps_total"], "Native case did not complete")
    headless = plan["host"] in HEADLESS
    require(plan["host"] in (*HEADLESS,"niri","park") and
            result["ws110_host"]==("headless" if headless else "nested"), "Wrong host")
    require(not headless or plan["short"], "Headless output is for functional rehearsals only")
    measured = not headless and not plan["short"]
    gpu = result["host"]["display_device"]
    require(gpu and gpu["name"] and gpu["device_type"]!="none","No Vulkan device")
    allocations = result["host"]["display_allocations"]
    owners = {a["owner"]:a for a in allocations}
    require(owners and len(owners)==len(allocations)
            and all(a["peak_bytes"]>=a["bytes"] and a["allocations"]>=a["count"] for a in allocations),
            "Incomplete GPU owner totals")
    if plan["host"]=="software":
        require("llvmpipe" in gpu["name"].lower(),"Software rehearsal did not use Lavapipe")
    elif measured or plan["host"]=="intel":
        # Check the actual Stage device. Selecting an ICD alone cannot prove
        # that the integrated Tiger Lake GPU rendered the captured image.
        require(gpu.get("vendor_id")==0x8086 and gpu.get("device_id")==0x9a49
                and gpu["device_type"]=="INTEGRATED_GPU" and "1165G7" in plan["cpu"]
                and 14*1024**2<=plan["total_kib"]<=17*1024**2,"Not the reference laptop")
    summary = dict(case=plan["name"],host=plan["host"],mode=mode,measured=measured,
                   reference=measured and plan["host"]=="park",peak_kib=usage["peak_kib"],misses=[])
    trace = result["scripted_press"]
    require(len(trace["outputs"])==1 and trace["traces"]<trace["capacity"],"Input trace gap")
    output = trace["outputs"][0]
    rows = output["data"]
    require(rows and len(rows)==output["total"] and len({r[SERIAL] for r in rows})==len(rows),
            "Missing or overwritten frame evidence")
    require(result["output_traces"]["uninterrupted"], "Host interruption")
    screen_info = result["output_traces"]["outputs"][0]
    require([screen_info["width"],screen_info["height"]]==[1920,1080] and screen_info["scale"]==1,
            "Wrong display dimensions")
    period = output["period_ns"]
    if measured:
        require(abs(period-16_666_667)<60_000, "Expected a 60 Hz display")
        if usage["peak_kib"]>8192*1024:
            summary["misses"].append("peak process memory over 8192 MiB")
    summary.update(period_ns=period,gpu=gpu["name"],driver=gpu["driver_version"],
                   vendor_id=gpu.get("vendor_id"),device_id=gpu.get("device_id"),device_type=gpu["device_type"],
                   allocation_counts={a["owner"]:a["allocations"] for a in allocations},
                   owner_peaks={a["owner"]:a["peak_bytes"] for a in allocations},
                   gpu_throttled_frames=sum(int(r[LIMITED]) for r in rows),
                   gpu_p95_ns=percentile(r[GPU] for r in rows if r[GPU]))
    steps = result["steps"]
    process_memory(result,summary)

    def matches(command):
        return [s["detail"] for s in steps if s["step"]==f'place "display/{command}"']

    def one(command):
        details = matches(command)
        require(len(details)==1,"Expected one "+command)
        return details[0]

    rest = [s["detail"] for s in steps if s["step"].startswith("settle ")][-1]
    summary["rest"] = bool(rest["rest"] and not any(x[-1] for x in rest["outputs"]))
    if not summary["rest"]:
        summary["misses"].append("continuous source or missing rest after release")

    if mode in ("motion","live","proxy","workflow"):
        scales = matches("scale")
        require(len(scales)==2,"Need camera bounds before and after")
        for scale in scales:
            x,y,w,h = scale["camera"]
            left,top,width,height = scale["visible"]
            require(0<=left<left+width<=1920.001 and 0<=top<top+height<=1080.001
                    and left<=x+w/2<=left+width and top<=y+h/2<=top+height,
                    "Camera center clipped by the panel")
        summary.update(camera=scales[-1]["camera"],visible=scales[-1]["visible"])
        if mode=="workflow" and plan["study"]=="board":
            require(all(abs(a-b)<0.1 for key in ("camera","visible")
                        for a,b in zip(scales[0][key],scales[1][key])),
                    "The board moved or scrolled during the pixel comparison")

    if mode in ("motion","live"):
        m = one(mode)
        info = m["after"]
        requested,admitted = info["requested"],info["admitted"]
        peak,limit = info["peak_per_copy"],info["limit"]
        require(requested==plan["copies"] and 0<admitted==min(requested,limit//max(1,peak)),
                "Incorrect number of admitted scenes")
        require(info["rejected_instances"]==((admitted+1)*peak if admitted<requested else 0),
                "No owner refusal above declared capacity")
        if mode=="live":
            owner = m["owner"]
            enabled = plan["side"]=="enabled"
            require(owner and owner["roles"]==admitted and owner["enabled"]==enabled
                    and owner["warm_batches"]==(25 if plan["short"] else 500)
                    and owner["batches"]==(100 if plan["short"] else 3000),
                    "Incomplete live controller series")
            require((owner["events"]>0)==enabled and (owner["peak_angle_rad"]>0)==enabled,
                    "Live policy or passive release did not reach the expected hinge")
            if measured and (owner["missed"] or owner["stale"]):
                summary["misses"].append("missed 20 ms owner boundary or stale display sample")
            summary["owner"] = owner
        else:
            require(m["owner"] is None,"Playback ran a live controller")
            summary["final_samples"]=info["final_samples"]-m["before"]["final_samples"]
            if measured:
                require(summary["final_samples"]>0,"Timeline never reached its final scene")
        start,end = m["start_ns"],m["end_ns"]
        clicks = [p for p in trace["samples"] if start<=p["stage_ns"]<end]
        expected = 4 if plan["short"] else 120
        require(len(clicks)==m["issued"]==expected and m["after"]["presses"]-m["before"]["presses"]==expected,
                "Not all scripted presses reached the actual control")
        require(len({p["seq"] for p in clicks})==expected,"Duplicate input receipt")
        if measured:
            require(all(p["flip_ns"] and p["presented_ns"] for p in clicks),"Missing input-to-frame evidence")
        latencies = [p["flip_ns"]-p["stage_ns"] for p in clicks if p["flip_ns"]]
        require(latencies and min(latencies)>=0,"Invalid press latency")
        scenes = active_presses(clicks,m,rows)
        held = info["held_for_input"]-m["before"]["held_for_input"]
        require(0<=held<=m["expected_frames"]-m["skipped"],"Invalid held playback count")
        summary.update(scene_flips=scenes,scene_flip_p95_ns=percentile(s[3] for s in scenes),
                       scene_visible_p95_ns=percentile(s[4] for s in scenes),held_for_input=held)
        views = [v for v in matches("scale")[-1]["views"] if v["size"]==[720,384]]
        require(len(views)==1 and views[0]["frames"]>1 and views[0]["triangles"]>0,"No submitted moving view")
        cpu = [r[CPU] for r in rows if start<=r[LATCH]<end and r[CPU]]
        require(cpu,"Missing Stage CPU")
        interval = [r for r in rows if start<=r[TARGET]<end]
        metrics = deadlines(interval,m["expected_frames"])
        require(metrics["scene_draws"]>0,"No measured scene draws")
        require(all(info["instances_min"]<=r[INSTANCES]<=info["instances_max"]
                    and r[INSTANCES]%admitted==0 for r in interval if r[SCENE]),"Wrong rendered scale")
        summary.update(**metrics,planned_frames=m["expected_frames"],
                       presses=len(clicks),matched=len(latencies),p95_ns=percentile(latencies),
                       requested=requested,admitted=admitted,limit=limit,rejected_instances=info["rejected_instances"],
                       study=plan["study"],views=[info["main"],info["alternate"]],
                       cpu_p50_ns=percentile(cpu,50),skipped_requests=m["skipped"],
                       triangles=[m["after"]["triangles_min"],m["after"]["triangles_max"]],
                       scale_memory=matches("scale")[-1]["memory"],side=plan["side"])
        if measured:
            if summary["on_time_ratio"]<0.99:
                summary["misses"].append("under 99% distinct on-time scene targets")
            if summary["cpu_p50_ns"]>1_000_000:
                summary["misses"].append("median Stage CPU over 1 ms")
            if summary["p95_ns"]>33_000_000:
                summary["misses"].append("press to flip over 33 ms")
            if summary["scene_flip_p95_ns"]>33_000_000:
                summary["misses"].append("press to changed scene flip over 33 ms")
    elif mode=="proxy":
        p = one("proxy")
        require(p["hits"]==len(p["requests"])-1==(2 if plan["short"] else 100),"Missing cache hits")
        require(p["population"]==plan["population"] and p["bytes"]<=32768 and p["tokens"]<=33024,
                "Wrong context size")
        times = []
        for ix,(restore,start,_,turn) in enumerate(p["requests"]):
            stop = p["requests"][ix+1][0] if ix+1<len(p["requests"]) else 2**64
            require(any(restore<=r[TURN]<turn and r[SHOWN] and r[SCENE] and r[INSTANCES]!=64 for r in rows),
                    "Missing restoration")
            shown = next((r[SHOWN] for r in rows if turn<=r[TURN]<stop and r[SCENE]
                          and r[SHOWN] and r[INSTANCES]==64),None)
            require(shown and shown>=start and shown-start<1_000_000_000,"No fresh proxy presentation")
            times.append(shown-start)
        require(any(v["instances"]==64 for v in matches("scale")[-1]["views"]),"Wrong proxy geometry")
        summary.update(cold_ns=times[0],hits=p["hits"],p95_ns=percentile(times[1:]),bytes=p["bytes"])
        if measured and summary["p95_ns"]>100_000_000:
            summary["misses"].append("cached proxy over 100 ms")
    elif mode=="adoption":
        clicks = [s for s in steps if s["step"]=='click button "Keep result"']
        markers = matches("adoption")
        require(len(clicks)==len(markers)==(3 if plan["short"] else 101),"Incomplete adoption series")
        times = []
        for step,marker in zip(clicks,markers):
            presses = [p for p in trace["samples"] if step["t_start_ns"]<=p["stage_ns"]<step["t_end_ns"]+100_000_000]
            require(len(presses)==1,"Missing or ambiguous adoption press")
            press = presses[0]
            at = next((r[SHOWN] for r in rows if r[TURN]>=marker["turn"] and r[COVERED]>=press["seq"]
                       and r[SHOWN] and r[PASSES]),None)
            require(at and at>=press["stage_ns"],"Unpresented adoption acknowledgement")
            times.append(at-press["stage_ns"])
        summary.update(cold_ns=times[0],p95_ns=percentile(times[1:]),adoptions=len(times))
    elif mode=="workflow":
        workflow(plan,one("workflow"),rows,trace["samples"],summary)
    elif mode=="memory":
        memory(plan,matches("memory"),summary)
    elif mode=="requirements":
        clicks = [s["detail"]["at"] for s in steps if s["step"].startswith("click ")]
        require(clicks and all(0<=x<1920 and 0<=y<1080 for x,y in clicks),
                "Missing or off-screen UI control press")
        summary.update(clicks=len(clicks),focus_assertions=sum(s["step"].endswith(" focused") for s in steps),
                       frames=len(rows),presented=sum(bool(r[SHOWN]) for r in rows))
        require(summary["presented"],"No UI frame reached the host")
    elif mode=="idle":
        baseline,idle = one("control"),one("idle")
        def delta(case):
            return [b-a for a,b in zip(case["initial"],case["final"])]
        require(idle["over_limit_refused"] and idle["active_at_due"]==1000
                and idle["idle_evaluations"]==idle["kernel_wakes"]==idle["remaining"]==0,
                "Greeting demand or release mismatch")
        summary.update(control=delta(baseline),armed=delta(idle),wall_ns=idle["wall_ns"])
        if measured and any(a>b for a,b in zip(summary["armed"],summary["control"])):
            summary["misses"].append("extra frontend wakes or frames over idle control")
    else:
        device = result["host"]["display_media"]
        media(plan,one("start"),one("end"),rows,device,summary)
        if mode!="hidden":
            require(summary["owner_peaks"].get("window_uploads",0)>=device["peak_upload_bytes"]
                    and summary["owner_peaks"].get("window_copies",0)>=device["texture_payload_bytes"],
                    "Stage upload or texture is missing from the Vulkan allocation ledger")
    return summary


def aggregate(results):
    cases = {r["case"]:r for r in results}
    misses = [f"{r['case']}: {m}" for r in results for m in r["misses"]]
    if len(cases)!=len(results):
        misses.append("Repeated trial name")
    added = []
    for r in results:
        if r.get("side")=="passive" and r["case"].removesuffix("passive")+"enabled" not in cases:
            misses.append(r["case"]+": missing matched enabled scene")
        if r.get("side")=="enabled":
            passive = cases.get(r["case"].removesuffix("enabled")+"passive")
            if not passive or passive.get("side")!="passive":
                misses.append(r["case"]+": missing matched passive scene")
                continue
            if any(passive[k]!=r[k] for k in ("mode","host","study","admitted","requested","presses","planned_frames","measured")):
                misses.append(r["case"]+": unequal comparison fixtures")
                continue
            extra = r["cpu_p50_ns"]-passive["cpu_p50_ns"]
            added.append(extra)
            if r["measured"] and extra>1_000_000:
                misses.append(r["case"]+": extra Stage CPU over 1 ms")
    return dict(cases=results,misses=misses,worst_added_cpu_ns=max(added,default=None),
                lowest_on_time_ratio=min((r["on_time_ratio"] for r in results if "side" in r),default=None),
                worst_cpu_p50_ns=max((r["cpu_p50_ns"] for r in results if "cpu_p50_ns" in r),default=None),
                worst_scene_flip_p95_ns=max((r["scene_flip_p95_ns"] for r in results if "side" in r),default=None),
                worst_press_p95_ns=max((r["p95_ns"] for r in results if "side" in r),default=None))


if __name__ == "__main__":
    require(sys.argv[1:]==["--self-test"],"Expected --self-test")
    assert percentile(range(1,101))==95 and percentile([4,1,2,3],50)==2
    def row(target,late=False,shown=1,scene=True):
        values = [0]*17
        values[TARGET],values[LATE],values[SHOWN],values[SCENE] = target,late,shown,scene
        return values
    sample = deadlines([row(1),row(1),row(2,True),row(3,shown=0),row(4,scene=False)],5)
    assert sample["on_time"]==1 and sample["targets"]==4 and sample["skipped"]==1
    assert deadlines([row(1,True),row(1)],1)["on_time_ratio"]==1
