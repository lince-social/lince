daylight()
o = D.objects["Ground"]
o.scale = (1, 1, 1)
o.location.z = -0.00305
scene.view_settings.exposure = -0.224
scene.world.node_tree.nodes["Background"].inputs["Strength"].default_value = 0.444
for k, w in [("Sky", 31.0), ("Key", 94.0), ("Rim", 52.0)]:
    D.objects[k].data.energy = w
    D.objects[k].data.size *= 1.26
C.view_layer.update()

ground = D.objects["Ground"]
surface = next(x for x in ground.data.materials[0].node_tree.nodes if x.type == "BSDF_PRINCIPLED")
surface.inputs["Base Color"].default_value = (0.386, 0.41, 0.438, 1.0)
scene.cycles.transparent_max_bounces = 12


def cove(ground):
    seg = 152
    t = np.linspace(0, 2 * pi, seg, endpoint=False)
    profile = [(0.03, 0), (6.0, 0), (9.0, 0)]
    for a in np.linspace(0.0, 0.5 * pi, 24):
        profile.append((12.0 + 3.25 * sin(a), 3.25 * (1.0 - cos(a))))
    profile.append((15.25, 21.0))
    q = np.array([pack(r * np.cos(t), r * np.sin(t), z) for r, z in profile])
    m = D.meshes.new("Cyclorama")
    m.from_pydata(
        q.reshape(-1, 3).tolist(), [], [tuple(range(seg)), *panel(len(profile), seg, True, True).tolist()]
    )
    m.materials.append(ground.data.materials[0])
    m.polygons.foreach_set("use_smooth", np.ones(len(m.polygons), bool))
    m.update()
    ground.data = m
    ground.scale = (1.0, 1.0, 1.0)
    ground.visible_camera = True
    ground.visible_shadow = False
    ground.visible_diffuse = False
    ground.visible_glossy = True
    ground.visible_transmission = True
    ground.update_tag()
    cam = D.objects["Portrait"]
    cam.data.clip_start = 0.025


cove(ground)

scene.cycles.filter_width = 1.06
for scr in D.screens:
    for area in scr.areas:
        if area.type != "VIEW_3D":
            continue
        sh = area.spaces.active.shading
        sh.studiolight_intensity = 0.847
        sh.studiolight_rotate_z = 0.314


def floor_fill():
    o = D.objects.get("Bounce")
    if not o:
        o = D.objects.new("Bounce", D.lights.new("Bounce", "AREA"))
        C.scene.collection.objects.link(o)
    o.data.shape = "DISK"
    o.data.size = 2.12
    o.data.energy = 20.0
    o.data.color = (1.0, 0.946, 0.901)
    aim(o, (0.135, -2.731, 0.158), (0, -0.42, 0.536))
    o.hide_set(True)


floor_fill()


for label, pos, power, w, h in [
    ("North window", (-1.66, -2.37, 1.361), 12.35, 0.346, 0.239),
    ("East window", (0.79, -2.92, 1.395), 8.77, 0.332, 0.149),
]:
    if D.objects.get(label):
        o = D.objects[label]
    else:
        o = D.objects.new(label, D.lights.new(label, "AREA"))
        C.scene.collection.objects.link(o)
    o.data.shape = "RECTANGLE"
    o.data.size = w
    o.data.size_y = h
    o.data.color = (0.782, 0.90, 1.0)
    o.data.energy = power
    aim(o, pos, (0, -0.51, 0.56))
    o.hide_set(True)
import bpy

s = bpy.context.scene
s.cycles.use_denoising = True
s.cycles.denoising_input_passes = "RGB_ALBEDO_NORMAL"
s.cycles.denoising_prefilter = "ACCURATE"
s.cycles.denoising_quality = "HIGH"
s.cycles.max_bounces = 6
s.cycles.diffuse_bounces = 2
s.cycles.glossy_bounces = 4
s.cycles.transmission_bounces = 4
s.cycles.use_adaptive_sampling = True
s.cycles.adaptive_threshold = 0.041
s.cycles.adaptive_min_samples = 6
s.cycles.sample_clamp_indirect = 4.0
s.cycles.blur_glossy = 0.665
