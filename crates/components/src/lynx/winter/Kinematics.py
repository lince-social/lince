import math
import numpy as np
from math import sin, cos, pi
from pathlib import Path

names = ["walk", "rest", "jump", "seated", "swat", "high_swat"]
moments = [109, 250, 185, 384, 156, 429]
keys = [
    "zoom",
    "yaw",
    "tilt",
    "lens",
    "cx",
    "cy",
    "height",
    "pelvis",
    "spine",
    "chest",
    "neck",
    "pan",
    "nod",
    "turn",
    "bank",
    "lean",
    "look",
    "earL",
    "earR",
    "tail1",
    "tail2",
    "tail3",
    "bend1",
    "bend2",
    "bend3",
]
fkeys = [
    "blade",
    "glide",
    "shrug",
    "lift",
    "upper",
    "lower",
    "carpal",
    "foot",
    "toe",
    "pivot",
    "out",
    "in",
    "ankle",
    "twist",
]
hkeys = ["quad", "drum", "heel", "paw", "toes", "turn", "out", "in", "ankle", "twist"]
for side in ["L", "R"]:
    keys += [side + "f" + k for k in fkeys] + [side + "h" + k for k in hkeys]
keys += ["Lfroll", "Lhroll", "Rfroll", "Rhroll", "fanL", "fanR", "cupL", "cupR"]
rads = pi / 180
origin = np.array([0, 313, 537.0])


def vec(x, y, z):
    return np.array(np.broadcast_arrays(x, y, z)).transpose()


def rx(a):
    s, c = np.sin(a * rads), np.cos(a * rads)
    return np.stack([vec(1, 0, s * 0), vec(0, c, -s), vec(0, s, c)], axis=-2)


def ry(a):
    s, c = np.sin(a * rads), np.cos(a * rads)
    return np.stack([vec(c, 0, s), vec(0, c * 0 + 1, 0), vec(-s, 0, c)], axis=-2)


def rz(a):
    s, c = np.sin(a * rads), np.cos(a * rads)
    return np.stack([vec(c, -s, 0), vec(s, c, 0), vec(0, s * 0, 1)], axis=-2)


def apply(q, v):
    return (q @ np.asarray(v)[..., None])[..., 0]


def layout(v):
    p = dict(zip(keys, v.T))
    half = {}
    H = {}
    R = {}
    B = {}

    def b(k, world, r, rest):
        H[k] = world
        R[k] = r
        B[k] = np.asarray(rest, dtype=float)
        return world

    def point(k, rest):
        return H[k] + apply(R[k], np.asarray(rest) - B[k])

    def along(k, parent, r, rest):
        return b(k, point(parent, rest), r, rest)

    pel = ry(p["lean"] * 0.4) @ rx(p["pelvis"])
    if v.shape[-1] == len(keys) + 6:
        pel = rz(v[..., -4]) @ ry(v[..., -3]) @ pel
    sp = rz(p["look"] * 0.44) @ ry(p["lean"] * 0.75) @ rx(p["spine"])
    ch = rz(p["look"]) @ ry(p["lean"]) @ rx(p["chest"])
    ne = rz(p["pan"]) @ rx(p["neck"])
    he = rz(p["turn"]) @ rx(p["nod"]) @ ry(p["bank"])
    b("pelvis", vec(0, 313, p["height"]), pel, origin)
    along("spine", "pelvis", sp, [0, 179, 553])
    along("chest", "spine", ch, [0, -124, 542])
    along("neck", "chest", ne, [0, -284, 557])
    along("head", "neck", he, [0, -421, 637])
    along("jaw", "head", he, [0, -463, 598])
    for k, y, z in [
        ("nose", -644, 591),
        ("snout", -628, 562),
        ("chin", -607, 531),
        ("crown", -481, 768),
        ("eyes", -570, 654),
    ]:
        half[k] = point("head", [0, y, z])
    for key, parent, y, z in [
        ("withers", "chest", -181, 710),
        ("nape", "neck", -326, 723),
        ("rump", "pelvis", 267, 724),
        ("waist", "spine", 45, 684),
        ("flank", "spine", 60, 335),
        ("brisket", "chest", -209, 286),
        ("throat", "neck", -384, 379),
        ("sternum", "chest", -300, 336),
        ("back", "pelvis", 466, 527),
    ]:
        half[key] = point(parent, [0, y, z])
    for i, (key, parent, y, z) in enumerate(
        [
            ("tail_base", "pelvis", 373, 559),
            ("tail_mid", "tail_base", 447, 507),
            ("tail_tip", "tail_mid", 500, 446),
        ],
        1,
    ):
        along(key, parent, rz(p["bend" + str(i)]) @ rx(p["tail" + str(i)]), [0, y, z])
        half["tail" + str(i)] = H[key]
    half["end"] = point("tail_tip", [0, 550, 384])
    for sign, side in [(1, "L"), (-1, "R")]:
        s = "_" + side
        er = he @ rx(p["ear" + side] * 0.62) @ ry(sign * p["fan" + side]) @ rz(sign * p["cup" + side])
        along("ear" + s, "head", er, [69 * sign, -478, 699])
        half[side + "pencil"] = point("ear" + s, [(116 if sign > 0 else 156) * sign, -453, 872])
        half[side + "ear"] = point("ear" + s, [117 * sign, -462, 805])
        half[side + "eye"] = point("head", [42.45 * sign, -582.6, 658])
        half[side + "ruff"] = point("head", [121 * sign, -486, 605])
        half[side + "jowl"] = point("head", [70 * sign, -499, 539])
        half[side + "rib"] = point("spine", [154 * sign, -96, 474])
        half[side + "hip"] = point("pelvis", [161 * sign, 280, 501])
        for fore in (True, False):
            k = side + ("f" if fore else "h")
            get = lambda n: p[k + n]
            pivot = get("pivot") if fore else get("turn")
            u = rz(pivot) @ ry(-sign * get("out")) @ rx(get("upper" if fore else "quad"))
            l = rz(pivot) @ ry(sign * get("in")) @ rx(get("lower" if fore else "drum"))
            a = rz(pivot) @ ry(-sign * get("ankle")) @ rx(get("carpal" if fore else "heel"))
            paw = rz(pivot + get("twist")) @ rx(get("foot" if fore else "paw")) @ ry(get("roll"))
            toe = paw @ rx(get("toe" if fore else "toes"))
            if fore:
                ac = rz(p["look"]) @ rx(get("blade"))
                rest = [sign * 59, -177, 616]
                half[k + "scap"] = b(
                    "scapula" + s,
                    point("chest", rest) + vec(sign * get("lift"), get("glide"), get("shrug")),
                    ac,
                    rest,
                )
                half[k + "1"] = along("humerus" + s, "scapula" + s, u, [sign * 83, -298, 475])
                half[k + "2"] = along("radius" + s, "humerus" + s, l, [sign * 86, -232, 345])
                half[k + "3"] = along("carpus" + s, "radius" + s, a, [sign * 84, -286, 121])
                half[k + "4"] = along("forepaw" + s, "carpus" + s, paw, [sign * 84, -300, 45])
                half[k + "5"] = along("front_toes" + s, "forepaw" + s, toe, [sign * 84, -341, 29])
                platform = "forepaw" + s
                tip = "front_toes" + s
                y = -300
            else:
                half[k + "1"] = along("femur" + s, "pelvis", u, [sign * 77, 297, 521])
                half[k + "2"] = along("tibia" + s, "femur" + s, l, [sign * 84, 203, 369])
                half[k + "3"] = along("hock" + s, "tibia" + s, a, [sign * 84, 317, 200])
                half[k + "4"] = along("hindpaw" + s, "hock" + s, paw, [sign * 84, 314, 45])
                half[k + "5"] = along("hind_toes" + s, "hindpaw" + s, toe, [sign * 84, 269, 28])
                platform = "hindpaw" + s
                tip = "hind_toes" + s
                y = 314
            half[k + "6"] = point(tip, [sign * 84, y - 97, 18])
            half[k + "pad"] = point(platform, [sign * 84, y - 15, 0])
            half[k + "toe"] = point(tip, [sign * 84, y - 74, 0])
            half[k + "top"] = point(tip, [sign * 84, y - 58, 63])
    return H, R, B, half


def clamp(x):
    return np.clip(x, 0.0, 1.0)


def ease(x, a=0.0, b=1.0):
    y = clamp((x - a) / (b - a))
    return y * y * (3.0 - 2 * y)


def pulse(x, a, b, c):
    return ease(x, a, b) * ease(x, c, b)


def quint(x, a=0.0, b=1.0):
    t = clamp((x - a) / (b - a))
    return t * t * t * (10.0 + t * (-15.0 + t * 6.0))


def combine(a, b, t):
    return np.asarray(a) + (np.asarray(b) - np.asarray(a)) * np.asarray(t)[..., None]


def tweak(v, **vals):
    for k, w in vals.items():
        v[..., keys.index(k)] = w
    return v


def params(v):
    return dict(zip(keys, np.asarray(v).T))


def position(v):
    return layout(v)[-1]


def shifted(v, k):
    return v[..., keys.index(k)]


feet = ("Lf", "Rf", "Lh", "Rh")


def pad_goals(v):
    G = position(v)
    return {k: G[k + "4"].copy() for k in feet}


