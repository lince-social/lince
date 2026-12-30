import sys
from pathlib import Path

import bpy
import numpy as np
from mathutils import Matrix


def load_motion(rig):
    here = Path(__file__).resolve().parent
    scope = {"__name__": "facets", "rig": rig}
    for script in [
        "../winter/Common.py",
        "../winter/Poses.py",
        "../winter/Kinematics.py",
        "../winter/Rig.py",
        "Motion.py",
    ]:
        path = here / script
        exec(compile(path.read_text(), str(path), "exec"), scope)
    return scope


def tangents(samples):
    result = np.zeros_like(samples)
    result[1:-1] = 0.5 * (samples[2:] - samples[:-2])
    return result


def reduce_channels(v, d, tol, hold):
    n, channels = v.shape
    keep = np.zeros_like(v, dtype=bool)
    keep[hold, :] = True
    order = np.arange(n)[:, None]
    cols = np.arange(channels)
    for _ in range(32):
        a = np.maximum.accumulate(np.where(keep, order, 0), axis=0)
        b = np.minimum.accumulate(np.where(keep, order, n - 1)[::-1], axis=0)[::-1]
        h = b - a
        x = (order - a) / np.maximum(h, 1)
        estimated = (
            v[a, cols]
            + (v[b, cols] - v[a, cols]) * x * x * (3.0 - 2.0 * x)
            + x * (1.0 - x) * h * ((1.0 - x) * d[a, cols] - x * d[b, cols])
        )
        error = np.abs(v - estimated) / tol
        if error.max(initial=0.0) <= 1.0:
            return keep
        worst = np.zeros_like(error)
        np.maximum.at(worst, (a, cols), error)
        keep |= (error > 1.0) & (error >= worst[a, cols])
    raise ValueError("Animation curve reduction failed")


def key_clip(m, action, label, n, rig):
    poses = m["animate"](label, n)
    all_poses = [
        m["local_pose"](v, m["pencil_angle"](label, j, n), steady_shoulder=True)
        for j, v in enumerate(poses)
    ]
    slot = action.slots.new("OBJECT", rig.name)
    layer = action.layers.new("Performance")
    bag = layer.strips.new(type="KEYFRAME").channelbag(slot, ensure=True)
    curves = []
    hold = [0, n]
    if label == "snow_walk":
        start = m["lead"]
        end = start + m["cycle"]
        hold.extend([start - 1, start, start + 1, end - 1, end, end + 1])
        action.pose_markers.new("Stride begin").frame = start + 1
        action.pose_markers.new("Stride end").frame = end + 1
        distance = m["advance"](np.arange(n + 1, dtype=float))
        action["Travel in metres"] = ((distance - distance[0]) * 0.001).tolist()
        action["Contacts"] = np.r_[m["origin_times"], m["cycle"]].tolist()
    if label == "seated":
        action.pose_markers.new("Hold seated").frame = 28
    if label in ("swat", "high_swat"):
        action.pose_markers.new("Strike").frame = 12 if label == "swat" else 23
    if label == "jump":
        action.pose_markers.new("Takeoff").frame = 11
        action.pose_markers.new("Landing").frame = 23
    for bone, prop in all_poses[0]:
        values = np.array([p[bone, prop] for p in all_poses])
        if prop == "rotation_quaternion":
            dot = np.sum(values[1:] * values[:-1], axis=1)
            values[1:] *= np.cumprod(np.where(dot < 0.0, -1.0, 1.0))[:, None]
            if np.mean(values[:, 0]) < 0.0:
                values *= -1.0
        default = {
            "location": (0.0,) * 3,
            "rotation_quaternion": (1.0, 0.0, 0.0, 0.0),
            "scale": (1.0,) * 3,
        }[prop]
        tolerance = {"location": 0.000073, "rotation_quaternion": 0.000156, "scale": 0.00029}[prop]
        if bone.startswith(
            (
                "haunch",
                "triceps",
                "latissimus",
                "shoulder",
                "breeches",
                "instep",
                "ear_",
                "pencil_",
                "crest_",
                "tail_",
                "elbow",
                "knee",
                "dewclaw",
                "heel",
                "thigh",
                "deltoid",
                "wrist",
            )
        ):
            tolerance *= 2.4
        for i, column in enumerate(values.T):
            if np.max(np.abs(column - default[i])) < tolerance * 0.35:
                continue
            curves.append((bone, prop, i, column, tolerance))
    points = np.column_stack([c[3] for c in curves])
    derivative = tangents(points)
    tolerance = np.array([c[4] for c in curves])
    keep = reduce_channels(points, derivative, tolerance, hold)
    for c, (bone, prop, i, value, epsilon) in enumerate(curves):
        curve = bag.fcurves.new(data_path=rig.pose.bones[bone].path_from_id(prop), index=i, group_name=bone)
        indices = np.flatnonzero(keep[:, c]) if np.ptp(value) > epsilon else np.array([0, n])
        x = indices + 1
        y = value[indices]
        slopes = derivative[indices, c]
        keys = curve.keyframe_points
        keys.add(len(indices))
        keys.foreach_set("co", np.column_stack([x, y]).astype(np.float32).ravel())
        for key in keys:
            key.interpolation = "BEZIER"
            key.handle_left_type = "FREE"
            key.handle_right_type = "FREE"
        gap = np.diff(x) / 3.0
        pre = np.r_[0.0, gap]
        post = np.r_[gap, 0.0]
        keys.foreach_set(
            "handle_left", np.column_stack([x - pre, y - slopes * pre]).astype(np.float32).ravel()
        )
        keys.foreach_set(
            "handle_right", np.column_stack([x + post, y + slopes * post]).astype(np.float32).ravel()
        )
        curve.update()
    print(label, n, len(curves), int(np.sum(keep)), flush=True)


