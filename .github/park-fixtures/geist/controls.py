"""CI-only negative controls for the evidence reader. No window or subprocess."""
import hashlib
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest

sys.path.insert(0,str(Path(__file__).resolve().parent))
import run
import verify


def frame(n):
    t = 1_000_000_000+n*16_666_667
    return [n+1,t,t-2_000_000,t-1_000_000,t,t+16_666_667,250_000,False,True,
            1,n+1,t-500_000,n+1,400_000,False,True,50]


def trace(mode):
    plan = dict(name=mode,mode=mode,host="software",study="room",side="enabled",copies=10,short=True)
    rows = [frame(i) for i in range(120)]
    presses = [dict(seq=i,stage_ns=rows[i][verify.SUBMIT],flip_ns=rows[i][verify.FLIP],
                    presented_ns=rows[i][verify.SHOWN]) for i in (15,45,75,105)]
    data = dict(case=f"ws110_geist_{mode}",passed=True,steps_run=3,steps_total=3,ws110_host="headless",
                host=dict(display_device=dict(name="llvmpipe",device_type="CPU",driver_version=1)),
                scripted_press=dict(traces=4,capacity=8192,samples=presses,
                                    outputs=[dict(total=120,data=rows,period_ns=16_666_667)]),
                output_traces=dict(uninterrupted=True,outputs=[dict(width=1920,height=1080,scale=1)]))
    after = dict(requested=10,admitted=10,peak_per_copy=5,limit=16384,rejected_instances=0,
                 instances_min=5*10,instances_max=5*10,triangles_min=240,triangles_max=240,
                 main="With behavior",alternate="Ordinary room",presses=4)
    live = dict(roles=10,enabled=True,warm_batches=25,batches=100,events=1000,peak_angle_rad=0.02)
    movement = dict(before=dict(presses=0),after=after,start_ns=900_000_000,end_ns=3_100_000_000,
                    issued=4,expected_frames=120,skipped=0,owner=live if mode=="live" else None)
    scale = dict(memory=[1,1000,1,1024],views=[dict(size=[720,384],frames=120,triangles=240)])
    data["steps"] = [dict(step=f'place "display/{mode}"',detail=movement),
                     dict(step='place "display/scale"',detail=scale),
                     dict(step="settle 10",detail=dict(rest=True,outputs=[[1920,1080,16_666_667,False]]))]
    return plan,data,dict(peak_kib=1000)


class Controls(unittest.TestCase):
    def test_artifact(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            revision = "d"*40
            lines = []
            for name,data in (("revision",revision),("build","measure"),("lince","dummy")):
                (root/name).write_text(data)
                lines.append(hashlib.sha256(data.encode()).hexdigest()+"  "+name)
            (root/"SHA256SUMS").write_text("\n".join(lines))
            run.verify_bundle(root,revision)
            with self.assertRaises(SystemExit):
                run.verify_bundle(root,"e"*40)
            (root/"lince").write_text("changed")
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
        self.assertEqual(len(cases),len(set(c["name"] for c in cases)))
        self.assertTrue(all('data "shared-scene"' in run.case(dict(c,host="park",short=False)) for c in cases))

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

    def test_unmeasured_cap(self):
        plan,data,usage = trace("motion")
        plan["copies"] = 100
        after = data["steps"][0]["detail"]["after"]
        after.update(requested=100,peak_per_copy=5,limit=53)
        with self.assertRaises(ValueError):
            verify.measure(plan,data,usage)
        after["rejected_instances"] = 55
        self.assertEqual(verify.measure(plan,data,usage)["admitted"],10)


if __name__ == "__main__":
    unittest.main()
