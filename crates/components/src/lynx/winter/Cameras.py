import bpy, sys, math, os
from mathutils import Vector, Matrix
import numpy as np
from pathlib import Path

C, D = bpy.context, bpy.data
scene = C.scene


def aim(o, loc, to):
    o.location = loc
    o.rotation_euler = (Vector(to) - Vector(loc)).to_track_quat("-Z", "Y").to_euler()


def daylight():
    scene.camera = D.objects["Portrait"]
    scene.render.engine = "CYCLES"
    scene.cycles.samples = 12
    scene.cycles.use_adaptive_sampling = False
    scene.cycles.max_bounces = 4
    scene.cycles.diffuse_bounces = 1
    scene.cycles.glossy_bounces = 2
    scene.cycles.transparent_max_bounces = 6
    scene.cycles.use_denoising = False
    scene.render.resolution_percentage = 100
    scene.render.image_settings.file_format = "PNG"
    scene.render.film_transparent = False
    scene.view_settings.view_transform = "AgX"
    scene.view_settings.look = "AgX - Medium High Contrast"
    scene.view_settings.exposure = 0.1
    scene.view_settings.gamma = 1.0
    world = scene.world
    world.use_nodes = True
    g = world.node_tree
    g.nodes.clear()
    bg = g.nodes.new("ShaderNodeBackground")
    bg.inputs[0].default_value = (0.89, 0.923, 0.993, 1.0)
    bg.inputs[1].default_value = 0.493
    out = g.nodes.new("ShaderNodeOutputWorld")
    g.links.new(bg.outputs[0], out.inputs[0])
    lights = [
        ("Key", (-1.38, -1.85, 2.56), 120.0, 1.84, (1.0, 0.944, 0.884)),
        ("Sky", (1.89, -0.745, 2.01), 52.0, 2.21, (0.843, 0.913, 1.0)),
        ("Rim", (0.451, 1.28, 2.26), 97.0, 1.27, (0.899, 0.93, 1.0)),
    ]
    for name, loc, power, size, col in lights:
        obj = D.objects[name]
        obj.data.type = "AREA"
        obj.data.shape = "DISK"
        obj.data.size = size
        obj.data.energy = power
        obj.data.color = col
        aim(obj, loc, (0.0, -0.121, 0.43))
    ground = D.objects["Ground"]
    ground.hide_viewport = True
    ground.hide_render = False
    ground.scale = (16, 16, 16)
    mat = ground.data.materials[0]
    mat.use_nodes = True
    g = mat.node_tree
    g.nodes.clear()
    surf = g.nodes.new("ShaderNodeBsdfPrincipled")
    surf.inputs["Base Color"].default_value = (0.242, 0.263, 0.274, 1.0)
    surf.inputs["Roughness"].default_value = 0.91
    out = g.nodes.new("ShaderNodeOutputMaterial")
    g.links.new(surf.outputs[0], out.inputs[0])
    for scr in D.screens:
        for area in scr.areas:
            if area.type == "VIEW_3D":
                v = area.spaces.active
                v.overlay.show_overlays = False
                v.shading.type = "MATERIAL"
                v.shading.color_type = "VERTEX"
                v.region_3d.view_location = (0.0, -0.055, 0.40)
                v.region_3d.view_distance = 1.31
                v.region_3d.view_rotation = Vector((-0.43, -1.0, 0.132)).to_track_quat("Z", "Y")
                v.region_3d.view_perspective = "ORTHO"


def match(v, w, h, off=(0.0, 0.0, 0.421)):
    scene.camera = D.objects["Portrait"]
    zoom, yaw, angle, lens, cx, cy = v[:6]
    c, s = math.cos(math.radians(yaw)), math.sin(math.radians(yaw))
    d, t = math.cos(math.radians(angle)), math.sin(math.radians(angle))
    cam = scene.camera
    cam.data.type = "PERSP"
    cam.data.sensor_fit = "AUTO"
    cam.data.sensor_width = 36.0
    cam.data.sensor_height = 36.0
    cam.data.clip_start = 0.025
    cam.data.clip_end = 80.0
    cam.data.lens = lens
    cam.data.dof.use_dof = False
    cam.data.shift_x = (w * 0.5 - cx) / max(w, h)
    cam.data.shift_y = (cy - h * 0.5) / max(w, h)
    dist = max(w, h) * lens / 36.0 / zoom * 0.001
    aim(cam, Vector(off) + Vector((s * d, -c * d, t)) * dist, off)


def fig(i, poses, cut="whole", scale=1.0):
    f = [109, 250, 185, 384, 156, 429][i - 1]
    scene.frame_set(f)
    v = poses[i - 1].copy()
    w, h = (512, 768) if i in [4, 6] else (768, 512)
    if cut == "face":
        cx, cy, r = [
            (819, 293, 267),
            (415, 295, 323),
            (1241, 288, 223),
            (610, 360, 281),
            (463, 374, 262),
            (528, 318, 241),
        ][i - 1]
        v[4:6] -= np.array([cx - r, cy - r]) * 0.5
        v[3] *= 768 / r
        w = h = r
        scale *= 768 / r * 0.815
    if cut == "side":
        w, h = 768, 525
        v[:6] = [0.56, -83.0, 2.1, 225.0, 348.0, 253.0]
    match(v, w, h)
    scene.render.resolution_x = round(w * scale)
    scene.render.resolution_y = round(h * scale)