def radii(v):
    return np.linalg.norm(v, axis=-1)


def cross(a, b):
    return np.cross(a, b)


def axes_for(v, k, G):
    n = len(v)
    fore = k[1] == "f"
    side = 1.0 if k[0] == "L" else -1.0
    angles = ["upper", "lower", "carpal"] if fore else ["quad", "drum", "heel"]
    ang = angles + ["out", "in", "ankle"] + (["lift", "glide", "shrug"] if fore else [])
    weights = np.array(
        [11.0, 12.0, 7.0, 5.1, 4.45, 3.7, 3.6, 8.3, 9.1] if fore else [13.6, 13.4, 10.6, 7.0, 6.4, 4.7],
        float,
    )
    selector = [keys.index(k + name) for name in ang]
    base = v[:, selector]
    pivot = rz(shifted(v, k + ("pivot" if fore else "turn")))
    origin = G[k + "1"]
    sy = side * np.array([-1.0, 1.0, -1.0])
    distal = (
        np.array([[side * 3, 66, -130.0], [-side * 2, -54, -224.0], [0, -14.0, -76.0]])
        if fore
        else np.array([[side * 7, -94.0, -152.0], [0, 114.0, -169.0], [0, -3.0, -155.0]])
    )
    spin = np.broadcast_to(np.eye(3), (n, 3, 3))

    def project(q):
        a = q[:, :3] * rads
        b = q[:, 3:6] * sy * rads
        sa, ca = np.sin(a), np.cos(a)
        sb, cb = np.sin(b), np.cos(b)
        dx, dy, dz = distal.T
        X = ca * dy - sa * dz
        Y = sa * dy + ca * dz
        delta = np.stack([cb * dx + sb * Y, X, cb * Y - sb * dx], axis=-1)
        axes = np.stack([cb, np.zeros_like(b), -sb], axis=-1)
        jac1 = cross(axes, delta) * rads
        jac2 = cross([0.0, 1.0, 0.0], delta) * (sy * rads)[None, :, None]
        jac = np.concatenate([jac1, jac2], axis=1) @ pivot.transpose(0, 2, 1)
        point = origin + apply(pivot, delta.sum(1))
        if fore:
            glide = spin.copy()
            glide[:, 0, 0] = side
            jac = np.concatenate([jac, glide], axis=1)
            point += apply(glide, q[:, 6:] - base[:, 6:])
        return point, jac

    return selector, base, weights, project


def placefeet(v, wanted, stiffness=0.04, rounds=19):
    v = np.atleast_2d(v).copy().astype(float)
    n = len(v)
    G = position(v)
    for k, target in wanted.items():
        selector, base, weights, project = axes_for(v, k, G)
        q = base.copy()
        for it in range(rounds):
            point, jac = project(q)
            residual = target - point
            bias = q - base
            sigma = max(
                float(stiffness),
                4.5 * (1.0 - it / (rounds * 0.55)) ** 2 if it < rounds * 0.55 else float(stiffness),
            )
            grad = jac * weights[None, :, None]
            solve = grad.transpose(0, 2, 1) @ grad + np.eye(3) * (sigma * sigma)
            desired = residual + np.einsum("nji,nj->ni", jac, bias)
            m = np.linalg.solve(solve, desired[..., None])
            qp = base + weights * apply(grad, m[..., 0])
            jump = qp - q
            amount = 1.0 / np.maximum(1.0, np.max(abs(jump) / weights, axis=1) * 0.592)
            q += jump * amount[:, None] * min(1.0, 0.758 + 0.0154 * it)
        v[:, selector] = q
    return v


def errors(v, wanted):
    G = position(v)
    return np.array([radii(G[k + "4"] - goal) for k, goal in wanted.items()])


def mirrored(p):
    q = np.copy(p)
    for k, x in params(p).items():
        if k[:2] in feet:
            side = "R" if k[0] == "L" else "L"
            q[..., keys.index(side + k[1:])] = x * (-1 if k[2:] in ("turn", "pivot", "twist", "roll") else 1)
        if k in ("pan", "turn", "bank", "lean", "look", "bend1", "bend2", "bend3"):
            q[..., keys.index(k)] = -x
        if k[:-1] in ("fan", "cup", "ear"):
            q[..., keys.index(k[:-1] + ("R" if k[-1] == "L" else "L"))] = x
    return q


def repeat(p, t):
    return np.repeat(np.array(p)[None, :], len(t), axis=0)


def cycloid(t):
    q = clamp(t)
    return q - np.sin(2.0 * np.pi * q) / (2.0 * np.pi)


def stance(v):
    return {k: position(v)[k + "4"] for k in feet}


def ankle_z(px, tx=0.0, fore=True):
    a = np.asarray(px) * rads
    t = np.asarray(tx) * rads + a
    l, b = (41.0, 16.0) if fore else (45.0, 17.0)
    diff = l * np.sin(a) + b * np.cos(a) + (79.0 - l) * np.sin(t) + (45.0 - b) * np.cos(t)
    heel = -23 * np.sin(a) + 43 * np.cos(a)
    return np.maximum(heel, diff)


def lift(v, k, t):
    return (
        ankle_z(
            shifted(v, k + ("foot" if k[1] == "f" else "paw")),
            shifted(v, k + ("toe" if k[1] == "f" else "toes")),
            k[1] == "f",
        )
        + t
    )


def stride(u, detail=True):
    p = anchor[0]
    mirror = mirrored(p)
    goals = pad_goals(p)
    t = u * 2 * pi
    cs = np.cos(t)
    sn = np.sin(t)
    bob = sn * sn
    v = combine(p, mirror, (1 - cs) * 0.5)
    azimuth = 2 * t - 0.48
    hip_z = p[6] + 23.6 * (np.cos(azimuth) - np.cos(0.48)) - 11.5 * pulse(u % 0.5, 0.272, 0.394, 0.489)
    high = hip_z - p[6]
    tweak(
        v,
        height=hip_z,
        pelvis=p[7] + high * 0.092,
        spine=p[8] + high * 0.091,
        chest=p[9] + high * 0.046,
        lean=p[15] * cs + 1.6 * sn,
        look=p[16] * cs - 0.73 * sn,
        pan=p[11] + 2.6 * sn + 2.9 * (1 - cs),
        turn=p[13] + 2.75 * sn + 3.5 * (0.418 * np.sin(t)) + 7.1 * (1 - (0.66 + 0.34 * np.cos(t))),
        bank=p[14] + 1.1 * sn + 1.3 * (1 - cs),
        nod=p[12] + 1.35 * np.sin(2 * t) - 3.65 * (0.418 * np.sin(t)),
        neck=p[10] - 1.37 * np.sin(2 * t) + 1.24 * (0.418 * np.sin(t)) + 1.68 * bob,
        earL=p[17] + 2.6 * np.sin(t - 0.48) - 2.6 * np.sin(-0.48) + 8 * pulse(u, 0.563, 0.85, 1.24),
        earR=p[18] - 3.8 * np.sin(t) - 16 * pulse(u, -1.43, -1.14, -0.77),
        fanL=p[-4] - 0.85 * sn,
        fanR=p[-3] - 0.85 * sn,
        cupL=p[-2] - 7 * pulse(u, 0.563, 0.85, 1.24),
        cupR=p[-1] + 12 * pulse(u, -1.43, -1.14, -0.77),
    )
    for i in range(3):
        v[:, 19 + i] = (
            p[19 + i]
            + (2.5 + i) * np.sin(2 * t - i * 0.62)
            - (2.5 + i) * np.sin(-i * 0.62)
            + 5.6 * (0.418 * np.sin(t))
        )
        v[:, 22 + i] = (
            p[22 + i] * (0.716 + 0.284 * np.cos(t))
            + (6.3 + i * 2.4) * np.sin(t - i * 0.66)
            - (6.3 + i * 2.4) * np.sin(-i * 0.66)
        )
    wants = {}
    for k in feet:
        fore = k[1] == "f"
        sign = 1 if k[0] == "L" else -1
        phase0 = 0.08 if fore else 0.276
        delay = 0.50 if sign > 0 else 0.0
        phase = (u + delay + phase0) % 1.0
        other = ("R" if sign == 1 else "L") + k[1]
        push = 0.636 if fore else 0.643
        swing = clamp((phase - push) / (1 - push))
        arch = np.sin(swing * pi) ** 1.72
        y = 526.0 * (phase - phase0 - cycloid(swing)) + goals["R" + k[1]][1]
        if fore:
            y += (goals["Lf"][1] - goals["Rf"][1] - 263.0) * delay * 2.0
        x = goals[k][0] + 15.48 * (1 - cs)
        if fore:
            raised = pulse(phase, 0.582, 0.791, 0.978)
            shoe = (
                shifted(p, k + "foot") * (1.0 - raised)
                + 48.0 * raised
                - 3.2 * pulse(phase, 0.887, 0.959, 1.0)
            )
            toe = shifted(p, k + "toe") * (1.0 - raised) - 8.0 * raised + 1.7 * arch
            z = (
                ankle_z(shoe, toe)
                + 33.0 * arch
                + 45.0
                - ankle_z(shifted(p, k + "foot"), shifted(p, k + "toe"))
            )
            z += goals[k][2] - 45.0
            x += sign * 18.0 * arch
            turn = shifted(p, k + "pivot") + shifted(p, k + "twist")

            mods = {
                "foot": shoe,
                "toe": toe,
                "upper": shifted(v, k + "upper") + 9.0 * arch - 7.0 * sign * sn,
                "lower": shifted(v, k + "lower") - 8.0 * arch + 3.0 * sign * sn,
                "carpal": shifted(v, k + "carpal") + 39.0 * arch + 5.0 * sign * sn,
                "twist": turn - shifted(v, k + "pivot"),
                "blade": shifted(v, k + "blade") - 3.0 * sign * sn,
                "glide": shifted(v, k + "glide") - 13.0 * arch,
            }
        else:
            raised = pulse(phase, 0.524, 0.752, 0.968)
            peak = pulse(0.776, 0.524, 0.752, 0.968)
            toe = p[keys.index("Lhtoes")] * raised / peak + p[keys.index("Rhtoes")] * (1.0 - raised / peak)
            shoe = p[keys.index("Lhpaw")] * raised / peak + p[keys.index("Rhpaw")] * (1.0 - raised / peak)
            cycle = clamp((0.776 - push) / (1 - push))
            scale = np.sin(pi * cycle) ** 1.72
            adjust = goals["Lh"][1] - goals["Rh"][1] - 526.0 * (0.5 - cycloid(cycle))
            y += adjust * arch / scale
            a = ankle_z(shifted(p, "Rhpaw"), shifted(p, "Rhtoes"), False)
            b = ankle_z(shifted(p, "Lhpaw"), shifted(p, "Lhtoes"), False)
            level = goals["Rh"][2] - a
            z = (
                ankle_z(shoe, toe, False)
                + level
                + 5.0 * pulse(phase, 0.776, 0.84, 0.987)
                + (goals["Lh"][2] - b - level) * arch / scale
            )
            twisted = pulse(phase, 0.558, 0.776, 0.995)
            turn = (shifted(p, "Rhturn") + shifted(p, "Rhtwist")) * (1.0 - twisted) + sign * (
                shifted(p, "Lhturn") + shifted(p, "Lhtwist")
            ) * twisted
            trailing = pulse(phase, 0.30, 0.546, 0.776) * 0.87 + pulse(phase, 0.558, 0.714, 0.776) * 0.41
            mods = {
                "twist": turn - shifted(v, k + "turn"),
                "paw": shoe,
                "toes": toe,
                "quad": shifted(v, k + "quad") - 14.0 * sign * sn - 8.0 * bob,
                "drum": shifted(v, k + "drum") - 4.0 * sign * sn + 6.0 * bob + 11.0 * trailing,
                "heel": shifted(v, k + "heel") - 34.0 * sign * sn - 10.0 * bob - 14.1 * trailing,
            }
        tweak(v, **{k + n: y for n, y in mods.items()})
        wants[k] = vec(x, y, z)
    actual = placefeet(v, wants)
    actual[np.abs(u) < 1.0e-8] = p
    if detail:
        return actual, wants, v
    return actual


