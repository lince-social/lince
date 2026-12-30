import numpy as np


def normalize(x):
    return x / np.maximum(np.linalg.norm(x, axis=-1, keepdims=True), 1e-9)


def blendrot(r, s, f=0.5):
    q = r * (1.0 - f) + s * f
    a, _, b = np.linalg.svd(q)
    return a @ b


def align(a, b):
    a, b = normalize(a), normalize(b)
    dot = np.clip(a @ b, -0.99999, 1.0)
    x, y, z = np.cross(a, b)
    k = np.array([[0, -z, y], [z, 0, -x], [-y, x, 0]])
    return np.eye(3) + k + (k @ k) / (dot + 1)


def muscles(H, R, B, G, v, steady_shoulder):
    def place(k, rest):
        return H[k] + R[k] @ (np.array(rest) - B[k])

    def add(key, rest, world, q):
        H[key] = np.array(world)
        R[key] = q
        B[key] = np.asarray(rest, dtype=float)

    def arch(name, a, b, abc, xyz, rest, f=0.5):
        va, vb = place(a, abc), place(b, xyz)
        r, s = np.array(abc), np.array(xyz)
        q = blendrot(R[a], R[b], f)
        axis = q @ (s - r)
        span = vb - va
        if steady_shoulder and a == "ribcage":
            along = normalize(axis)
            span += along * max(0.0, 0.53 * np.linalg.norm(axis) - span @ along)
        q = align(axis, span) @ q
        offset = np.array(rest) - (r + (s - r) * f)
        p = va + (vb - va) * f + q @ offset
        add(name, rest, p, q)

    arch("mane", "chest", "head", (0, -193, 670), (0, -452, 744), (0, -333, 689), 0.55)
    arch("bib", "chest", "head", (0, -260, 327), (0, -487, 527), (0, -364, 395), 0.46)
    arch("scruff", "chest", "head", (0, -210, 510), (0, -477, 627), (0, -336, 550), 0.48)

    def flex(x, a, b):
        r = np.clip((x - a) / (b - a), 0.0, 1.0)
        return r * r * (3.0 - 2.0 * r)

    down = flex(H["neck"][2], 394, 190)
    sitting = flex(H["pelvis"][2], 373, 180) * (1.0 - down)
    leap = flex(H["pelvis"][2], 580, 740) * flex(abs(H["chest"][1] - H["pelvis"][1]), 334, 415)
    fold = down + sitting
    for key, suffix, center, height, weight in [
        ("pelvis", "croup", (0, 266, 520), -28, 0.84),
        ("spine", "abdomen", (0, 28, 502), -18, 0.95),
        ("chest", "ribcage", (0, -209, 496), -9, 1.0),
    ]:
        r = R[key]
        vert = (
            1.0
            - (0.225 * weight + 0.075 * (suffix == "croup")) * down
            - leap * (0.158 + 0.086 * (suffix == "croup"))
        )
        wid = 1.0 + 0.085 * down - 0.042 * leap
        q = r @ np.diag([wid, 1.0, vert])
        shift = np.array([0, 0, height * down + leap * (19.0 - 17.0 * (suffix == "croup"))])
        add(suffix, center, place(key, center) + shift, q)
    H["mane"][2] -= down * 26 + 16.0 * flex(v[8], 8, 17)
    H["mane"] += R["neck"] @ np.array([0, 0, 12 * sitting])
    H["bib"][2] += down * 42 + leap * 27 - 9 + 18 * sitting
    H["bib"][1] -= 11.0 - 12.0 * down - 11.0 * sitting
    curve = flex(float(v[12] - v[10]), 6.0, 48.0) * flex(float(v[10]), -17.0, -49.0)
    gave = flex(float(v[10] - v[12]), 12.0, 38.0)
    for name, source, pt in [
        ("throat", "head", (0.0, -476.0, 507.0)),
        ("dewlap", "scruff", (0.0, -426.0, 463.0)),
    ]:
        delta = np.array([0.0, -91.0, -14.0]) * curve
        delta += np.array([0.0, -8.0, -3.0]) * down
        delta += np.array([0.0, -3.0, -3.0]) * gave
        if name == "dewlap":
            delta *= 0.655
        add(name, pt, place(source, pt) + delta, R[source])
    for sign, s in [(1, "_L"), (-1, "_R")]:
        for parent, child, name, f in [
            ("humerus", "radius", "elbow", 0.5),
            ("radius", "carpus", "wrist", 0.48),
            ("carpus", "forepaw", "dewclaw", 0.594),
            ("femur", "tibia", "knee", 0.46),
            ("tibia", "hock", "heel", 0.54),
            ("hock", "hindpaw", "instep", 0.616),
            ("scapula", "humerus", "deltoid", 0.36),
            ("pelvis", "femur", "thigh", 0.52),
        ]:
            a = parent if parent == "pelvis" else parent + s
            b = child + s
            add(name + s, B[b], H[b], blendrot(R[a], R[b], f))
        a = np.array([sign * 67.0, -183, 636])
        b = (
            place("chest", a) * 0.60
            + place("scapula" + s, a) * 0.40
            + np.array([0, 0, -37 * down - 8 * leap])
        )
        add("shoulder" + s, a, b, blendrot(R["chest"], R["scapula" + s], 0.56))

        arch(
            "triceps" + s,
            "shoulder" + s,
            "elbow" + s,
            (sign * 110, -190, 566),
            (sign * 115, -235, 341),
            (sign * 139, -197, 442),
            0.56,
        )
        H["triceps" + s][0] += sign * 3
        arch(
            "latissimus" + s,
            "ribcage",
            "elbow" + s,
            (sign * 110, -124, 488),
            (sign * 106, -202, 360),
            (sign * 118, -168, 423),
            0.43,
        )
        arch(
            "haunch" + s,
            "croup",
            "knee" + s,
            (sign * 124, 279, 585),
            (sign * 123, 237, 371),
            (sign * 150, 256, 484),
            0.47,
        )
        H["haunch" + s][0] += sign * 3 * fold
        arch(
            "breeches" + s,
            "croup",
            "heel" + s,
            (sign * 87, 371, 540),
            (sign * 88, 321, 214),
            (sign * 115, 333, 407),
            0.38,
        )
        H["breeches" + s][0] += sign * 5 * fold
        H["haunch" + s] += np.array([sign * 13.0, -2.0, 17.0]) * down
        H["breeches" + s] += np.array([sign * 19.0, 7.0, 1.0]) * down
        H["thigh" + s] += np.array([sign * 10.0, -5.0, 18.0]) * down
        H["knee" + s] += np.array([sign * 8.0, -1.0, 9.0]) * down
        H["instep" + s] += np.array([sign * 3.0, 4.0, -15.0]) * down
        H["heel" + s] += np.array([sign * 13.0, 12.0, -16.0]) * down
        H["triceps" + s] += np.array([sign * 7.0, -8.0, -12.0]) * down
        H["latissimus" + s] += np.array([sign * 5.0, -5.0, -6.0]) * down
        H["triceps" + s] += np.array([-sign * 1.0, -0.3, 0.2]) * (1.0 - down)
        H["deltoid" + s] += np.array([-sign * 3.0, 4.0, -8.0]) * (1.0 - fold)
        H["latissimus" + s] += np.array([sign * 5.0, -1.0, 3.0]) * (1.0 - fold)
        H["haunch" + s] += np.array([sign * 4.0, 6.0, -8.0]) * leap

        center = np.array([sign * 128.0, -302.0, 478.0])
        tr = place("triceps" + s, center)
        core = place("ribcage", center)
        side = R["ribcage"][:, 0] * sign
        spread = float((tr - core) @ side)
        slide = np.clip((spread + 17.0) * 0.567, 0.0, 22.0)
        H["triceps" + s] -= (slide + 5.0 * gave) * side * (1.0 - 0.73 * down)
        H["triceps" + s][1] += 1.7 * gave + 3.95 * leap - 3.0 * down
        H["triceps" + s][2] -= 5.23 * gave + 2.6 * leap
        H["latissimus" + s] -= side * (6.8 * gave + 6.2 * sitting)
        H["haunch" + s][0] += sign * 6.4 * leap
        H["breeches" + s][2] += 6.6 * leap

        def closing(a, b, c, start, end):
            upper = normalize(H[b + s] - H[a + s])
            lower = normalize(H[c + s] - H[b + s])
            return flex(upper @ lower, start, end)

        crouch = closing("humerus", "radius", "carpus", 0.38, -0.759)
        brace = closing("femur", "tibia", "hock", 0.361, -0.729)
        lift = flex(H["forepaw" + s][2], 79.0, 228.0) * crouch
        H["triceps" + s] += np.array([sign * 5.31, -1.5, -3.41]) * crouch
        H["latissimus" + s] += np.array([sign * 9.4, 6.3, -5.1]) * crouch
        H["shoulder" + s] += np.array([sign * 2.1, -1.1, -1.66]) * crouch
        H["elbow" + s] += np.array([sign * 4.13, -6.4, -9.21]) * crouch
        H["deltoid" + s] += np.array([sign * 2.91, -3.0, -5.4]) * crouch
        H["triceps" + s] += np.array([-sign * 5.31, 0.0, 14.2]) * lift
        H["haunch" + s] += np.array([sign * 5.61, 3.0, -7.23]) * brace
        H["breeches" + s] += np.array([sign * 4.77, -2.47, -4.23]) * brace
        H["knee" + s] += np.array([sign * 3.4, 5.72, 7.1]) * brace

        H["shoulder" + s] -= side * (4.3 + 3.8 * gave)
        H["deltoid" + s] -= side * (2.3 + 3.27 * gave)
        H["deltoid" + s] += np.array([-0.79 * sign, 5.0, -7.2]) * down
        H["latissimus" + s] += np.array([-2.3 * sign, 3.0, -9.2]) * sitting
        H["haunch" + s] += np.array([0.98 * sign, 2.0, -7.64]) * leap
        H["breeches" + s] += np.array([0.0, -0.5, 7.09]) * leap
        H["elbow" + s] += np.array([0.12 * sign, 1.0, 8.72]) * leap
        H["thigh" + s][2] -= 10.7 * leap
        H["thigh" + s][1] += 7.4 * sitting
        H["knee" + s] += np.array([1.2 * sign, 6.0, 6.8]) * sitting
        H["heel" + s][0] += 5.71 * sign * sitting
        H["knee" + s] += np.array([sign * 6.0, -8.0, -5.0]) * sitting
        H["haunch" + s] += np.array([sign * 2.0, -12.0, -5.0]) * sitting
        H["triceps" + s] += np.array([sign * 6.0, -12.0, 4.0]) * crouch * (1.0 - down)
        H["elbow" + s] += np.array([sign * 1.0, -4.1, -3.0]) * crouch
        H["instep" + s] += np.array([sign * 1.0, -3.0, -4.6]) * sitting
        H["wrist" + s] += np.array([sign * 1.0, -4.3, 4.0]) * down
        H["deltoid" + s] += np.array([sign * 2.96, -2.66, 2.27]) * sitting

        top = np.array([sign * 55.0, -193.0, 658.0])
        elevated = len(v) in (len(keys) + 4, len(keys) + 6)
        pressure = v[len(keys) + (sign < 0)] if elevated else 0.0
        slide = flex(pressure, 0.0, 1.0)
        carry = place("ribcage", top) + R["chest"] @ np.array(
            [
                sign * 5.0 * pressure,
                (G[("L" if sign > 0 else "R") + "f4"][1] + 295.0) * 0.121 * pressure,
                43.2 * pressure + 4.8 * slide,
            ]
        )
        add("crest" + s, top, carry, R["ribcage"])


