import bpy
import numpy as np

scene = bpy.context.scene
data = bpy.data
rig = data.objects["Lynx Rig"]
body = data.objects["Body"]
if not bpy.app.background:
    raise RuntimeError("Use a background session")
if scene.frame_end != 595 or scene.render.fps != 24:
    raise ValueError("The review timeline needs 595 frames at 24 fps")
archive = {"idle", "walk", "swat", "jump", "lie_down", "rest", "get_up"}
for name in archive:
    if name not in data.actions or "Original • " + name not in data.actions:
        raise ValueError(name)
for name in ("seated", "high_swat", "snow_walk"):
    if name not in data.actions:
        raise ValueError(name)
for name in ("Winter reference", "Winter fleece"):
    if not data.images[name].packed_file:
        raise ValueError(name)


def vectors(elements, attribute):
    p = np.empty((len(elements), 3), np.float32)
    elements.foreach_get(attribute, p.ravel())
    return p


def positions(obj, graph):
    return vectors(obj.evaluated_get(graph).data.vertices, "co") * 1000.0


def check_groom():
    anchor = data.objects["Guard hairs"]
    mesh = anchor.data
    tri = np.empty((3, len(mesh.vertices)), np.int32)
    for col, key in zip(tri, "ABC"):
        mesh.attributes[key].data.foreach_get("value", col)
    weights = vectors(mesh.attributes["Root barycentric"].data, "vector")
    if (
        tri.min() < 0
        or tri.max() >= len(body.data.vertices)
        or weights.min() < 0
        or not np.allclose(weights.sum(1), 1.0)
    ):
        raise ValueError("Invalid hair bindings")
    for frame in [109, 250, 185, 384, 156, 429, 508, 516, 529]:
        scene.frame_set(frame)
        graph = bpy.context.evaluated_depsgraph_get()
        skin = positions(body, graph)
        bound = positions(anchor, graph)
        roots = (skin[tri.T] * weights[:, :, None]).sum(axis=1)
        error = np.linalg.norm(roots - bound, axis=1).max()
        if not np.isfinite(error) or error > 0.01:
            raise ValueError((frame, "Attachment error in mm", error))
        for label in ("Winter guards", "Winter undercoat"):
            obj = data.objects[label].evaluated_get(graph)
            curves = obj.data
            mod = obj.modifiers[-1]
            if not len(curves.curves) or len(curves.curves) % len(roots) or len(mod.node_warnings):
                raise ValueError((frame, label, "Check the grooming nodes"))
            pts = (
                vectors(curves.points, "position").reshape(
                    len(roots), -1, len(curves.points) // len(curves.curves), 3
                )
                * 1000.0
            )
            d = np.linalg.norm(pts[:, :, 0, :] - roots[:, None, :], axis=-1)
            if not np.isfinite(pts).all() or d.max() > 5.0 or pts[:, :, :, 2].min() < 0.0:
                raise ValueError(
                    (frame, label, "Strand distance or floor clearance", d.max(), pts[:, :, :, 2].min())
                )
            print(
                frame,
                label,
                len(curves.curves),
                "roots",
                len(roots),
                "binding error (mm)",
                float(error),
                "root offset (mm)",
                float(d.max()),
                flush=True,
            )


def check_motion():
    for obj in list(scene.objects):
        if obj not in (body, rig):
            obj.hide_viewport = True
    rest = vectors(body.data.vertices, "co") * 1000.0
    pad = rest[:, 2] < 61.0
    contacts = np.array(
        [
            pad & ((rest[:, 0] > 0) == left) & ((rest[:, 1] < 0) == fore)
            for fore in (True, False)
            for left in (True, False)
        ]
    )
    flight = []
    for frame in range(1, 596):
        scene.frame_set(frame)
        p = positions(body, bpy.context.evaluated_depsgraph_get())
        if not np.isfinite(p).all() or p[:, 2].min() < -0.001:
            raise ValueError((frame, "Invalid deformed skin"))
        low = [p[m, 2].min() for m in contacts]
        if min(low) > 8.0:
            flight.append(frame)
        if frame in (1, 73, 109, 156, 185, 250, 309, 384, 429, 450, 507, 514, 536, 595):
            print(frame, "paw clearance (mm)", np.round(low, 1), flush=True)
    if flight != list(range(180, 191)) + list(range(425, 434)):
        raise ValueError(("Check takeoff and landing", flight))
    print("Checked all 595 frames", len(rig.data.bones), "bones")


check_groom()
check_motion()