def idlepose():
    p = anchor[0]
    v = (p + mirrored(p)) * 0.5
    tweak(
        v,
        height=538.6,
        pelvis=0.81,
        spine=1.15,
        chest=1.62,
        neck=7.76,
        pan=-5.0,
        nod=-3.94,
        turn=-11.6,
        bank=-1.3,
        lean=-1.95,
        look=1.6,
        earL=15.7,
        earR=22.0,
        tail1=-21.5,
        tail2=-9.7,
        tail3=5.1,
        bend1=17.0,
        bend2=26.0,
        bend3=39.0,
        fanL=1.14,
        fanR=3.6,
        cupL=13.1,
        cupR=17.9,
    )
    for s, sign in [("L", 1), ("R", -1)]:
        for tag, vals in [
            (
                "f",
                [
                    1.0,
                    -4.7,
                    0.7,
                    1.26,
                    4.52 * sign,
                    1.06 * sign,
                    2.46 * sign,
                    0.0,
                    0.0,
                    1.1 * sign,
                    2.43,
                    2.26,
                    -0.21,
                    1.92 * sign,
                ],
            ),
            (
                "h",
                [2.4 * sign, 1.43 * sign, 3.4 * sign, 0.0, 0.0, 0.71 * sign, 0.11, -0.16, 0.19, 3.54 * sign],
            ),
        ]:
            names = fkeys if tag == "f" else hkeys
            tweak(v, **{s + tag + k: x for k, x in zip(names, vals)})
    goals = {
        k: np.asarray([pt])
        for k, pt in zip(
            feet, [(81.0, -231.0, 45.0), (-84.0, -359.0, 45.0), (96.0, 255.0, 45.0), (-93.0, 375.0, 45.0)]
        )
    }
    return placefeet(v, goals)[0]


neutral = idlepose()


def flat(v, x=0.0, y=0.0):
    return np.column_stack([v, np.broadcast_to(x, (len(v),)), np.broadcast_to(y, (len(v),))])


def world(v):
    h = position(v)
    D = np.column_stack([v[:, -2:], np.zeros(len(v))])
    return {k: t + D for k, t in h.items()}


def idle(j):
    t = j * pi / 36.0
    v = repeat(neutral, j)
    p = params(neutral)
    tilt = pulse(j, 4, 24, 58)
    listen = pulse(j, 33, 45, 58)
    lift = pulse(j, 8, 27, 48)
    tweak(
        v,
        height=p["height"] + 1.31 * np.sin(t),
        pelvis=p["pelvis"] - 0.621 * np.sin(t),
        spine=p["spine"] - 0.91 * np.sin(t),
        chest=p["chest"] + 0.209 * np.sin(t),
        neck=p["neck"] - 4.48 * lift,
        nod=p["nod"] - 4.72 * lift + 2.3 * listen,
        turn=p["turn"] + 19.3 * tilt - 4.11 * listen,
        pan=p["pan"] + 8.54 * tilt,
        bank=p["bank"] + 3.36 * lift,
        earL=p["earL"] + 7 * pulse(j, 5, 10, 23),
        earR=p["earR"] - 18 * pulse(j, 33, 36, 43) - 7 * listen,
        fanL=p["fanL"] + 4 * lift,
        fanR=p["fanR"] - 1.6 * tilt,
        cupL=p["cupL"] - 12 * pulse(j, 4, 16, 29),
        cupR=p["cupR"] + 13.1 * listen,
    )
    for i in range(3):
        v[:, 19 + i] += (2.3 + 0.8 * i) * np.sin(2 * t - i * 0.62) * np.sin(t * 0.5) ** 2
        v[:, 22 + i] += (3.8 + 5.12 * i) * np.sin(t - i * 0.66) * np.sin(t * 0.5) ** 2
    return flat(placefeet(v, pad_goals(neutral)))


def travel(j, inspect=False):
    u = (j - 36.0) / 24.0
    t = u * 2 * pi
    enter = ease(j, 0.0, 14.0)
    leave = ease(j, 72.0, 57.0)
    mix = enter * leave
    lateral = 15.48 * (np.cos(t) - 1.0)
    lx = lateral * mix
    v, goals, raw = stride(u)
    v = combine(neutral, v, mix)

    def bias(j):
        w = clamp(j / 12.0)
        return 6.0 - 12.0 * (w - w**3 + 0.5 * w**4)

    distance = 526.0 * (u + (bias(j) - bias(72.0 - j)) / 24.0)
    pads = pad_goals(neutral)
    target = pad_goals(anchor[0])
    for k, q in goals.items():
        fore = k[1] == "f"
        side = 1.0 if k[0] == "L" else -1.0
        origin = 0.08 if fore else 0.276
        phase0 = origin + (0.5 if side < 0 else 0.0)
        takeoff = 0.636 if fore else 0.643
        length = 24.0 * (1.0 - takeoff)
        y = target["R" + k[1]][1] + 526.0 * (phase0 - origin)
        if fore and side > 0:
            y = target[k][1] - 263.0
        if fore and side < 0:
            y = target["Rf"][1] + 263.0
        first = 24.0 * (takeoff - phase0)
        last = 72.0 - 24.0 * phase0
        wpre = 1.0 - cycloid((j - max(0.0, first)) / (24.0 * (1.0 - phase0) - max(0.0, first)))
        wpost = cycloid((j - last + length) / length)
        ext = q[:, 1] - 526.0 * u + distance
        if k == "Rh":
            wpost = cycloid((j - 66.6) / 5.4)
            wpre = 1.0 - cycloid(j / (24.0 * (1.0 - phase0)))
            ext = np.where(j < 6.0, y - 526.0 + distance + 789.0, ext)
            ext = np.where(j > 66.6, y + distance - 789.0, ext)
        ext += (pads[k][1] - y - 131.5) * wpre + (pads[k][1] - y + 131.5) * wpost
        if k == "Rh":
            ext += 526.0 * wpre
            ext = np.where(j > 66.6, y + distance - 789.0 + (pads[k][1] - y + 131.5) * wpost, ext)
        offsetx = target[k][0]
        gx = q[:, 0] + lateral + (pads[k][0] - offsetx) * (wpre + wpost)
        if k == "Rh":
            alt = pulse(j, 0.0, 2.85, 5.38) + pulse(j, 66.6, 69.35, 72.0)
            gz = np.where((j < 5.38) | (j > 66.6), 45.0 + 30.0 * alt, q[:, 2])
            tweak(v, Rhpaw=np.where((j < 5.38) | (j > 66.6), 18.0 * alt, shifted(v, "Rhpaw")))
        else:
            gz = q[:, 2]
        if k != "Rh":
            v[:, keys.index(k + ("foot" if fore else "paw"))] = shifted(raw, k + ("foot" if fore else "paw"))
            v[:, keys.index(k + ("toe" if fore else "toes"))] = shifted(raw, k + ("toe" if fore else "toes"))
        gz += ((45.0 - q[0, 2]) * wpre + (45.0 - q[-1, 2]) * wpost) if k != "Rh" else 0.0
        goals[k] = vec(gx - lx, ext, gz)
    tweak(
        v,
        Rfglide=shifted(v, "Rfglide") - 5.21 * pulse(j, 50.0, 57.0, 65.0),
        Rfshrug=shifted(v, "Rfshrug") - 8.31 * pulse(j, 52.0, 57.0, 64.0),
    )
    result = placefeet(v, goals, rounds=27)
    planted = stance(result)
    for key, sign in [("Rf", -1.0), ("Lf", 1.0)]:
        delta = goals[key] - planted[key]
        for i, name in enumerate(("lift", "glide", "shrug")):
            result[:, keys.index(key + name)] += delta[:, i] * (sign if i == 0 else 1.0)
    for _ in range(4):
        for key in ("Lh", "Rh"):
            bend = 35.11 + shifted(result, key + "drum") - shifted(result, key + "heel")
            adjust = np.maximum(0.0, 7.11 - bend)
            result[:, keys.index(key + "drum")] += adjust * 0.643
            result[:, keys.index(key + "heel")] -= adjust * 0.613
        result = placefeet(result, {k: goals[k] for k in ("Lh", "Rh")}, rounds=9)
    result[(j == 0) | (j == 72)] = neutral
    result[j == 36] = anchor[0]
    result = flat(result, lx)
    if inspect:
        return result, goals, distance
    return result


