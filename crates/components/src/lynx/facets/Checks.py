import sys
from pathlib import Path

import bpy
import numpy as np

scene = bpy.context.scene
assert set(bpy.data.scenes.keys()) == {"White", "Ghost", "Black"}
rig = bpy.data.objects["Lynx Rig"]
cat = bpy.data.objects["White"]
assert tuple(rig.scale) == (1.0, 1.0, 1.0)
assert len(rig.data.bones) == 74
assert len(cat.data.vertices) == 1143
assert len(cat.data.polygons) == 2178
assert sum(item.value for item in cat.data.attributes["Whiskers"].data) == 96
assert all(len(face.vertices) == 3 for face in cat.data.polygons)
assert sum(face.material_index == 1 for face in cat.data.polygons) == 32
strips = rig.animation_data.nla_tracks[0].strips
assert [int(s.frame_start) for s in strips] == [1, 73, 145, 169, 201, 237, 309, 345, 407, 451]
walk = strips[-1].action
assert len(walk["Contacts"]) == 11
assert len(walk["Travel in metres"]) == 407
assert np.all(np.diff(walk["Travel in metres"]) > 0.0)
for clip in strips:
    assert clip.action is not None and clip.action.slots
for variant in bpy.data.scenes:
    obj = variant.objects[variant.name]
    assert obj.data == cat.data
    assert obj.modifiers["Motion"].object == rig
    assert obj.modifiers["Ground"].show_viewport
    assert variant.frame_end == 856 and variant.render.fps == 24
    assert (variant.frame_preview_start, variant.frame_preview_end) == (507, 796)
assert cat.data.shape_keys.animation_data
path = Path(sys.argv[sys.argv.index("--") + 1])
vertices = np.empty((len(cat.data.vertices), 3), dtype="<f4")


def points(frame):
    scene.frame_set(int(frame), subframe=frame - int(frame))
    mesh = cat.evaluated_get(bpy.context.evaluated_depsgraph_get()).data
    mesh.vertices.foreach_get("co", vertices.ravel())
    assert np.isfinite(vertices).all()
    assert np.min(vertices[:, 2]) >= -1.0e-6
    return vertices


def paw_contacts():
    position = np.array([tuple(v.co) for v in cat.data.vertices])
    return [
        ((position[:, 0] * side) > 0.0) & ((position[:, 1] * axis) > 0.0) & (position[:, 2] < 0.065)
        for axis in (-1, 1)
        for side in (1, -1)
    ]


with path.open("wb") as out:
    pads = paw_contacts()
    traces = []
    shoulder = {}
    last = older = None
    for i in range(1, scene.frame_end + 1):
        p = points(i)
        out.write(p.tobytes())
        settling = 201 <= i <= 406
        landing = 191 <= i <= 199 or 438 <= i <= 449
        for side in ("_L", "_R"):
            bones = rig.pose.bones
            turn = bones["latissimus" + side].matrix.to_quaternion()
            if side in shoulder:
                assert abs(shoulder[side].dot(turn)) > 0.90, (side, i, "shoulder flip")
            shoulder[side] = turn
            if 145 <= i <= 168 or i >= 451:
                wrist = bones["carpus" + side].head
                forearm = wrist - bones["radius" + side].head
                hand = bones["forepaw" + side].head - wrist
                limit = 56 if i <= 168 else 72
                assert np.degrees(forearm.angle(hand)) < limit, (i, side, "wrist overfold")
            if settling or landing:
                drop = bones["humerus" + side].head.z - bones["radius" + side].head.z
                assert drop > 0.04, (side, i, "folded elbow", drop)
        if settling:
            assert sum(p[mask, 2].min() < 0.001 for mask in pads) >= 2, (i, "lost support")
            if older is not None:
                accel = np.linalg.norm(p - 2 * last + older, axis=1)
                assert accel.max() < 0.03, (i, "pose snapped", accel.max())
            older, last = last, p.copy()
        if scene.frame_preview_start <= i <= scene.frame_preview_end:
            traces.append([p[mask, 2].min() for mask in pads])
    traces = np.array(traces)
    assert traces.min(axis=1).max() < 0.001
    for foot in traces.T:
        assert foot.max() > 0.04
        assert np.count_nonzero((foot[1:] < 0.001) & (foot[:-1] >= 0.001)) in (9, 10, 11)
    for offset in (-0.5, 0.0, 0.5):
        a = points(507 + offset).copy()
        b = points(797 + offset)
        assert np.max(abs(a - b)) < 0.00003
print("Validated three styles, ten clips, paw support, elbows, shoulders and the loop seam")