from mathutils import Matrix, Quaternion


def ear_motion(label, j, n):
    if label == "snow_walk":
        t = math.pi * j / step_period
        load = float(ease(j, 0.0, 19.0) * ease(j, n, n - 19.0))
        listen = math.sin(t - 0.74)
        return (
            np.array([-6.0, 1.0, -8.0, -1.0])
            + load
            * np.array([17.7 + 8.1 * listen, 7.1 + 2.3 * listen, 4.8 - 6.3 * listen, -13.1 + 8.6 * listen])
            + load * np.sin(np.array([0.0, 2.1, 1.4, 4.2]) + t * 4.0) * 2.66
        )
    notes = {
        "idle": (-6.0, 1.0, -8.0, -1.0),
        "walk": (17.71, 12.56, -6.92, -36.16),
        "rest": (7.81, 15.62, -25.9, -7.61),
        "seated": (11.2, -9.22, -7.02, -8.05),
        "swat": (18.29, 21.29, -39.39, -4.62),
        "jump": (-4.36, -8.81, -24.03, -31.84),
        "high_swat": (-21.44, 20.09, -4.22, 8.19),
    }
    active = dict(walk=36, swat=11, jump=16, seated=39, high_swat=22)
    u = j / n
    angles = np.array(notes["idle"])
    if label in ("lie_down", "get_up", "rest"):
        t = (
            1.0
            if label == "rest"
            else float(ease(u, 0.03, 0.95) if label == "lie_down" else ease(u, 0.95, 0.03))
        )
        angles += t * (np.array(notes["rest"]) - angles)
    elif label in active:
        t = active[label]
        k = float(ease(j, 0.0, min(n * 0.31, t)) * ease(j, n, max(t, n * 0.74)))
        angles += k * (np.array(notes[label]) - angles)
    stiffness = 1.64 if label == "idle" else 0.94 if label == "rest" else 3.17
    angles += (
        stiffness * math.sin(math.pi * u) ** 2 * np.sin(np.array([0.0, 2.2, 1.4, 4.8]) + math.pi * j / 6.0)
    )
    return angles