def arc(j, a, b):
    return np.sin(pi * clamp((j - a) / (b - a))) ** 1.79


def bend(v, **delta):
    for key, x in delta.items():
        v[:, keys.index(key)] += x
    return v


def toe_roll(v, k, pitch, toe):
    v[:, keys.index(k + ("foot" if k[1] == "f" else "paw"))] = pitch
    v[:, keys.index(k + ("toe" if k[1] == "f" else "toes"))] = toe


def step(v, k, p, q, j, a, b, h=42.0, curl=23.0, out=13.0, forward=0.0, rise=None):
    g0, g1 = pad_goals(p)[k], pad_goals(q)[k]
    t = cycloid((j - a) / (b - a))
    e = arc(j, a, b)
    w = arc(j, a - 0.03 * (b - a), a + 0.81 * (b - a))
    phase = combine(p, q, t)
    fore = k[1] == "f"
    side = 1.0 if k[0] == "L" else -1.0
    foot = "foot" if fore else "paw"
    toes = "toe" if fore else "toes"
    pivot = "pivot" if fore else "turn"
    w *= ease(j, a, a + 0.091 * (b - a))
    tor = shifted(phase, k + foot) + w * curl
    toe = shifted(phase, k + toes) - w * curl * 0.156
    heading = shifted(phase, k + pivot) + shifted(phase, k + "twist")
    toe_roll(v, k, tor, toe)
    tweak(v, **{k + "twist": heading - shifted(v, k + pivot)})
    x, y, z = combine(g0, g1, t).T
    shift = ankle_z(tor, toe, fore) - ankle_z(shifted(phase, k + foot), shifted(phase, k + toes), fore)
    if rise is not None:
        shift += rise
    return vec(x + side * e * out, y + e * forward, z + shift + h * e)


def checkfeet(v, goals, x=0.0, y=0.0, inspect=False):
    offset = vec(np.broadcast_to(x, (len(v),)), y, 0.0)
    wanted = {k: t - offset for k, t in goals.items()}
    result = placefeet(v, wanted, rounds=28)
    f = flat(result, x, y)
    if inspect:
        return f, goals, v
    return f


def relax(j):
    p = anchor[1]
    t = (j - 13) * pi / 36.0
    breath = np.cos(t) - 1.0
    v = repeat(p, j)
    bend(
        v,
        height=1.31 * breath,
        spine=-0.433 * breath,
        chest=-0.58 * breath,
        neck=1.72 * breath + 12.51 * pulse(j, 16.0, 38.0, 56.0),
        nod=2.6 * breath + 8.73 * pulse(j, 13.0, 37.0, 61.0),
        turn=-17.13 * pulse(j, 25.0, 52.0, 70.0),
        pan=-7.83 * pulse(j, 26.0, 56.0, 72.0),
        bank=3.42 * pulse(j, 19.0, 38.0, 63.0),
        earR=-13.27 * pulse(j, 31.0, 35.0, 43.0),
        cupR=22.1 * pulse(j, 24.0, 46.0, 66.0),
        earL=8.1 * pulse(j, 16.0, 21.0, 29.0),
        cupL=-8.72 * pulse(j, 17.0, 32.0, 51.0),
        fanL=2.09 * pulse(j, 17.0, 26.0, 41.0),
        tail2=2.21 * pulse(j, 26.0, 35.0, 54.0),
        tail3=5.21 * pulse(j, 34.0, 42.0, 54.0),
        bend3=8.35 * pulse(j, 28.0, 40.0, 53.0),
    )
    return flat(placefeet(v, pad_goals(p)))


def settle(j, up=False, inspect=False):
    p = neutral
    q = relax(np.array([0.0]))[0, : len(keys)]
    if up:
        j = 36.0 - j
        r = ease(j, 2.0, 27.0)
        lean = pulse(j, 0.0, 17.0, 30.0)
        tip = pulse(j, 11.0, 17.0, 33.0)
        terms = [
            (10.7, 20.8, 21.0, 14.0, 17.0, -4.0),
            (5.1, 15.8, 25.0, 19.0, 17.0, -4.0),
            (8.0, 16.0, 28.0, 16.0, 9.0, 6.0),
            (1.0, 9.0, 26.0, 12.0, 7.0, 3.0),
        ]
    else:
        r = ease(j, 3.0, 31.0)
        lean = pulse(j, 0.0, 15.0, 31.0)
        tip = pulse(j, 14.0, 24.0, 35.0)
        terms = [
            (14.0, 23.0, 27.0, 23.0, 17.0, 9.0),
            (5.0, 17.0, 39.0, 29.0, 22.0, 6.0),
            (9.3, 18.6, 23.0, 18.0, 8.0, 3.0),
            (1.0, 10.0, 27.0, 12.0, 13.0, 1.0),
        ]
    v = combine(p, q, r)
    bend(
        v,
        pelvis=-9.11 * lean,
        spine=(4.98 if up else 10.48) * lean - 4.69 * tip,
        chest=7.58 * lean - 5.71 * tip,
        look=3.3 * lean,
        neck=11.1 * lean + 7.42 * tip,
        nod=7.26 * lean - 3.53 * tip,
        bank=4.11 * lean,
        turn=-17.47 * lean,
        pan=-8.22 * lean,
        earL=-11.81 * tip,
        earR=6.3 * lean,
        tail1=-13.64 * lean,
        tail2=12.85 * tip,
        Lfupper=11.3 * lean,
        Rfupper=10.76 * lean,
        Lfblade=9.6 * lean,
        Rfblade=-1.0 * lean,
        Lfcarpal=(25.1 if up else 27.83) * lean,
        Rfcarpal=15.2 * lean,
        Lhquad=-7.81 * lean,
        Rhquad=-7.1 * lean,
        Lhdrum=18.4 * lean,
        Rhdrum=17.2 * lean,
        Lhheel=8.24 * lean,
        Rhheel=7.62 * lean,
    )
    goals = {k: step(v, k, p, q, j, *a) for k, a in zip(feet, terms)}
    x = 11.0 * pulse(j, 0.0, 6.0, 12.0) - 17.0 * pulse(j, 13.0, 18.0, 26.0)
    y = (-12.0 if up else -33.0) * lean + 13.0 * tip
    return checkfeet(v, goals, x, y, inspect)


