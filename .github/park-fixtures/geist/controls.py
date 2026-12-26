"""CI-only negative controls for the evidence reader. No window or subprocess."""
import hashlib
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest

sys.path.insert(0,str(Path(__file__).resolve().parent))
import park_report
import run
import requirements
import verify


def frame(n):
    t = 1_000_000_000+n*16_666_667
    return [n+1,t,t-2_000_000,t-1_000_000,t,t+16_666_667,250_000,False,True,
            1,n+1,t-500_000,n+1,400_000,False,True,50]


def trace(mode):
    plan = dict(name=mode,mode=mode,host="software",study="room",side="enabled",copies=10,short=True)
    rows = [frame(i) for i in range(120)]
    presses = [dict(seq=i,output=0,stage_ns=rows[i][verify.LATCH],answered_ns=rows[i][verify.SUBMIT],
                    flip_ns=rows[i][verify.FLIP],
                    presented_ns=rows[i][verify.SHOWN]) for i in (15,45,75,105)]
    data = dict(case=f"ws110_geist_{mode}",passed=True,steps_run=3,steps_total=3,ws110_host="headless",
                host=dict(display_device=dict(name="llvmpipe",device_type="CPU",driver_version=1),
                          display_allocations=[dict(owner="arena",allocations=1,count=1,peak_bytes=32,bytes=32)]),
                scripted_press=dict(traces=4,capacity=8192,samples=presses,
                                    outputs=[dict(total=120,data=rows,period_ns=16_666_667)]),
                output_traces=dict(uninterrupted=True,outputs=[dict(width=1920,height=1080,scale=1)]))
    after = dict(requested=10,admitted=10,peak_per_copy=5,limit=16384,rejected_instances=0,
                 instances_min=5*10,instances_max=5*10,triangles_min=240,triangles_max=240,
                 main="With behavior",alternate="Ordinary room",presses=4,final_samples=1)
    live = dict(roles=10,enabled=True,warm_batches=25,batches=100,events=1000,peak_angle_rad=0.02)
    after.update(samples=120,held_for_input=0,activations=[[p["stage_ns"]+1,i,i,i+1,p["stage_ns"]+2]
                                         for p in presses for i in [p["seq"]]])
    movement = dict(before=dict(presses=0,final_samples=0,activations=[],held_for_input=0),after=after,start_ns=900_000_000,end_ns=3_100_000_000,
                    issued=4,expected_frames=120,skipped=0,owner=live if mode=="live" else None)
    scale = dict(memory=[1,1000,1,1024],camera=[100,100,720,384],visible=[100,100,720,384],
                 views=[dict(size=[720,384],frames=120,triangles=240)])
    data.update(steps_run=6,steps_total=6,process_memory=dict(process_peak_kib=1000,child_peak_kib=400,
                gpu_active_bytes=24,gpu_peak_active_bytes=32,
                pressure=dict(reserved_bytes=0,reserved_cores=0,reserved_tasks=0,active=0,late_releases=0)))
    data["steps"] = [dict(step=f'place "display/{mode}"',detail=movement),
                     dict(step='place "display/scale"',detail=scale.copy()),
                     dict(step='place "display/scale"',detail=scale),
                     dict(step="settle 10",detail=dict(rest=True,outputs=[[1920,1080,16_666_667,False]]))]
    data["steps"].extend(dict(step="resources",detail=dict(status=dict(rss_kib=n),gpu=dict(stage_kib=20)))
                         for n in (500,700))
    return plan,data,dict(peak_kib=1000)


