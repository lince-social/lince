def spend(obj, label):
    group = D.collections[label]
    if obj.name not in group.objects:
        group.objects.link(obj)
    for g in list(obj.users_collection):
        if g != group:
            g.objects.unlink(obj)


for ob in ("Winter undercoat", "Winter guards", "Guard hairs"):
    spend(D.objects[ob], "Groom")
for ob in list(D.objects):
    if ob.type in ("CAMERA", "LIGHT"):
        spend(ob, "Studio")
        ob.hide_set(True)
D.objects["Guard hairs"].hide_viewport = True
D.objects["Guard hairs"].hide_render = True
scene.render.fps = 24
scene.render.fps_base = 1.0
scene.sync_mode = "FRAME_DROP"
scene.render.image_settings.color_mode = "RGBA"
scene.render.resolution_percentage = 100
scene.render.film_transparent = False
scene.render.filepath = "//"
scene.cycles.samples = 48
scene.cycles.adaptive_threshold = 0.021
scene.cycles.adaptive_min_samples = 8
scene.cycles.preview_samples = 14
scene.cycles.use_preview_denoising = True
scene.frame_start = 1
scene.frame_end = 450
scene.frame_preview_start = 97
scene.frame_preview_end = 120
scene.use_preview_range = False
scene.frame_set(384)
rig.data.pose_position = "POSE"


def frame_studio():
    cam = D.objects["Full motion"]
    cam.data.type = "PERSP"
    cam.data.lens = 118.0
    cam.data.sensor_width = 36.0
    cam.data.sensor_height = 36.0
    cam.data.clip_end = 110.0
    cam.data.clip_start = 0.035
    cam.data.shift_y = 0.0
    cam.data.shift_x = 0.0
    cam.data.dof.use_dof = False
    aim(cam, (-5.86, -5.73, 1.53), (0.0, -0.063, 0.731))
    fig(4, anchor, scale=2.0)
    for scr in D.screens:
        for area in scr.areas:
            if area.type == "VIEW_3D":
                v = area.spaces.active
                v.show_gizmo = False
                v.overlay.show_overlays = False
                v.show_region_ui = False
                v.show_region_toolbar = False
                v.shading.type = "MATERIAL"
                v.shading.color_type = "VERTEX"
                v.region_3d.view_location = (-0.006, -0.045, 0.512)
                v.region_3d.view_distance = 1.116
                v.region_3d.view_rotation = Vector((-1.0, -0.786, 0.083)).to_track_quat("Z", "Y")
                v.region_3d.view_perspective = "ORTHO"
            if area.type == "TEXT_EDITOR" and D.texts.get("Start here"):
                area.spaces.active.text = D.texts["Start here"]
                area.spaces.active.top = 0
                area.spaces.active.show_word_wrap = True
                area.spaces.active.show_line_numbers = False
    C.view_layer.update()


frame_studio()