def lounge(j, inspect=False):
    p = neutral
    q = anchor[3]
    sit = ease(j, 3.0, 23.0) * ease(j, 62.0, 43.0)
    lean = pulse(j, 0.0, 13.0, 26.0) + pulse(j, 42.0, 51.0, 62.0)
    look = pulse(j, 19.0, 29.0, 39.0)
    stretch = pulse(j, 42.0, 47.0, 53.0)
    v = combine(p, q, sit)
    bend(
        v,
        pelvis=-4.1 * lean,
        spine=8.92 * lean,
        chest=9.13 * lean,
        look=-6.1 * lean,
        neck=8.7 * lean - 6.44 * look,
        nod=2.75 * lean - 7.6 * look + 6.11 * stretch,
        bank=-3.11 * lean,
        turn=11.16 * lean - 21.4 * look,
        pan=-6.21 * look,
        earL=-13.5 * look,
        earR=12.3 * lean,
        cupL=-11.0 * look,
        fanR=7.41 * pulse(j, 28.0, 31.0, 38.0),
        tail1=11.3 * lean,
        tail2=11.9 * lean,
        bend1=15.0 * lean,
        bend2=14.0 * lean,
        bend3=4.13 * look,
        tail3=2.65 * look,
        Lfupper=8.5 * lean,
        Rfupper=8.2 * lean,
        Lfblade=-6.1 * lean,
        Rfblade=-2.1 * lean,
        Lfcarpal=17.27 * lean,
        Rfcarpal=5.9 * lean,
        Lhquad=-5.23 * lean,
        Rhquad=-5.39 * lean,
        Lhdrum=17.1 * lean,
        Rhdrum=17.2 * lean,
        Lhheel=7.24 * lean,
        Rhheel=7.62 * lean,
    )
    terms = [
        (8.0, 16.0, 41.0, 21.0, 18.0, 5.0),
        (15.0, 23.0, 38.0, 16.0, 11.0, 6.0),
        (8.0, 15.0, 16.0, 11.0, 16.0, 4.0),
        (2.0, 9.0, 21.0, 15.0, 11.0, 1.0),
    ]
    timeline = np.where(j < 36.0, j, 62.0 - j)
    goals = {k: step(v, k, p, q, timeline, *a) for k, a in zip(feet, terms)}
    x = -11.9 * pulse(timeline, 6.0, 12.0, 18.0) + 12.3 * pulse(timeline, 15.0, 19.0, 23.0)
    y = -11.2 * lean
    preliminary = position(v)
    for k in ("Lf", "Rf"):
        origin = preliminary[k + "1"] + vec(x, y, 0.0)
        delta = goals[k] - origin
        length = radii(delta)
        change = np.maximum(0.0, length - 417.0) * ease(length, 416.0, 445.0) * lean
        bend(v, **{k + "shrug": -0.9 * change, k + "glide": 1.2 * change * delta[:, 1] / length})
    return checkfeet(v, goals, x, y, inspect)


def shape_line(x, t, y):
    x = np.asarray(x)
    t = np.asarray(t, float)
    y = np.asarray(y, float)
    dt = np.diff(t)
    slope = np.diff(y, axis=0) / dt
    slopes = np.zeros_like(y)
    a, b = slope[:-1], slope[1:]
    same = (a * b) > 0
    slopes[1:-1][same] = 2.0 * a[same] * b[same] / (a[same] + b[same])
    i = np.clip(np.searchsorted(t, x) - 1, 0, len(dt) - 1)
    u = clamp((x - t[i]) / dt[i])
    return (
        y[i]
        + (y[i + 1] - y[i]) * ease(u)
        + u * (1.0 - u) * dt[i] * ((1.0 - u) * slopes[i] - u * slopes[i + 1])
    )


def rake(j, inspect=False):
    p = neutral
    q = anchor[4]
    shaft = pulse(j, 1.0, 11.0, 23.0)
    h = pulse(j, 1.0, 5.8, 11.0)
    spring = pulse(j, 11.0, 14.6, 21.0)
    chamber = pulse(j, 3.11, 6.62, 11.0)
    v = combine(p, q, shaft)
    bend(
        v,
        height=-38.0 * h - 22.0 * spring,
        spine=3.15 * h + 1.87 * spring,
        pelvis=-3.46 * h + 1.73 * spring,
        chest=-3.53 * h - 1.3 * spring,
        neck=-9.76 * h - 8.83 * spring,
        turn=18.6 * h + 11.46 * spring,
        pan=4.53 * h - 3.79 * spring,
        nod=12.6 * h - 3.9 * spring,
        earR=15.37 * h,
        earL=6.6 * h - 7.44 * spring,
        cupR=-14.03 * h,
        cupL=10.8 * spring,
        tail1=10.61 * h + 3.11 * spring,
        tail2=3.89 * h + 16.2 * spring,
        tail3=-3.9 * h + 15.3 * spring,
        bend1=-13.45 * h + 9.81 * spring,
        bend2=-27.38 * h + 14.5 * spring,
        bend3=-31.4 * h + 22.6 * spring,
        Rfupper=27.65 * chamber + 19.4 * spring,
        Rfcarpal=41.31 * chamber + 44.43 * spring,
        Rflower=-18.72 * chamber,
        Rfblade=-6.22 * chamber - 12.1 * spring,
        Rfglide=-20.0 * spring,
        Lfglide=9.5 * h,
        Lfupper=7.3 * h,
        Lfblade=6.3 * h,
        Lhquad=-8.3 * h,
        Rhquad=-9.7 * h,
        Rhdrum=8.3 * h,
        Lhdrum=12.9 * h,
    )
    t = np.where(j <= 11.0, j, (24.0 - j) * 11.0 / 13.0)
    goals = {
        k: step(v, k, p, q, t, *a)
        for k, a in zip(
            ["Lf", "Rh", "Lh"],
            [(0.3, 6.0, 31.0, 15.0, 8.0), (2.0, 7.0, 18.0, 11.0, 8.0), (4.0, 8.8, 9.0, 6.0, 6.0)],
        )
    }
    tweak(v, Rfroll=shifted(q, "Rfroll") * pulse(j, 6.0, 11.0, 14.1))
    delta = pad_goals(q)["Rf"]
    first = pad_goals(p)["Rf"]
    times = [0.0, 4.15, 6.72, 9.17, 11.0, 12.4, 15.2, 20.8, 24.0]
    x = shape_line(j, times, [first[0], first[0], -138.0, -134.0, delta[0], 7.0, -48.0, first[0], first[0]])
    y = shape_line(
        j, times, [first[1], first[1], -371.0, -518.0, delta[1], -623.0, -479.0, first[1], first[1]]
    )
    tor = shape_line(j, times, [0.0, 0.0, 44.0, 16.0, shifted(q, "Rffoot"), -3.71, 39.0, 0.0, 0.0])
    toe = shape_line(j, times, [0.0, 0.0, -5.0, 1.14, shifted(q, "Rftoe"), 1.4, 3.5, 0.0, 0.0])
    toe_roll(v, "Rf", tor, toe)
    gap = delta[2] - ankle_z(shifted(q, "Rffoot"), shifted(q, "Rftoe"))
    z = shape_line(j, times, [0.0, 0.0, 68.0, 63.0, gap, 3.0, 33.0, 0.0, 0.0])
    goals["Rf"] = vec(x, y, ankle_z(tor, toe) + z)
    lateral = -17.0 * pulse(j, 0.0, 3.0, 5.9) + 29.1 * pulse(j, 5.0, 8.1, 11.0) + 31.0 * spring
    return checkfeet(v, goals, lateral, 17.4 * h - 22.1 * spring, inspect)


def conditioned(v, wanted, locks, mark, rounds=27):
    n = len(v)
    G = position(v)
    result = np.copy(v)
    frozen = np.zeros(n, bool)
    frozen[mark] = True
    for foot, target in wanted.items():
        fore = foot[1] == "f"
        idx, start, priority, project = axes_for(v, foot, G)
        q = start.copy()
        m = len(idx)
        clamp_index = locks[foot]
        low = lift(v, foot, 0.0)
        crest = low + np.minimum(19.0, np.maximum(0.0, target[:, 2] - low) * 0.46)
        size = m * n
        D1 = np.diff(np.eye(n), axis=0)
        D2 = np.diff(D1, axis=0)
        factor = np.maximum(priority, 8.0) / 12.0
        smooth = np.kron(D2.T @ D2, np.diag(1.0 / (4.15 * factor) ** 2)) + np.kron(
            D1.T @ D1, np.diag(1.0 / (22.85 * factor) ** 2)
        )
        pull = 1.0 / (priority * 1.69) ** 2
        fixed = np.eye(n)[frozen]
        smooth += np.kron(fixed.T @ fixed, np.eye(m) * 1500.0)
        constant = np.tile(pull, (n, 1)) * start + frozen[:, None] * start * 1500.0
        bends = []
        for i, j, offset, lower, upper in (
            [(0, 1, 40.4, 18.0, 153.0), (2, 1, 3.2, -13.0, 87.0)]
            if fore
            else [(1, 0, 65.75, 16.0, 152.0), (1, 2, 35.11, 6.0, 145.0)]
        ):
            w = np.eye(m)[i] - np.eye(m)[j]
            bends.append((w, offset, lower, upper))
        for it in range(rounds):
            point, jac = project(q)
            limit = float(it) / (rounds - 1.0)
            lock = np.where(clamp_index, 1.0 / (6.3 * (1.0 - limit) ** 3 + 0.16) ** 2, 1.0 / 29.0**2)
            lock = np.broadcast_to(lock[:, None], (n, 3)).copy()
            near = (point[:, 2] < crest) & ~clamp_index
            lock[near, 2] = 1.0 / (3.6 - 2.05 * limit) ** 2
            adjusted = np.copy(target)
            adjusted[near, 2] = np.maximum(crest[near], np.minimum(crest[near] + 6.0, target[near, 2]))
            M = (jac * lock[:, None, :]) @ jac.transpose(0, 2, 1)
            b = apply(jac, (adjusted - point) * lock)
            for w, offset, lower, upper in bends:
                current = q @ w + offset
                diff = np.clip(current, lower, upper) - current
                M += (abs(diff) > 1.0e-7)[:, None, None] * np.outer(w, w) / 2.8
                b += diff[:, None] * w / 2.8
            rhs = b + constant - np.tile(pull, (n, 1)) * q - (smooth @ q.ravel()).reshape(n, m)
            mass_matrix = smooth.copy()
            mass_matrix.reshape(n, m, n, m)[np.arange(n), :, np.arange(n), :] += M + np.diag(
                pull + 0.0046 * (1.0 - limit) ** 2 + 1.0e-6
            )
            delta = np.diff(q[:, :3], axis=0)
            speed = abs(delta)
            for i, k in zip(*np.nonzero(speed > 26.8)):
                a = i * m + k
                b = a + m
                penalty = 0.00724 * (speed[i, k] - 26.8)
                mass_matrix[a, a] += penalty
                mass_matrix[b, b] += penalty
                mass_matrix[a, b] -= penalty
                mass_matrix[b, a] -= penalty
                remove = penalty * np.sign(delta[i, k]) * (speed[i, k] - 26.8)
                rhs[i, k] += remove
                rhs[i + 1, k] -= remove
            inc = np.linalg.solve(mass_matrix, rhs.ravel()).reshape(n, m)
            q += inc * min(0.98, 0.69 + 0.52 * limit, 27.0 / np.max([0.01, abs(inc).max()]))
        q[frozen] = start[frozen]
        result[:, idx] = q
    return result