class Controls(unittest.TestCase):
    def test_intel_is_headless_only_and_uses_private_pixel_scripts(self):
        settings=dict(host="intel",short=True,isolated=True,socket=None)
        self.assertIsNone(run.parent_socket(SimpleNamespace(**settings)))
        for option in (dict(socket="wayland-0"),dict(short=False),dict(isolated=False)):
            with self.assertRaises(SystemExit):
                run.parent_socket(SimpleNamespace(**(settings|option)))
        args=SimpleNamespace(suite="all",study=None,scale=None,repetition=None,short=True)
        for trial in run.plans(args):
            def script(host):
                return run.case(dict(trial,host=host,short=True))
            self.assertEqual(script("intel"),script("software"))
            self.assertNotIn('snapshot "',script("niri"))
            self.assertNotIn('snapshot "',script("park"))
            if trial["mode"] in ("proxy","single") or trial.get("study")=="board":
                self.assertIn('snapshot "',script("intel"))

    def test_intel_checks_actual_device_and_refuses_timing(self):
        plan,data,usage=trace("live")
        plan.update(host="intel",cpu="i7-1165G7",total_kib=16*1024**2)
        with self.assertRaises(ValueError):
            verify.measure(plan,data,usage)  # Lavapipe fallback
        gpu=data["host"]["display_device"]
        gpu.update(name="Intel Iris Xe",device_type="INTEGRATED_GPU",vendor_id=0x8086,device_id=0x9a49)
        evidence=verify.measure(plan,data,usage)
        self.assertFalse(evidence["reference"] or evidence["measured"])
        self.assertEqual((evidence["vendor_id"],evidence["device_id"]),(0x8086,0x9a49))
        for obj,key,value in ((gpu,"device_type","CPU"),(gpu,"vendor_id",0),(gpu,"device_id",1),
                              (plan,"short",False),(plan,"cpu","unrelated"),(data,"ws110_host","nested")):
            old,obj[key]=obj[key],value
            with self.assertRaises(ValueError):
                verify.measure(plan,data,usage)
            obj[key]=old

    def test_warm_mixed_before_after(self):
        rows = [frame(i*6) for i in range(10)]
        presses = [dict(seq=r[verify.COVERED],stage_ns=r[verify.SUBMIT]) for r in rows]
        swaps = [[r[verify.LATCH],r[verify.TURN],r[verify.SERIAL],r[verify.SHOWN],int(i%2==0),50,200]
                 for i,r in enumerate(rows)]
        start = rows[6][verify.TARGET]
        load = dict(population=100000,setup_ns=1234,period_ns=50_000_000,cache_hits=0,missed=0,
                    queries=[[start,start+1,start+2,100,64,12000]])
        info = dict(requested=10,admitted=10,limit=16384,peak_per_copy=5,rejected_instances=0,
                    main="Rerouted board",alternate="Original board",samples=1)
        detail = dict(cold=swaps[:2],warm=swaps[2:6],mixed=swaps[6:],load=load,info=info)
        plan = dict(copies=10,short=True,study="board")
        def check():
            summary=dict(measured=False)
            verify.workflow(plan,detail,rows,presses,summary)
            return summary["mixed_over_warm"]
        self.assertEqual(check(),1.)
        for owner,key,bad in ((load,"cache_hits",1),(load["queries"][0],3,0),
                (load["queries"][0],0,rows[3][verify.TARGET]),(swaps[5],6,300),
                (rows[3],verify.SHOWN,0),(rows[7],verify.COVERED,0)):
            previous,owner[key]=owner[key],bad
            with self.assertRaises(ValueError):
                check()
            owner[key]=previous
        load["queries"]=[]
        with self.assertRaises(ValueError):
            check()

    def test_memory_pairs_and_releases(self):
        plan = next(run.plans(SimpleNamespace(suite="memory",study=None)))
        script = run.case(dict(plan,host="software"))
        self.assertEqual(script.count('place "display/memory"'),21)
        self.assertEqual(script.count('click button "Remove this Castle from the workspace"'),10)
        def sample(i):
            views = i%2
            p = dict(admissions=(i+1)//2,peak_active=1,reserved_bytes=0,reserved_tasks=0,reserved_cores=0,
                     peak_reserved_bytes=1024**3,peak_worker_bytes=None,active=0,late_releases=0,
                     refused=0,cancellations=0)
            return dict(host=dict(pressure=p,child_peak_kib=400,gpu_active_bytes=64),
                        scale=[1,512,2,3525120] if views else [0]*4,views=views,gpu_committed_bytes=1024,
                        sample=dict(rss_kib=1000,content=dict(row_nodes=4,items=views),
                                    heap_in_use_kib=120,gpu_resident_kib=256),children_running=False,fds=20)
        samples = [sample(i) for i in range(21)]
        def check():
            summary = dict(misses=[])
            verify.memory(plan,samples,summary)
            return summary["misses"]
        self.assertEqual(check(),[])
        samples[20]["sample"]["rss_kib"]=1251
        self.assertTrue(check())
        samples[20]["sample"]["rss_kib"]=1250
        self.assertEqual(check(),[])
        for owner,key,value in ((samples[0]["scale"],1,512),(samples[1]["scale"],2,1),
                (samples[3]["scale"],3,3525121),(samples[5]["scale"],0,2),
                (samples[10],"views",1),(samples[12]["scale"],3,4),
                (samples[14]["scale"],1,512),(samples[15]["host"],"child_peak_kib",0),
                (samples[19]["host"]["pressure"],"reserved_bytes",1),
                (samples[20]["host"]["pressure"],"admissions",9)):
            previous,owner[key] = owner[key],value
            with self.assertRaises(ValueError):
                check()
            owner[key] = previous

    def test_mandatory_order_and_nested_no_capture(self):
        cases = list(run.plans(SimpleNamespace(suite="requirements")))
        self.assertEqual(cases[0]["fixture"],"protein-filter")
        plan = dict(cases[0],host="park")
        script = run.case(plan)
        paints = [s for s in script.splitlines() if s.endswith(" painted")]
        self.assertEqual(len(paints),8)
        self.assertEqual(paints.count('expect button "Text contains" painted'),2)
        self.assertIn('expect button "Kind" ringed',script)
        self.assertTrue(script.index('expect button "Kind" painted')<script.index('type "plain"'))
        steps = [dict(step=s,detail=dict(skipped="this host gives no picture")) for s in paints]
        data = dict(steps=steps)
        self.assertFalse(requirements.readback(plan,data,None,None)["pixels_checked"])
        steps[-1]["detail"]["crop"]="should-not-be-present.png"
        with self.assertRaises(ValueError):
            requirements.readback(plan,data,None,None)
        steps.pop()
        with self.assertRaises(ValueError):
            requirements.readback(plan,data,None,None)

    def test_mandatory_paint_requires_real_pixels(self):
        def make(name,ids,count):
            steps = [dict(step="expect label painted",detail=dict(pixels=20)) for _ in range(count)]
            return dict(case=name,rules=[dict(id=x) for x in ids],steps=steps,passed=True,
                        steps_run=count,steps_total=count)
        cases = [make(requirements.MANDATORY,("protein-readable-text","protein-laboratory"),4),
                 make(requirements.GEOMETRY[0],("edit-panel-geometry",),2),
                 make(requirements.GEOMETRY[1],(),2)]
        report = dict(suite="edit",host="headless",stopped=False,passed=3,total=3,failed=0,cases=cases)
        requirements.check_suite(report)
        with self.assertRaises(ValueError):
            requirements.check_suite(dict(report,cases=cases[::-1]))
        cases[0]["steps"][1]["detail"]=dict(skipped="this host gives no picture")
        with self.assertRaises(ValueError):
            requirements.check_suite(report)

    def test_nix_library_selection(self):
        with tempfile.TemporaryDirectory() as folder:
            base = Path(folder)
            ld = base/"nix-ld"
            ld.mkdir()
            selected = [base/"i686",base/"native"]
            for kind,root in enumerate(selected,1):
                libs = root/"lib"
                libs.mkdir(parents=True)
                for name in ("libvulkan.so.1","libfontconfig.so.1","libxkbcommon.so.0","libwayland-client.so.0"):
                    (libs/name).write_bytes(b"\x7fELF"+bytes([kind,1])+bytes(12)+b"\x3e\x00")
            expected = selected[1]/"lib"
            (ld/"libinput.so.10").write_bytes((expected/"libvulkan.so.1").read_bytes())
            self.assertEqual(run.nix_libraries("soname libinput.so.10",selected,[ld]),[ld,expected])
            with self.assertRaises(SystemExit):
                run.nix_libraries("soname libmissing.so.1",selected,[ld])
            with self.assertRaises(SystemExit):
                run.nix_libraries("soname ../libinput.so.10",selected,[ld])

    def test_artifact(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            revision = "d"*40
            lines = []
            build = "measure\n"+"".join(f"script {digest}  {name}\n" for digest,name in run.runner_digests())
            for name,data in (("revision",revision),("build",build),("lince","dummy")):
                (root/name).write_text(data)
                lines.append(hashlib.sha256(data.encode()).hexdigest()+"  "+name)
            (root/"SHA256SUMS").write_text("\n".join(lines))
            run.verify_bundle(root,revision)
            with self.assertRaises(SystemExit):
                run.verify_bundle(root,"e"*40)
            (root/"lince").write_text("changed")
            with self.assertRaises(SystemExit):
                run.verify_bundle(root,revision)
            (root/"lince").write_text("dummy")
            bad = build.replace("verify.py","other.py")
            (root/"build").write_text(bad)
            lines[1] = hashlib.sha256(bad.encode()).hexdigest()+"  build"
            (root/"SHA256SUMS").write_text("\n".join(lines))
            with self.assertRaises(SystemExit):
                run.verify_bundle(root,revision)

    def test_population_pairs(self):
        args = SimpleNamespace(suite="live",study=None,scale=None,repetition=None,short=False)
        trials = list(run.plans(args))
        self.assertEqual(len(trials),2*3*5*2)
        for a,b in zip(trials[::2],trials[1::2]):
            self.assertEqual((a["side"],b["side"]),("passive","enabled"))
            self.assertTrue(all(a[k]==b[k] for k in ("mode","study","copies","rep")))
        args.suite = "all"
        cases = list(run.plans(args))
        self.assertEqual(len(cases),375)
        self.assertEqual(len(cases),len(set(c["name"] for c in cases)))
        self.assertTrue(all('data "shared-scene"' in run.case(dict(c,host="park",short=False)) for c in cases))

    def test_resume_preserves_pairs_and_skips_finished_cases(self):
        args = SimpleNamespace(suite="all",study=None,scale=None,repetition=None,short=False)
        trials = list(run.plans(args))
        for index,trial in enumerate(trials):
            first = index - int(trial.get("side")=="enabled")
            self.assertEqual(run.remaining(trials,trial["name"]),trials[first:])
        with self.assertRaises(ValueError):
            run.remaining(trials,"missing")

    def test_park_report_retains_the_worst_repetition_and_isolates_segments(self):
        args = SimpleNamespace(suite="all",study=None,scale=None,repetition=None,short=False)
        plans = {p["name"]: p for p in run.plans(args)}
        rows = []
        for name,p in plans.items():
            row = dict(case=name,misses=[],mode=p["mode"],host="park",measured=True,reference=True)
            if "side" in p:
                row.update(study=p["study"],side=p["side"],admitted=p["copies"],requested=p["copies"],
                           presses=120,planned_frames=3600,on_time_ratio=1.,p95_ns=1000,
                           scene_flip_p95_ns=2000,scene_visible_p95_ns=3000,
                           cpu_p50_ns=10000 + (p["rep"] if p["side"]=="enabled" else 0))
            rows.append(row)
        full = park_report.reconcile(plans,[("one",rows[:-2],[]),("two",rows[-2:],[])])
        self.assertEqual((full["covered"],full["complete_pairs"],full["issues"]),(375,165,[]))
        self.assertEqual(len(full["worst_by_study_and_scale"]),33)
        self.assertEqual(full["worst_by_study_and_scale"]["live-swing-100"]["added_cpu_ns"],
                         dict(value=5,case="live-swing-100-5-enabled"))
        split = park_report.reconcile(plans,[("one",rows[:-1],[]),("two",rows[-1:],[])])
        self.assertEqual(split["complete_pairs"],164)
        self.assertEqual(split["pending"],[r["case"] for r in rows[-2:]])
        self.assertTrue(split["issues"])
        retry = park_report.reconcile(plans,[("one",rows[:-1],[dict(case=rows[-1]["case"],error="timeout")]),
                                             ("two",rows[-2:],[])])
        self.assertEqual(retry["covered"],375)
        self.assertIn(dict(segment="one",case=rows[-1]["case"],error="timeout"),retry["issues"])

    def test_park_reader_checks_raw_data_and_rejects_offscreen_results(self):
        _,data,usage = trace("idle")
        data.update(ws110_host="nested")
        data["host"]["display_device"].update(name="Intel",device_type="INTEGRATED_GPU",
                                               vendor_id=0x8086,device_id=0x9a49)
        idle = dict(initial=[1,2,3],final=[1,2,3],over_limit_refused=True,active_at_due=1000,
                    idle_evaluations=0,kernel_wakes=0,remaining=0,wall_ns=60_000_000_000)
        data["steps"][:3] = [dict(step=f'place "display/{s}"',detail=idle) for s in ("control","idle")]
        data["steps_run"] = data["steps_total"] = len(data["steps"])
        usage["exit"] = 0
        machine = dict(cpu="i7-1165G7",total_kib=16*1024**2,revision="a"*40,host="park",
                       short=False,headless=False,build="fixture",digests="digest")
        plan = dict(name="idle",mode="idle",host="park",short=False,revision=machine["revision"],
                    cpu=machine["cpu"],total_kib=machine["total_kib"])
        metrics = verify.measure(plan,data,usage)
        with tempfile.TemporaryDirectory() as path:
            folder = Path(path)
            trial = folder / "idle"
            trial.mkdir()
            for name in ("build","digests"):
                (folder / ("build" if name=="build" else "SHA256SUMS")).write_text(machine[name])
            run.write(folder / "machine.json",machine)
            run.write(folder / "summary.json",dict(cases=[dict(metrics,elapsed_ns=100)],failures=[],
                                                   misses=[],started_ns=1,finished_ns=101))
            for name,value in [("usage",usage),("plan",plan),("result",data),("metrics",metrics)]:
                run.write(trial / (name+".json"),value)
            def report():
                return park_report.collect([folder],folder,machine["revision"])
            self.assertEqual(report()["covered"],1)
            data["steps"][1]["detail"]["active_at_due"] = 999
            run.write(trial / "result.json",data)
            with self.assertRaisesRegex(ValueError,"Greeting demand"):
                report()
            run.write(folder / "machine.json",dict(machine,host="intel",short=True,headless=True))
            with self.assertRaisesRegex(ValueError,"Wrong host"):
                report()

    def test_missing_or_duplicate_press(self):
        for duplicate in (False,True):
            args = trace("motion")
            self.assertEqual(verify.measure(*args)["on_time"],120)
            presses = args[1]["scripted_press"]["samples"]
            presses.pop()
            if duplicate:
                presses.append(presses[0])
            with self.assertRaises(ValueError):
                verify.measure(*args)

    def test_press_waits_for_actual_owner_and_camera(self):
        args=trace("motion")
        movement=args[1]["steps"][0]["detail"]
        rows=args[1]["scripted_press"]["outputs"][0]["data"]
        first=verify.measure(*args)
        self.assertEqual(first["scene_flips"][0][2],rows[15][verify.SERIAL])
        rows[15][verify.SCENE]=False
        delayed=verify.measure(*args)
        self.assertEqual(delayed["scene_flips"][0][2],rows[16][verify.SERIAL])
        self.assertGreater(delayed["scene_flip_p95_ns"],first["scene_flip_p95_ns"])
        activation=movement["after"]["activations"][0]
        for key,value in ((2,0),(3,0),(4,0)):
            prior,activation[key]=activation[key],value
            with self.assertRaises(ValueError):
                verify.measure(*args)
            activation[key]=prior
        for row in rows[16:45]:
            row[verify.SCENE]=False
        with self.assertRaises(ValueError):
            verify.measure(*args)

    def test_partial_series_retains_failure_evidence(self):
        row=verify.measure(*trace("live"))
        enabled=dict(row,case="live-enabled")
        passive=dict(row,case="live-passive",side="passive")
        self.assertEqual(verify.aggregate([passive,enabled])["misses"],[])
        for partial in ([enabled],[passive],[passive,dict(enabled,admitted=2)]):
            evidence=verify.aggregate(partial)
            self.assertEqual(evidence["cases"],partial)
            self.assertTrue(evidence["misses"])

    def test_paused_playback_keeps_late_and_coalesced_presentations_out(self):
        args = trace("motion")
        movement = args[1]["steps"][0]["detail"]
        movement["after"]["held_for_input"] = 4
        rows = args[1]["scripted_press"]["outputs"][0]["data"]
        for row in rows[105:109]:
            row[verify.SCENE] = False
        measured = verify.measure(*args)
        self.assertEqual((measured["held_for_input"],measured["on_time"],measured["expected"]),(4,116,120))
        for row in rows[109:]:
            row[verify.SHOWN] = movement["end_ns"]
        with self.assertRaises(ValueError):
            verify.measure(*args)
        args = trace("live")
        actual = args[1]["steps"][0]["detail"]["after"]["activations"]
        actual[1][3] = actual[0][3]
        with self.assertRaises(ValueError):
            verify.measure(*args)

    def test_wrong_clock_or_scene(self):
        args = trace("live")
        summary = verify.measure(*args)
        self.assertFalse(summary["reference"])
        data = args[1]
        for key in ("batches","events","roles","peak_angle_rad"):
            owner = data["steps"][0]["detail"]["owner"]
            previous,owner[key] = owner[key],0
            with self.assertRaises(ValueError):
                verify.measure(*args)
            owner[key] = previous
        data["scripted_press"]["outputs"][0]["data"][32][verify.INSTANCES] = 49
        with self.assertRaises(ValueError):
            verify.measure(*args)

    def test_visible_camera(self):
        args = trace("live")
        args[1]["steps"][2]["detail"]["visible"] = [100,100,720,50]
        with self.assertRaises(ValueError):
            verify.measure(*args)

    def test_unmeasured_cap(self):
        plan,data,usage = trace("motion")
        plan["copies"] = 100
        after = data["steps"][0]["detail"]["after"]
        after.update(requested=100,peak_per_copy=5,limit=53)
        with self.assertRaises(ValueError):
            verify.measure(plan,data,usage)
        after["rejected_instances"] = 55
        self.assertEqual(verify.measure(plan,data,usage)["admitted"],10)

    def test_media(self):
        start = dict(oversize_refused=True,rgba_bytes=49_766_400)
        plan = dict(mode="multiple",host="software")
        rows = [frame(i) for i in range(600)]
        captures = [1_000_000_000+i*1_000_000_000//60 for i in range(1,601)]
        for row,at in zip(rows,captures):
            row[verify.SHOWN] = at+20_000_000
        probe = dict(mode="multiple",slots_after_revoke=[0]*4,pulse_edges=5,extra_queue_refused=True,
                     shared_auxiliary=600,decoder_readback_bytes=0,peak_slots_at_result=[0,1,0,1],
                     pool=dict(peak_slots=[1,1,1,1],peak_bytes=16_595_200,audio_bytes=19_200,photo_bytes=16),
                     results=[[i,at,at+1_000_000] for i,at in enumerate(captures)],
                     presentations=[[i,0,i+1,row[verify.SHOWN]] for i,row in enumerate(rows)])
        ordered = dict(published=600,skipped=0,gaps=0,peak_depth=1)
        session = dict(state="ended",source="generated-v1",audio="private",playback=None,retained=False,
                       settings=dict(size=[1920,1080],frames=600,max_age_ms=500),passes=600,gaps=0,
                       expired_events=0,refused=0,max_skew_ns=0,score=None,score_until_ns=None,pulses=None,
                       reserved_bytes=49_785_616,private_audio=ordered,video=ordered,preview=ordered,
                       max_capture_to_completion_ns=1_000_000,p95_capture_to_completion_ns=1_000_000,
                       host_presentations=600,staged_bytes=8_294_400*600,uploads_without_presentation=0,
                       presented_within_50_ms=600,p95_capture_to_host_presentation_ns=20_000_000,
                       p95_completion_to_host_presentation_ns=19_000_000,stage_drops=0,wait_for_upload_ns=0)
        deliveries = [dict(index=index, after_capture_ns=1_300_000, execution_ns=12_000_000,
                           sequence=i, committed=True, status="committed", effects=1)
                      for i, index in enumerate((30,150,270,390,510),1)]
        audit = dict(receipts=5, pulses="5", hits="5", deliveries=deliveries)
        end = dict(session=session,probe=probe,released=1,idle="idle",workers=0,
                   karma=dict(deliveries=5,applied=5,exact=True),pulse_audit=audit)
        device = dict(texture_payload_bytes=8_294_400,row_bytes=7680,peak_upload_bytes=24_883_200,
                      peak_queued=1,upload_bytes_after_release=0)
        summary = dict(measured=True,misses=[])
        args = plan,start,end,rows,device,summary
        verify.media(*args)
        self.assertEqual(summary["on_time"],600)
        self.assertEqual(summary["cpu_frames"],600)
        self.assertEqual(summary["cpu_p50_ns"],250000)
        self.assertEqual(summary["misses"],[])
        for row in rows[:301]:
            row[verify.CPU]=1_000_001
        with_slow_frames=dict(measured=True,misses=[])
        verify.media(*args[:-1],with_slow_frames)
        self.assertIn("media median Stage CPU over 1 ms",with_slow_frames["misses"])
        for row in rows[:301]:
            row[verify.CPU]=250000
        for obj,key,value in ((device,"upload_bytes_after_release",8_294_400),(probe,"pulse_edges",4),
                              (probe,"shared_auxiliary",599),(probe["pool"],"peak_slots",[1,4,1,1]),
                              (session,"pulses",5),(session,"gaps",1),(session,"staged_bytes",0),
                              (audit,"pulses","4"),(audit,"receipts",4),(audit,"hits","4"),
                              (deliveries[2],"index",150),(deliveries[3],"sequence",5),
                              (deliveries[4],"status","expired"),(deliveries[0],"effects",2),
                              (deliveries[1],"committed",False),(deliveries[2],"after_capture_ns",500_000_000),
                              (end["karma"],"applied",4),(rows[13],verify.SHOWN,0)):
            previous,obj[key] = obj[key],value
            with self.assertRaises(ValueError):
                verify.media(*args)
            obj[key] = previous


if __name__ == "__main__":
    unittest.main()
