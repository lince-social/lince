import struct
import sys
from pathlib import Path

import bpy
import numpy as np


def samples(obj, bones, radius, fraction):
    mesh = obj.data
    hair = radius == 0
    step = 3 if hair else 1
    xyz = np.empty((len(mesh.vertices), 3), np.float32)
    rgb = np.empty((len(mesh.vertices), 4), np.float32)
    mesh.vertices.foreach_get("co", xyz.ravel())
    mesh.color_attributes["Coat"].data.foreach_get("color_srgb", rgb.ravel())
    if hair:
        normals = np.empty((len(mesh.loops), 3), np.float32)
        mesh.corner_normals.foreach_get("vector", normals.ravel())
        if len(mesh.loops) != len(xyz) or any(len(f.vertices) != 3 for f in mesh.polygons):
            raise ValueError("Each guard hair needs its own triangle")
        tips = xyz[2::3] - xyz[::3]
        if np.abs(tips).max() >= 0.124:
            raise ValueError("Guard hair is too long")
    else:
        normals = np.empty_like(xyz)
        mesh.vertices.foreach_get("normal", normals.ravel())
    root = xyz[::step]
    if np.abs(root).max() >= 1:
        raise ValueError("Expected the lynx within one metre of its origin")
    records = np.zeros((len(root), 24), np.uint8)
    records[:, :6] = np.rint(root * 32767).astype("<i2").view(np.uint8)
    records[:, 6:9] = np.rint(normals[::step] * 127).astype(np.int8).view(np.uint8)
    if hair:
        records[:, 9:12] = np.rint(tips * 1024).astype(np.int8).view(np.uint8)
    records[:, 12:15] = np.rint(rgb[::step, :3].clip(0, 1) * 255)
    records[:, 15] = radius
    if hair:
        coal = np.empty(len(xyz), np.float32)
        mesh.attributes["Coal"].data.foreach_get("value", coal)
        chosen = np.random.default_rng(2444).random(len(root)) < coal[::step] * fraction
        records[chosen, 15] = 2
        down = np.empty_like(rgb)
        mesh.attributes["Down"].data.foreach_get("color_srgb", down.ravel())
        tone = 0.42 * down[::3, :3] + 0.34 * rgb[::3, :3] + 0.24 * rgb[2::3, :3]
        records[:, 12:15] = np.rint(tone.clip(0, 1) * 255)
    if obj.name == "Body":
        records[root[:, 2] < 0.09, 15] = 56
    if obj.name == "Face and ears":
        records[root[:, 1] < -0.54, 15] = 14
    groups = [bones.get(group.name) for group in obj.vertex_groups]
    for i, row in enumerate(records):
        weights = [(groups[g.group], g.weight) for g in mesh.vertices[step * i].groups
                   if groups[g.group] is not None and g.weight > 0]
        if not 1 <= len(weights) <= 4:
            raise ValueError(f"Check skin weights on {obj.name} vertex {step * i}")
        weights.sort(key=lambda pair: -pair[1])
        total = sum(w for _, w in weights)
        for j, (bone, weight) in enumerate(weights):
            row[16 + j] = bone
            row[20 + j] = round(weight * 255 / total)
        row[20] = 255 - sum(int(w) for w in row[21:])
    if radius == 1:
        edges = np.empty((len(mesh.edges), 2), np.int32)
        mesh.edges.foreach_get("vertices", edges.ravel())
        start, end = edges.T
        delta = xyz[end] - xyz[start]
        keep = np.linalg.norm(delta, axis=1) > 0.002
        records = records[start[keep]]
        records[:, 9:12] = np.rint(delta[keep] * 1024).astype(np.int8).view(np.uint8)
    return records.tobytes()


def export(path):
    scene = bpy.context.scene
    rig = bpy.data.objects["Lynx Rig"]
    bones = list(rig.pose.bones)
    indices = {bone.name: i for i, bone in enumerate(bones)}
    clips = ["Idle", "Walk", "Swat", "Jump", "Lie down", "Rest", "Get up", "Seated", "High swat"]
    starts = [scene.timeline_markers[name].frame for name in clips]
    starts.append(scene.frame_end + 1)
    if starts[0] != 1 or any(a >= b for a, b in zip(starts, starts[1:])):
        raise ValueError("Keep the nine motion markers in order, starting at frame 1")
    if scene.render.fps_base != 1 or not 1 <= len(bones) <= 256:
        raise ValueError("Expected an integer frame rate and at most 256 joints")
    objects = [("Body", 44), ("Face and ears", 29), ("Eyes", 9),
               ("Ear tufts and whiskers", 1), ("Guard hairs", 0)]
    nodes = bpy.data.node_groups["Winter silver • controls"].nodes
    strength, fraction, roughness = (
        nodes[key].outputs[0].default_value for key in ("Strength", "Eligible fraction", "Roughness")
    )
    tints = [c for key in ("Plum", "Violet") for c in nodes[key].outputs[0].default_value[:3]]
    geometry = [samples(bpy.data.objects[name], indices, width, fraction) for name, width in objects]
    for obj in scene.objects:
        if obj != rig:
            obj.hide_viewport = True
    inverse = [bone.bone.matrix_local.inverted() for bone in bones]
    tracks = np.empty((scene.frame_end, len(bones), 3, 4), dtype="<f4")
    for frame, pose in enumerate(tracks, 1):
        scene.frame_set(frame)
        for i, bone in enumerate(bones):
            pose[i] = (bone.matrix @ inverse[i])[:3]
    if not np.isfinite(tracks).all():
        raise ValueError("Non-finite pose")
    header = struct.pack("<4sHH10H8f", b"LYX2", len(bones), scene.render.fps, *starts,
                         strength, roughness, *tints)
    path.write_bytes(header + tracks.tobytes() + b"".join(geometry))
    print(f"{path.name}  {len(bones)} joints, {len(tracks)} poses, {sum(map(len, geometry)) // 24} samples")


if __name__ == "__main__":
    if not bpy.app.background:
        raise RuntimeError("Run this exporter in a background Blender process")
    dest = Path(sys.argv[sys.argv.index("--") + 1]) if "--" in sys.argv else Path(__file__).with_name("lynx.bin")
    export(dest)