def track(j, stops, poses):
    return np.column_stack([shape_line(j, stops, d) for d in np.asarray(poses).T])


def altered(p, **params):
    return tweak(np.copy(p), **params)


def arc_height(j, s, l, h0, h1, v0, v1):
    u = clamp((j - s) / (l - s))
    return h0 + (h1 - h0) * ease(u) + (l - s) * u * (1.0 - u) * (v0 * (1.0 - u) - v1 * u)


def mass(v):
    H = layout(v)[0]
    return (
        0.32 * H["pelvis"][..., 2]
        + 0.207 * H["spine"][..., 2]
        + 0.308 * H["chest"][..., 2]
        + 0.112 * H["neck"][..., 2]
        + 0.053 * H["head"][..., 2]
    )


def trajectory(j, v, p, q, apex, start, end, load, finish, before, after, depth1, depth2):
    initial = mass(p)
    peak = mass(q)
    gravity = 9810.0 / 24.0**2
    take = peak - 0.5 * gravity * (start - apex) ** 2
    land = peak - 0.5 * gravity * (end - apex) ** 2
    air = peak - 0.5 * gravity * (j - apex) ** 2
    lift = arc_height(j, load, start, depth1, take, 0.0, gravity * (apex - start))
    sink = arc_height(j, end, finish, land, depth2, -gravity * (end - apex), 0.0)
    mass1 = initial + (depth1 - initial) * ease(j, before, load)
    mass2 = depth2 + (initial - depth2) * ease(j, finish, after)
    real = np.select([j < load, j < start, j < end, j < finish], [mass1, lift, air, sink], default=mass2)
    v[:, 6] += real - mass(v)


def actuate(p, l, r):
    x = altered(p)
    for side, vals in [("L", l), ("R", r)]:
        for tag, fields, data in zip(
            ["f", "h"],
            [
                ["blade", "glide", "shrug", "upper", "lower", "carpal", "foot", "toe"],
                ["quad", "drum", "heel", "paw", "toes"],
            ],
            vals,
        ):
            tweak(x, **{side + tag + n: q for n, q in zip(fields, data)})
    return x


def airlock(v, k, j, p, body, s, t, up, fall, dx=0.0, zlift=0.0):
    fore = k[1] == "f"
    shoe = shifted(v, k + ("foot" if fore else "paw"))
    toes = shifted(v, k + ("toe" if fore else "toes"))
    clear = ankle_z(shoe, toes, fore)
    pad = pad_goals(p)[k]
    free = position(v)[k + "4"]
    dr = shoe * rads
    shift = 79.0 * (np.cos(dr) - 1.0) - 45.0 * np.sin(dr)
    floor = vec(pad[0] + dx, pad[1] + body + shift, clear + zlift)
    lift = ease(j, s, s + up) * ease(j, t, t - fall)
    target = combine(floor, free, lift)
    d0 = clamp((j - s) / (3.4 if fore else 2.84))
    d1 = clamp((t - j) / (2.9 if fore else 4.2))
    initial = 132.0 * d0**1.54 if fore else 172.0 * d0**1.08
    final = 266.0 * d1 if fore else 161.0 * d1**1.23
    low = np.minimum(initial, final) + clear
    gap = np.maximum(0.0, low - target[:, 2])
    target[:, 2] += gap
    return target


def bound(j, inspect=False):
    p = neutral
    q = anchor[2]
    low = altered(
        p,
        pelvis=4.73,
        spine=6.18,
        chest=-1.7,
        neck=12.6,
        nod=-7.8,
        pan=0.0,
        turn=-6.0,
        earL=5.4,
        earR=8.9,
        tail1=15.0,
        tail2=0.4,
        tail3=-3.0,
    )
    low = actuate(
        low,
        ([26.0, 28.0, 12.0, 39.0, -36.0, -14.0, 0.0, 0.0], [-31.0, 14.0, -50.0, 0.0, 0.0]),
        ([29.0, 22.0, 9.0, 38.0, -41.0, -16.0, 4.8, 0.0], [-35.0, 18.0, -45.0, 0.0, 0.0]),
    )
    take = altered(
        p,
        pelvis=-8.48,
        spine=-17.56,
        chest=-13.86,
        neck=-17.63,
        nod=-13.1,
        pan=-3.4,
        turn=-8.9,
        earL=-21.0,
        earR=-0.96,
        tail1=-4.0,
        tail2=-1.4,
        tail3=-6.54,
        bend1=12.54,
        bend2=13.0,
        bend3=12.64,
        lean=-3.9,
    )
    take = actuate(
        take,
        ([1.0, 1.0, -5.0, 14.0, -51.0, 15.0, 44.0, -6.0], [55.0, 23.0, 43.0, 53.0, 1.2]),
        ([-4.0, -3.0, -8.0, 12.0, -63.0, 6.0, 48.0, -4.0], [49.0, 22.0, 41.0, 61.0, 4.1]),
    )
    high = altered(
        q,
        neck=-3.7,
        spine=-10.1,
        chest=-7.43,
        pelvis=1.1,
        turn=-14.0,
        nod=-6.37,
        tail1=38.0,
        tail2=16.0,
        tail3=8.0,
        earR=-7.1,
        fanL=19.0,
        fanR=15.0,
    )
    high = actuate(
        high,
        ([-14.0, -14.0, -11.0, -25.0, -68.0, -22.0, 23.0, 1.8], [85.0, 35.0, 61.0, 93.0, 8.2]),
        ([-14.0, -12.0, -19.0, -39.0, -71.0, -31.0, 34.0, 2.6], [73.0, 29.0, 59.0, 85.0, 5.2]),
    )
    descend = altered(
        q,
        pelvis=8.1,
        spine=6.53,
        chest=12.4,
        neck=21.0,
        turn=-13.4,
        pan=-4.0,
        nod=16.0,
        earR=1.0,
        earL=-13.0,
        tail1=62.0,
        tail2=54.0,
        tail3=64.0,
        fanL=17.0,
        fanR=15.0,
    )
    descend = actuate(
        descend,
        ([-11.0, -15.0, -10.0, -48.0, -40.0, -49.0, -9.0, 1.3], [58.0, 19.0, 41.0, 83.0, 6.0]),
        ([-18.0, -23.0, -15.0, -62.0, -34.0, -33.0, -7.6, 0.5], [47.0, 19.0, 36.0, 69.0, 5.0]),
    )
    touch = altered(
        p,
        pelvis=11.43,
        spine=12.72,
        chest=12.31,
        neck=20.0,
        turn=-10.0,
        nod=12.5,
        earR=11.0,
        earL=0.12,
        tail1=49.0,
        tail2=53.0,
        tail3=57.0,
        fanL=9.0,
        fanR=8.0,
    )
    touch = actuate(
        touch,
        ([-8.0, -17.0, -6.0, -29.0, -31.0, -31.0, -1.7, 0.89], [17.0, 8.0, 23.0, 51.0, 3.7]),
        ([-16.0, -33.0, -11.0, -33.0, -28.0, -27.0, 0.0, 0.0], [-6.0, 7.0, 12.0, 41.0, 4.6]),
    )
    catch = altered(
        low, pelvis=-0.73, spine=7.4, chest=11.2, neck=14.0, nod=-4.1, tail1=7.0, tail2=19.0, tail3=49.0
    )
    catch = actuate(
        catch,
        ([13.0, -1.0, 18.0, 24.0, -36.0, -21.0, 0.0, 0.0], [-34.0, 22.0, -49.0, 1.0, 0.0]),
        ([17.0, 6.0, 14.0, 24.0, -32.0, -22.0, 0.0, 0.0], [-38.0, 14.0, -49.0, 0.0, 0.0]),
    )
    v = track(
        j,
        [0.0, 6.4, 10.0, 13.0, 16.0, 19.4, 22.0, 25.48, 32.0],
        [p, low, take, high, q, descend, touch, catch, p],
    )
    v[:, 73:77] *= pulse(j, 9.0, 16.0, 23.0)[:, None]
    trajectory(j, v, p, q, 16.0, 10.0, 22.0, 6.4, 25.48, 0.0, 32.0, 355.0, 358.0)
    displacement = -24.0 * ease(j, 0.0, 5.0) + 445.0 * clamp((j - 5.0) / 5.0) ** 1.628
    brake = -249.0 * clamp((27.0 - j) / 5.0) ** 1.268 + 15.0 * pulse(j, 22.0, 26.51, 32.0)
    d = np.where(j < 16.0, displacement, brake)
    goals = {}
    locks = {}
    for k, t in zip(
        feet,
        [
            (6.0, 22.5, 3.8, 2.52),
            (5.51, 22.0, 3.78, 2.6),
            (10.0, 25.66, 3.26, 4.0),
            (9.8, 24.97, 3.17, 4.16),
        ],
    ):
        goals[k] = airlock(v, k, j, p, d, *t)
        locks[k] = (j <= t[0]) | (j >= t[1])
    out = flat(conditioned(v, goals, locks, [0, 16, len(j) - 1]))
    return (out, goals, v) if inspect else out