def pose_matrices(v, pencils=(0.0, 0.0, 0.0, 0.0), steady_shoulder=False):
    H, R, B, G = layout(v)
    muscles(H, R, B, G, v, steady_shoulder)
    for j, (sign, side) in enumerate([(-1.0, "R"), (1.0, "L")]):
        source = "ear_" + side
        name = "pencil_" + side
        B[name] = np.array([sign * 116.3, -461.0, 802.0])
        H[name] = H[source] + R[source] @ (B[name] - B[source])
        R[name] = R[source] @ rx(pencils[2 * j]) @ ry(pencils[2 * j + 1])
        name = "vibrissa_" + side
        nod = v[keys.index("nod")]
        bank = v[keys.index("bank")]
        turn = v[keys.index("turn")]
        focus = float(ease(nod, 8.0, 29.0))
        hunting = focus * float(ease(abs(turn), 18.0, 54.0))
        flare = 0.071 + 3.28 * focus + 9.56 * hunting + 1.77 * sign * math.tanh(turn / 29.0)
        down = 2.74 + 6.667 * focus + 10.619 * hunting - 1.41 * sign * math.tanh(bank / 9.0)
        B[name] = np.array([sign * 34.0, -616.0, 583.0])
        H[name] = H["head"] + R["head"] @ (B[name] - B["head"])
        R[name] = R["head"] @ rz(-sign * flare) @ ry(sign * down)
    H["root"] = np.array([0.0, 0.0, max(0.0, float(v[6] - 568))])
    B["root"] = np.zeros(3)
    R["root"] = np.eye(3)
    if len(v) > len(keys):
        for k, pt in H.items():
            H[k] = pt + np.array([v[-2], v[-1], 0.0])
    return H, R, B