def blinks(m, limit):
    shapes = bpy.data.meshes["Facets"].shape_keys
    if not shapes or "Blink" not in shapes.key_blocks:
        raise ValueError("Missing eyelid shape")
    shapes.animation_data_clear()
    eye = shapes.key_blocks["Blink"]
    values = m["eyelids"](np.arange(limit + 2, dtype=float))
    active = np.flatnonzero(values > 0.0)
    for index in np.unique(np.r_[1, active - 1, active, active + 1, limit]):
        eye.value = float(values[index])
        eye.keyframe_insert(data_path="value", frame=int(index), group="Eyelids")


def floor_contact():
    group = bpy.data.node_groups.new("Compress contact", "GeometryNodeTree")
    for direction in ("INPUT", "OUTPUT"):
        group.interface.new_socket(name="Geometry", in_out=direction, socket_type="NodeSocketGeometry")

    def node(kind, x, y):
        result = group.nodes.new(kind)
        result.location = x, y
        return result

    origin = node("NodeGroupInput", -540, 120)
    position = node("GeometryNodeInputPosition", -540, -80)
    floor = node("ShaderNodeVectorMath", -302, -80)
    floor.operation = "MAXIMUM"
    floor.inputs[1].default_value = (-100.0, -100.0, 0.0)
    move = node("GeometryNodeSetPosition", -61, 120)
    output = node("NodeGroupOutput", 180, 120)
    group.links.new(origin.outputs["Geometry"], move.inputs["Geometry"])
    group.links.new(position.outputs[0], floor.inputs[0])
    group.links.new(floor.outputs[0], move.inputs["Position"])
    group.links.new(move.outputs[0], output.inputs[0])
    for scene in bpy.data.scenes:
        obj = scene.objects[scene.name]
        old = obj.modifiers.get("Ground")
        if old:
            obj.modifiers.remove(old)
        modifier = obj.modifiers.new("Ground", "NODES")
        modifier.node_group = group


def rebuild(output):
    if not bpy.app.background or output.exists() or output.suffix != ".blend":
        raise ValueError("Use a new background output file")
    rig = bpy.data.objects["Lynx Rig"]
    m = load_motion(rig)
    clips = m["ranges"][:-1] + [("snow_walk", 451, m["finish"])]
    old = {s.action for t in rig.animation_data.nla_tracks for s in t.strips}
    rig.animation_data_clear()
    for action in old:
        action.use_fake_user = False
        if action.users == 0:
            bpy.data.actions.remove(action)
    for p in rig.pose.bones:
        p.rotation_mode = "QUATERNION"
        p.matrix_basis = Matrix.Identity(4)
    track = rig.animation_data_create().nla_tracks.new()
    track.name = "Taiga • motion"
    for label, start, n in clips:
        action = bpy.data.actions.new(label)
        key_clip(m, action, label, n, rig)
        st = track.strips.new(label, start, action)
        st.extrapolation = "NOTHING"
        action.use_fake_user = True
    final = 450 + m["finish"]
    blinks(m, final)
    floor_contact()
    for scene in bpy.data.scenes:
        scene.timeline_markers.clear()
        for label, start, _ in clips:
            scene.timeline_markers.new(label.replace("_", " ").capitalize(), frame=start)
        scene.render.fps = 24
        scene.frame_end = final
        scene.use_preview_range = True
        scene.frame_preview_end = 450 + m["lead"] + m["cycle"]
        scene.frame_preview_start = 451 + m["lead"]
        scene.sync_mode = "FRAME_DROP"
        scene.frame_set(524)
    bpy.data.orphans_purge(do_recursive=True)
    bpy.context.preferences.filepaths.save_version = 0
    output.parent.mkdir(parents=True, exist_ok=True)
    bpy.ops.wm.save_as_mainfile(filepath=str(output), compress=True)


if __name__ == "__main__":
    rebuild(Path(sys.argv[sys.argv.index("--") + 1]).resolve())