def swipe(j, inspect=False):
    p = neutral
    q = anchor[5]
    watch = altered(
        p,
        height=540.0,
        neck=-6.7,
        pan=12.3,
        nod=-19.4,
        turn=13.2,
        bank=6.3,
        earR=-5.4,
        earL=29.7,
        cupR=-6.59,
        cupL=9.6,
        pelvis=-2.0,
        chest=3.1,
        look=-1.14,
        spine=1.79,
        tail1=-11.2,
        bend3=22.4,
    )
    crouch = altered(
        watch,
        pelvis=-11.3,
        spine=-4.16,
        chest=-2.4,
        neck=-11.23,
        nod=-28.2,
        pan=21.1,
        turn=19.8,
        bank=11.6,
        tail1=14.1,
        tail2=-0.76,
        tail3=-7.1,
        bend1=-11.23,
        bend2=8.73,
        bend3=2.76,
        lean=5.0,
    )
    crouch = actuate(
        crouch,
        ([18.0, 17.0, 9.0, 27.0, -27.0, -13.0, 0.0, 0.0], [-31.0, 21.0, -47.0, 0.0, 0.0]),
        ([15.0, 13.0, 9.0, 19.0, -42.0, 8.0, 11.0, 1.0], [-32.0, 22.0, -48.0, 0.0, 0.0]),
    )
    rear = altered(
        q,
        pelvis=-31.7,
        spine=-32.31,
        chest=-35.0,
        neck=-28.0,
        pan=32.8,
        nod=-31.72,
        turn=24.5,
        bank=14.5,
        earR=-9.32,
        tail1=0.56,
        tail2=6.31,
        tail3=0.6,
        bend1=-16.4,
        bend2=-9.71,
        bend3=-5.18,
    )
    rear = actuate(
        rear,
        ([-15.4, 8.0, -13.0, 21.0, -47.0, 3.0, 38.0, 2.0], [19.0, -7.0, 16.0, 41.0, -3.0]),
        ([-43.0, -11.0, 4.0, -11.3, -79.0, -11.5, 28.0, 2.0], [18.0, -11.0, -0.48, 38.0, -1.43]),
    )
    batting = altered(
        q,
        turn=25.8,
        nod=-29.5,
        bank=16.4,
        earR=-7.6,
        earL=13.26,
        Rfpivot=-23.0,
        Rftwist=6.7,
        Rfout=26.0,
        Rfin=-17.86,
        Rfupper=-77.6,
        Rflower=-116.0,
        Rfcarpal=-65.3,
        Rffoot=-28.0,
        Rfblade=-62.0,
        tail1=14.0,
        tail3=-2.0,
    )
    retract = altered(
        q,
        turn=30.68,
        nod=-21.61,
        bank=16.0,
        Rfpivot=10.0,
        Rftwist=-22.2,
        Rfout=12.6,
        Rfin=-11.9,
        Rfupper=-96.2,
        Rflower=-119.8,
        Rfcarpal=-91.0,
        Rffoot=-31.52,
        Rfblade=-75.0,
        tail1=31.4,
        tail2=25.66,
        tail3=9.34,
    )
    land = altered(
        rear,
        pelvis=-27.0,
        spine=-28.84,
        chest=-21.2,
        pan=22.56,
        bank=8.2,
        neck=-9.12,
        nod=-11.24,
        turn=22.0,
        earL=17.6,
        tail1=23.4,
        tail2=13.46,
        tail3=4.17,
        lean=3.51,
    )
    land = actuate(
        land,
        ([-12.0, 11.0, -3.0, -2.0, -42.0, 13.7, 45.0, 1.7], [14.0, -7.0, 4.0, 18.0, 0.4]),
        ([-35.0, -8.0, -5.0, -20.2, -73.0, -33.0, 36.0, 1.8], [8.0, -9.0, -1.0, 13.0, 0.6]),
    )
    drop = altered(
        crouch,
        pelvis=-6.43,
        spine=-3.76,
        chest=3.8,
        neck=6.4,
        nod=-4.67,
        turn=14.78,
        bank=3.41,
        pan=12.9,
        tail3=9.81,
    )
    drop = actuate(
        drop,
        ([1.0, -11.0, 4.0, -4.0, -18.0, -12.0, 1.6, -0.7], [-33.0, 18.0, -45.0, 0.0, 0.0]),
        ([-12.0, -17.0, 0.79, -9.7, -29.0, -14.0, 3.4, -1.0], [-29.0, 19.0, -43.0, 0.0, 0.0]),
    )
    low = altered(
        crouch,
        pelvis=4.0,
        spine=5.29,
        chest=6.11,
        neck=10.6,
        nod=-2.41,
        turn=9.31,
        bank=4.1,
        pan=9.0,
        Rffoot=0.0,
        Rftoe=0.0,
        tail1=4.5,
        tail3=18.8,
    )
    v = track(
        j,
        [0.0, 6.4, 13.0, 18.0, 20.0, 22.0, 23.66, 26.2, 29.6, 33.0, 44.0],
        [p, watch, crouch, rear, batting, q, retract, land, drop, low, p],
    )
    v[:, 73:77] *= pulse(j, 14.0, 22.0, 27.0)[:, None]
    trajectory(j, v, p, q, 22.0, 17.83, 26.15, 13.32, 31.23, 6.1, 43.0, 371.0, 363.0)
    bend(
        v,
        tail3=4.0 * pulse(j, 7.0, 12.0, 19.0) + 2.61 * pulse(j, 34.0, 38.0, 44.0),
        height=2.21 * pulse(j, 0.0, 4.0, 7.43),
    )
    dx = 15.0 * pulse(j, 7.0, 12.0, 16.0) + 16.0 * pulse(j, 27.0, 32.0, 37.0)
    dy = 44.7 * pulse(j, 8.0, 13.0, 19.0) - 37.0 * pulse(j, 25.0, 32.6, 43.0)
    goals = {}
    locks = {}
    offset = vec(dx, dy, 0.0)
    for k, t in zip(
        feet,
        [
            (13.54, 30.41, 3.62, 4.6),
            (11.84, 31.07, 4.22, 4.6),
            (17.83, 26.46, 3.21, 2.82),
            (17.59, 26.15, 3.8, 3.71),
        ],
    ):
        fore = k[1] == "f"
        wt = ease(j, t[0], t[0] + t[2]) * ease(j, t[1], t[1] - t[3])
        x = airlock(v, k, j, p, 0.0, *t)
        x -= offset * (1.0 - wt[:, None])
        goals[k] = x
        locks[k] = (j <= t[0]) | (j >= t[1])
    out = flat(conditioned(v, goals, locks, [0, 22, len(j) - 1]), dx, dy)
    return (out, {k: g + offset for k, g in goals.items()}, v) if inspect else out


def stride_ik(v, wanted):
    v = v.copy()
    G = position(v)
    for k, target in wanted.items():
        selector, base, weights, project = axes_for(v, k, G)
        fore = k[1] == "f"
        q = base.copy()
        if fore:
            weights = np.array([10.21, 10.9, 6.56, 5.31, 4.89, 4.1, 4.94, 13.34, 16.64])
        else:
            weights = np.array([14.38, 12.33, 13.21, 6.42, 6.12, 5.17])
        m, n = len(q), len(weights)
        e = np.eye(n)
        limits = (
            [(e[0] - e[1], -19.14, 100.0), (e[2] - e[1], -13.0, 77.0)]
            if fore
            else [(e[1] - e[0], -47.61, 84.0), (e[1] - e[2], -27.41, 103.0)]
        )
        for it in range(30):
            p, jac = project(q)
            sigma = 0.011 + max(0.0, 3.2 - it * 0.19) ** 2
            desired = target - p + np.einsum("nji,nj->ni", jac, q - base)
            W = jac * weights[None, :, None]
            M = W.transpose(0, 2, 1) @ W + np.eye(3) * sigma**2
            T = W @ np.linalg.inv(M)
            free = apply(T, desired)
            proj = np.eye(n) - T @ W.transpose(0, 2, 1)
            for direction, lo, hi in limits:
                axis = weights * direction
                value = base @ direction + free @ axis
                solve = proj @ axis
                inv = 1.0 / np.maximum(1.0e-6, solve @ axis)
                adjust = (np.clip(value, lo, hi) - value) * inv
                free += solve * adjust[:, None]
                proj -= np.einsum("ni,nj,n->nij", solve, solve, np.where(adjust != 0.0, inv, 0.0))
            qp = base + weights * free
            delta = qp - q
            scale = np.maximum(1.0, np.max(abs(delta) / weights, axis=1) * 0.67)
            q += delta / scale[:, None] * min(0.911, 0.563 + 0.021 * it)
        v[:, selector] = q
    return v