def configure():
    for ob in C.selected_objects:
        ob.select_set(False)
    rig.select_set(True)
    C.view_layer.objects.active = rig
    for action in list(D.actions):
        action.use_fake_user = True
        action.name = "Original • " + action.name
    anim = rig.animation_data
    for track in list(anim.nla_tracks):
        anim.nla_tracks.remove(track)
    anim.action = None
    bpy.ops.object.mode_set(mode="EDIT")
    e = rig.data.edit_bones
    H, R, B = pose_matrices(anchor[0])
    for name, b in B.items():
        if name in e:
            continue
        bone = e.new(name)
        parent = {
            "throat": "head",
            "dewlap": "scruff",
            "mane": "neck",
            "scruff": "neck",
            "bib": "neck",
            "ribcage": "chest",
            "abdomen": "spine",
            "croup": "pelvis",
        }
        if name[-2:] in ["_L", "_R"]:
            key, s = name[:-2], name[-2:]
            joint = (
                "head"
                if key == "vibrissa"
                else {
                    "crest": "scapula",
                    "pencil": "ear",
                    "elbow": "humerus",
                    "wrist": "radius",
                    "dewclaw": "carpus",
                    "knee": "femur",
                    "heel": "tibia",
                    "instep": "hock",
                    "deltoid": "scapula",
                    "thigh": "femur",
                    "shoulder": "scapula",
                    "triceps": "humerus",
                    "latissimus": "humerus",
                    "haunch": "femur",
                    "breeches": "femur",
                }[key]
                + s
            )
        else:
            joint = parent[name]
        bone.parent = e[joint]
        bone.head = b * 0.001
        bone.tail = (b + np.array([0, 0, 58] if name.startswith("pencil_") else [0, 41, 0])) * 0.001
        bone.use_connect = False
    bpy.ops.object.mode_set(mode="OBJECT")
    control = rig.data.collections.new("Muscle and skin")
    for b in rig.data.bones:
        if b.name not in (
            "root",
            "pelvis",
            "spine",
            "chest",
            "neck",
            "head",
            "jaw",
            "tail_base",
            "tail_mid",
            "tail_tip",
        ) and b.name.split("_")[0] in (
            "vibrissa",
            "crest",
            "throat",
            "dewlap",
            "mane",
            "scruff",
            "bib",
            "shoulder",
            "elbow",
            "wrist",
            "dewclaw",
            "heel",
            "instep",
            "triceps",
            "latissimus",
            "thigh",
            "knee",
            "haunch",
            "breeches",
            "deltoid",
            "ribcage",
            "croup",
            "abdomen",
        ):
            control.assign(b)
            b.color.palette = "THEME04"
    control.is_visible = False
    rig.data.display_type = "OCTAHEDRAL"
    for pb in rig.pose.bones:
        pb.rotation_mode = "QUATERNION"
        pb.matrix_basis = Matrix.Identity(4)
    C.view_layer.update()