step_period = 29.0
step_distance = 857.0
walk_duration = 145.0


def walk_path(j):
    def coast(t):
        edge = 16.0
        a = clamp(1.0 - t / edge)
        return edge * (a**3 - 0.5 * a**4)

    t = np.clip(j, 0.0, walk_duration)
    return (t + coast(t) - coast(walk_duration - t) - 8.0) * step_distance / step_period


def phases(j, k):
    u = j / step_period
    fore = k[1] == "f"
    delay = 0.087 + (0.5 if k[0] == "L" else 0.0) + (0.0 if fore else 0.237)
    take = 0.652 if fore else 0.624
    start = step_period * (np.floor(u + delay) - delay)
    lift = start + take * step_period
    land = start + step_period
    a = np.maximum(lift, 0.0)
    b = np.minimum(land, walk_duration)
    swing = clamp((j - a) / np.maximum(0.01, b - a))
    return u + delay - np.floor(u + delay), swing, start, land, take, delay


def snow_walk(j, inspect=False):
    pads = pad_goals(neutral)
    distance = walk_path(j)
    u = j / step_period
    t = 2.0 * pi * (u + 0.087)
    mix = ease(j, 0.0, 19.0) * ease(j, walk_duration, walk_duration - 19.0)
    sn = np.sin(t)
    cs = np.cos(t)
    look = np.sin(pi * u - 0.74)
    bob = np.cos(2.0 * t - 3.92)
    load = np.cos(2.0 * t - 1.23)
    peak = np.cos(t - 1.95)
    lx = -11.62 * peak * mix
    v = repeat(neutral, j)
    tweak(
        v,
        height=535.47 - 9.9 * bob - 4.4 * load,
        pelvis=-2.61 + 1.88 * load,
        spine=1.73 - 3.67 * bob - 1.4 * load,
        chest=2.3 - 0.3 * bob + 2.12 * load,
        lean=-2.97 * peak,
        look=3.13 * cs + 0.94 * sn,
        neck=28.27 - 1.72 * load + 1.89 * bob + 0.91 * look,
        pan=3.67 * look + 1.09 * cs - 3.32,
        nod=13.6 + 0.63 * bob + 0.79 * load + 1.66 * look,
        turn=9.21 * look + 1.35 * sn - 5.22,
        bank=1.08 * peak + 1.71 * look,
        earL=19.37 + 3.74 * look + 1.22 * sn,
        earR=22.67 - 4.42 * look - 1.37 * cs,
        fanL=4.66 + 1.14 * look,
        fanR=3.88 - 2.1 * look,
        cupL=-8.7 + 8.1 * look,
        cupR=4.4 - 11.71 * look,
        tail1=31.94 + 1.74 * load,
        tail2=45.19 + 2.33 * load + 2.17 * bob,
        tail3=57.8 + 3.31 * bob + 4.1 * look,
        bend1=5.81 * sn + 4.61 * cs,
        bend2=8.72 * sn - 4.6 * cs,
        bend3=9.83 * sn - 11.21 * cs + 4.7 * look,
    )
    wants = {}
    for k in feet:
        fore = k[1] == "f"
        sign = 1 if k[0] == "L" else -1
        phase, swing, start, land, take, delay = phases(j, k)
        step = cycloid(swing)
        offset = -556.0 if fore else 77.0
        x = sign * (56.0 if fore else 62.0)
        pad = pads[k]

        def stops(a):
            enter = a < 0.0
            leave = a > walk_duration - min(delay, take) * step_period - 0.001
            reach = offset - walk_path(a)
            return np.where(enter | leave, pad[0], x), np.where(
                enter, pad[1], np.where(leave, pad[1] - walk_path(walk_duration), reach)
            )

        xx, yy = stops(start)
        nx, ny = stops(land)
        phase = np.where(phase < take, phase, take + (1.0 - take) * swing)
        support = pulse(phase, 0.003, 0.326, 0.654)
        through = np.sin(pi * swing) ** 1.68
        lift = pulse(swing, 0.015, 0.41, 0.93)
        catch = pulse(swing, 0.41, 0.763, 0.99)
        crest = pulse(phase, 0.477, take, 0.883)
        run = ease(j, 0.0, 9.0) * ease(j, walk_duration, walk_duration - 9.0)
        pace = (0.49 + 0.51 * run) * ease(j, 0.0, 3.1) * ease(j, walk_duration, walk_duration - 2.84)
        reach = np.cos(2.0 * pi * (phase - 0.036))
        trail = np.sin(2.0 * pi * phase)
        if fore:
            shoe = pace * (16.1 * crest + 75.3 * lift + 8.62 * catch)
            toe = -0.257 * shoe + 15.0 * lift
            height = pace * (44.0 * lift + 46.0 * catch + 32.0 * through)
            side = sign * (18.4 * through + 4.33 * lift)
            glide = -32.8 * reach - 4.31 * trail + 9.9 * crest
            shrug = -16.3 + 25.4 * support - 17.53 * lift - 10.5 * catch
            mods = dict(
                blade=-2.7 - 14.63 * reach + 1.46 * trail,
                glide=glide,
                shrug=shrug,
                lift=3.45 * support - 4.61 * trail,
                upper=3.77 - 19.0 * reach + 13.94 * lift - 9.24 * catch,
                lower=-2.8 - 19.3 * reach - 22.9 * through - 5.22 * catch,
                carpal=-2.91 - 19.34 * reach + 43.4 * lift - 9.84 * catch,
                out=1.6 + 3.14 * lift,
            )
            mods.update(
                foot=shoe,
                toe=toe,
                pivot=sign * (2.47 * reach + 1.5 * crest),
                twist=sign * (2.3 - 2.47 * reach - 1.5 * crest - 7.67 * lift),
                ankle=0.76 + 3.9 * lift,
                roll=-sign * 7.18 * lift,
            )
        else:
            shoe = pace * (41.81 * crest + 48.7 * lift - 6.11 * catch)
            toe = -0.288 * shoe + 8.91 * lift
            height = pace * (46.7 * lift + 26.0 * catch + 23.6 * through)
            side = sign * (13.4 * through + 5.0 * catch)
            mods = dict(
                quad=-2.0 - 21.41 * reach - 16.89 * through - 7.3 * catch,
                drum=4.8 - 15.2 * reach + 12.91 * lift,
                heel=-5.28 - 37.34 * reach - 6.57 * catch + 11.11 * crest,
                turn=sign * (2.6 + 6.6 * lift),
                twist=sign * (1.1 - 5.54 * lift),
                paw=shoe,
                toes=toe,
                ankle=3.91 * lift,
                out=4.26 + 3.51 * lift,
                roll=-sign * 4.57 * through,
            )
        tweak(v, **{k + n: y for n, y in mods.items()})
        tor = shoe * rads
        roll = (
            (78.0 * (np.cos(tor) - 1.0) - 45.0 * np.sin(tor))
            * ease(phase, 0.492, take)
            * ease(swing, 0.47, 0.0)
        )
        gx = xx + (nx - xx) * step + side * pace - lx
        gy = yy + (ny - yy) * step + distance + roll
        gz = ankle_z(shoe, toe, fore) + height
        wants[k] = vec(gx, gy, gz)
    rising = combine(neutral, v, mix)
    for k in feet:
        for name in ["foot", "toe", "roll"] if k[1] == "f" else ["paw", "toes", "roll"]:
            rising[:, keys.index(k + name)] = shifted(v, k + name)
    result = stride_ik(rising, wants)
    result[(j == 0.0) | (j == walk_duration)] = neutral
    crests = []
    for k in ("Lf", "Rf"):
        phase = phases(j, k)[0]
        rise = pulse(phase, -0.029, 0.331, 0.704) + 0.11 * pulse(phase, 0.566, 0.721, 0.993)
        crests.append(rise * mix)
    f = flat(np.column_stack([result, *crests]), lx)
    return (f, wants, distance) if inspect else f


clips = {}


def motion(label, j, n):
    if label not in clips:
        t = np.arange(n + 1, dtype=float)
        builders = {
            "idle": idle,
            "walk": travel,
            "lie_down": settle,
            "get_up": lambda t: settle(t, up=True),
            "seated": lounge,
            "rest": relax,
            "swat": rake,
            "jump": bound,
            "high_swat": swipe,
            "snow_walk": snow_walk,
        }
        f = builders[label](t)
        if not np.isfinite(f).all():
            raise ValueError(label)
        clips[label] = f
    return clips[label][j]