def local_pose(v, pencils, steady_shoulder=False):
    H, R, B = pose_matrices(v, pencils, steady_shoulder)
    matrices = {}
    raw = {}
    for b in rig.data.bones:
        k = b.name
        m = Matrix(R[k].tolist()).to_4x4()
        m.translation = Vector(((H[k] - R[k] @ B[k]) * 0.001).tolist())
        matrices[k] = m @ b.matrix_local
    for b in rig.data.bones:
        k = b.name
        m = matrices[k]
        if b.parent:
            m = b.parent.matrix_local @ matrices[b.parent.name].inverted() @ m
        trans, quat, sc = (b.matrix_local.inverted() @ m).decompose()
        if not b.use_connect:
            raw[k, "location"] = tuple(trans)
        raw[k, "rotation_quaternion"] = tuple(quat)
        if k in ["ribcage", "abdomen", "croup", "crest_L", "crest_R"]:
            raw[k, "scale"] = tuple(sc)
    return raw


ranges = [
    ("idle", 1, 72),
    ("walk", 73, 72),
    ("swat", 145, 24),
    ("jump", 169, 32),
    ("lie_down", 201, 36),
    ("rest", 237, 72),
    ("get_up", 309, 36),
    ("seated", 345, 62),
    ("high_swat", 407, 44),
    ("snow_walk", 451, 145),
]


def key_actions():
    track = rig.animation_data.nla_tracks.new()
    track.name = "Taiga • motion"
    for label, start, n in ranges:
        a = D.actions.new(label)
        slot = a.slots.new("OBJECT", rig.name)
        strip = a.layers.new("Motion").strips.new(type="KEYFRAME")
        bag = strip.channelbag(slot, ensure=True)
        frames = [local_pose(motion(label, j, n), ear_motion(label, j, n)) for j in range(n + 1)]
        for b, prop in frames[0]:
            vals = np.array([fr[b, prop] for fr in frames])
            if prop == "rotation_quaternion":
                for j in range(1, len(vals)):
                    if np.dot(vals[j], vals[j - 1]) < 0:
                        vals[j] *= -1.0
            for i in range(vals.shape[1]):
                f = bag.fcurves.new(data_path=rig.pose.bones[b].path_from_id(prop), index=i, group_name=b)
                points = f.keyframe_points
                ix = [0, n] if np.ptp(vals[:, i]) < 1.0e-7 else np.arange(n + 1)
                points.add(len(ix))
                points.foreach_set(
                    "co", np.column_stack([np.asarray(ix) + 1, vals[ix, i]]).astype(np.float32).ravel()
                )
                for k in points:
                    k.interpolation = "LINEAR"
                f.update()
        if label in ("swat", "high_swat"):
            a.pose_markers.new("Strike").frame = 12 if label == "swat" else 23
        if label == "snow_walk":
            a.pose_markers.new("Stride begin").frame = 57
            a.pose_markers.new("Stride end").frame = 115
        if label == "jump":
            a.pose_markers.new("Takeoff").frame = 11
            a.pose_markers.new("Landing").frame = 23
        if start >= 345:
            scene.timeline_markers.new(label.replace("_", " ").capitalize(), frame=start)
        st = track.strips.new(label, start, a)
        st.extrapolation = "NOTHING"
        a.use_fake_user = True
    scene.frame_end = 595
    scene.frame_set(109)
    C.view_layer.update()


if __name__ == "__main__":
    configure()
    key_actions()
