from mathutils.bvhtree import BVHTree

cat = D.objects["Body"]
bodytree = BVHTree.FromPolygons(
    [v.co for v in cat.data.vertices], [f.vertices[:] for f in cat.data.polygons]
)


def skin_y(x, z):
    x, z = np.broadcast_arrays(x, z)

    def hit(q, h):
        pt = bodytree.ray_cast((0.001 * q, -0.803, 0.001 * h), (0.0, 1.0, 0.0))[0]
        return 1000 * pt[1] if pt is not None else -405.0

    return np.array([hit(q, h) for q, h in zip(x.ravel(), z.ravel())]).reshape(x.shape)


def source_pixels(image):
    w, h = image.size
    pix = np.empty((h, w, 4), np.float32)
    image.pixels.foreach_get(pix.ravel())
    linear = pix[::-1, :, :3].clip(0.0, 1.0)
    return np.where(linear < 0.0031308, linear * 12.92, 1.055 * np.power(linear, 1.0 / 2.4) - 0.055)


facelum = source_pixels(D.images["Winter reference"]).mean(2)


class Details:
    def __init__(self):
        self.pt = []
        self.poly = []
        self.col = []
        self.joints = []
        self.labels = []
        self.index = 0

    def add(self, p, f, c, bone="head", label="Skin"):
        q = np.asarray(p).reshape(-1, 3)
        color = np.broadcast_to(c, np.asarray(p).shape).reshape(-1, 3)
        faces = np.asarray(f)
        self.pt.append(q)
        self.poly.append(faces + self.index)
        self.col.append(color)
        self.joints.append((bone, self.index, self.index + len(q)))
        self.labels.append((label, len(faces)))
        self.index += len(q)

    def place(self, p, c, bone="head", label="Skin", wrap=False, flip=False):
        self.add(p, panel(*p.shape[:2], wrap=wrap, flip=flip), c, bone, label)

    def line(self, path, radii, c, bone="head", n=6, label="Skin"):
        path = np.asarray(path)
        t = unit(np.gradient(path, axis=0))
        d = np.eye(3)[np.argmin(np.max(abs(t), axis=0))]
        ax, bx = basis(t, d)
        a = np.arange(n) * 2 * pi / n
        pts = path[:, None, :] + np.broadcast_to(radii, (len(t),))[:, None, None] * (
            ax[:, None, :] * np.cos(a)[None, :, None] + bx[:, None, :] * np.sin(a)[None, :, None]
        )
        mat = np.broadcast_to(c, (len(t), 3))[:, None, :]
        self.place(pts, mat, bone, label, True)

    def arrays(self):
        return np.concatenate(self.pt), np.concatenate(self.poly), np.concatenate(self.col)


def iris_base(x, z, s):
    dx = x - s * 42.611
    dz = z - 658.47
    a = np.arctan2(dz, dx)
    r = np.sqrt((dx * 1.067) ** 2 + (dz * 0.987) ** 2) / 14.48
    grain = (
        0.041 * np.sin(a * 47.0 + r * 3.0)
        + 0.026 * np.sin(111.0 * a + 0.30 * np.sin(a * 22.0) + 1.5 * r)
        + 0.013 * np.cos(145.0 * a + r * 13)
        + 0.014 * np.sin(a * 88.0 + r * 5.7)
    )
    furrow = 0.5 + 0.5 * np.cos(a * 9 + np.sin(a * 4.1) + 5.32 + r * 4)
    tendril = np.sin(a * 61 + np.sin(29 * a + r * 3.66) * 0.74 + 2.3 * r)
    grain += 0.061 * tendril * bell(r, 0.491, 0.242) + 0.037 * np.cos(
        93.0 * r + 6.0 * np.sin(a * 2.76)
    ) * bell(r, 0.396, 0.138)
    gold = (
        0.517
        + grain * (0.341 + 0.805 * r)
        + 0.058 * furrow
        + 0.057 * bell(r, 0.62, 0.24)
        - 0.147 * bell(r, 0.32, 0.214)
    )
    gold *= 1.0 - 0.237 * smooth(r, 0.729, 0.961)
    gold *= 0.684 + 0.316 * smooth(dz, 6.7, -2.6)
    gold += 0.021 * bell(dz, -5.0, 5.3)
    core = pack(gold * 1.028, gold * 0.926 - 0.017 * (0.5 - furrow), gold * 0.651 + 0.021 * furrow)
    iris = mix(core, [0.139, 0.098, 0.059], smooth(r, 0.819, 1.03))
    iris = mix(iris, [0.065, 0.05, 0.044], smooth(r, 0.91, 1.081))
    pupil = np.sqrt(((dx + s * 0.148) / 2.784) ** 2 + ((dz - 0.052) / 3.226) ** 2)
    return mix([0.031, 0.034, 0.039], iris, smooth(pupil, 0.837, 1.136))


def corners(u):
    phi = np.clip(1 - u * u, 0, 1) ** 0.749
    c = 658.49 + 2.826 * u - 7.81 * bell(u, -1.0, 0.306) + 0.874 * bell(u, 0.842, 0.217)
    return c - (10.64 - 0.823 * u + 1.31 * bell(u, -0.147, 0.372)) * phi, c + (
        6.823 - 1.333 * u + 0.769 * bell(u, 0.017, 0.491)
    ) * phi


def lens_y(u, z):
    dz = z - 656.87
    arc = np.sqrt(np.maximum(6, 21.241**2 - (16.89 * u) ** 2 - (dz * 0.924) ** 2))
    return -563.31 - arc + 6.729 * u + 0.007 * dz - 0.771 * bell(u, -0.021, 0.839) * bell(dz, 0.0, 14.9)


def orbital(s):
    m, n = 52, 99
    u, v = np.meshgrid(np.linspace(-0.99999, 0.99999, n), np.linspace(0, 1, m))
    lo, hi = corners(u)
    z = lo + v * (hi - lo)
    x = s * (42.32 + 16.93 * u)
    y = np.minimum(lens_y(u, z), skin_y(x, z) - 0.492)
    iris = iris_base(x, z, s)
    wet = smooth(v, 0.0, 0.129) * smooth(v, 1.0, 0.746)
    iris *= 0.389 + 0.611 * wet[..., None]
    amber = bell(v, 0.365, 0.314) * bell(u, 0.45, 0.36)
    iris += amber[..., None] * np.array([0.038, 0.036, 0.022])
    film.place(pack(x, y, z), iris, "head", "Cornea", flip=s < 0)
    width = smooth(v, 0.0, 0.38) * smooth(v, 1.0, 0.687)
    recess = 0.125 + (1.0 - u * u) ** 1.17 * width * (1.807 + 0.441 * bell(z, 658.0, 4.58))
    inner_y = np.minimum(y + recess, skin_y(x, z) - 0.227)
    optics.place(pack(x, inner_y, z), iris, "head", "Stroma", flip=s < 0)
    a, h = np.meshgrid(np.linspace(0, 2 * pi, 124, endpoint=False), np.linspace(0, 1, 23))
    u = np.cos(a)
    b = np.sin(a)
    lo, hi = corners(u)
    z = np.where(b > 0, hi, lo)
    x = s * (42.32 + 16.93 * u)
    y = np.minimum(lens_y(u, z), skin_y(x, z) - 0.492)
    inner = smooth(u, -0.57, -0.993)
    outer = smooth(u, 0.26, 0.97)
    above = smooth(b, -0.15, 0.131)
    width = 4.7 + 0.712 * above + 0.97 * outer + 1.216 * inner
    ex = width * (u - 0.092 * inner) + 0.87 * outer
    ez = width * (b + 0.251 * u) - 5.93 * inner
    xnew = x + s * ex * h
    znew = z + ez * h
    deep = skin_y(xnew, znew)
    blend = smooth(h, 0, 1)
    raised = (
        0.284 * bell(h, 0.113, 0.176)
        + (0.341 + 1.217 * above) * bell(h, 0.412, 0.321)
        + 0.626 * above * bell(h, 0.627, 0.244) * bell(u, 0.319, 0.419)
    )
    ynew = (1 - blend) * (y - 0.141) + blend * (deep + 0.21) - raised
    ynew = np.minimum(ynew, deep - 0.55 + 0.684 * smooth(h, 0.826, 0.999))
    wet_tone = (
        0.066
        + 0.012 * np.cos(5 * a + 0.43)
        + 0.044 * above
        + 0.066 * bell(h, 0.073, 0.084) * smooth(b, -0.32, -0.93)
    )
    face_color = pack(wet_tone, wet_tone * 0.812, wet_tone * 0.735)
    lid = (
        0.123
        + 0.118 * (1.0 - above)
        + 0.516 * inner
        + 0.026 * outer
        + 0.018 * np.sin(11 * a)
        + 0.034 * bell(u, 0.416, 0.348)
    )
    wall = (
        0.927
        - 0.772 * inner
        - 0.288 * above
        - 0.128 * outer * above
        - 0.128 * outer
        + 0.047 * np.sin(21 * a + 2 * h)
        + 0.042 * np.sin(a * 34.0 + 1.73 * h)
    )
    tone = mix(face_color, pack(wall, wall * 0.967, wall * 0.941), smooth(h - lid, -0.044, 0.226))
    features.place(pack(xnew, ynew, znew), tone, "head", "Lid", wrap=True, flip=s > 0)
    t = np.linspace(0, 1, 17)
    x = s * (26.4 - 4.71 * t + 0.98 * np.sin(pi * t))
    z = 648.79 - 13.51 * t
    y = skin_y(x, z) - 0.341
    features.line(pack(x, y, z), 1.465 * (1 - t) ** 0.903 + 0.049, [0.128, 0.095, 0.086], n=7, label="Lid")
    t = np.linspace(0, 1, 16)
    x = s * (58.76 + 13.61 * t)
    z = 661.58 - 1.254 * t + 0.997 * np.sin(t * pi)
    y = skin_y(x, z) - 0.545
    tint = 0.466 + 0.256 * t
    features.line(
        pack(x, y, z), 0.442 * (1.0 - t) + 0.059, pack(tint, tint * 0.804, tint * 0.679), n=7, label="Lid"
    )
    for i in range(64):
        u = rng.uniform(-0.941, 0.997)
        x = s * (42.32 + 16.93 * u)
        z = corners(u)[1]
        y = min(lens_y(u, z), skin_y(x, z) - 0.492)
        path = pack(
            x + s * rng.uniform(1.17, 5.67) * t,
            y - 0.37 - rng.uniform(1.08, 4.21) * t,
            z + 0.798 + rng.uniform(0.01, 2.43) * t + 0.863 * np.sin(t * 1.83),
        )
        shade = rng.uniform(0.121, 0.426)
        filaments.line(
            path, 0.067 * (1.0 - t * 0.993), [shade, shade * 0.889, shade * 0.787], n=3, label="Down"
        )


features = Details()
optics = Details()
film = Details()
filaments = Details()
for sign in [1, -1]:
    orbital(sign)


def nose():
    u, t = np.meshgrid(np.linspace(-1.0, 1.0, 149), np.linspace(0.0, 1.0, 69))
    a = np.abs(u)
    x = 22.41 * u

    def shape(r):
        lower = 580.46 + 9.97 * r**1.826 + 6.27 * r**4.364 + 6.54 * r**11
        top = 602.347 + 2.14 * bell(r, 0.453, 0.303) - 1.46 * bell(r, 0.852, 0.168) + 2.93 * r**10
        return lower, lower + (top - lower) * (1.0 - r**31)

    bottom, top = shape(a)
    z = bottom + (top - bottom) * t

    def mu(a, z):
        dx = (a - 0.528) / 0.224
        v = z - 590.87 - 1.961 * dx + 2.37 * dx * dx
        nares = np.sqrt(dx**2 + (v / 4.13) ** 2)
        upper = bell(nares, 1.28, 0.387) * smooth(v, -1.814, 3.152)
        fissure = bell(a, 0.759, 0.163) * bell(z - 22.8 * (a - 0.741), 593.41, 1.972)
        hill = bell(a, 0.647, 0.297) * bell(z, 597.78, 6.6)
        return nares, upper, fissure, hill

    depth, crest, edge, hill = mu(a, z)
    bulge = 1.51 + 4.263 * np.sin(0.164 + t * 2.783) ** 0.781
    bulge *= 1.0 - 0.424 * a * a
    bulge += 3.947 * hill + 1.271 * crest
    bulge -= bell(a, 0.0, 0.046) * (0.343 + 0.658 * (1.0 - t))
    bulge *= 1.0 - 0.934 * bell(depth, 0, 0.911)
    bulge *= 1.0 - 0.397 * edge
    bulge *= 1.0 - 0.972 * a**14
    pits = 0.019 * np.sin(x * 5.81 + z * 2.86 + 0.49 * np.cos(z * 7)) + 0.031 * rng.standard_normal(x.shape)
    pits += 0.044 * np.sin(3.1 * x + 7.381 * np.sin(0.441 * z)) * np.sin(3.216 * z + 0.396 * np.cos(2.1 * x))
    y = skin_y(x, z) - np.maximum(0.149, bulge + pits)
    pink = (
        0.573
        + 0.058 * t
        - 0.016 * a
        + 0.023 * np.cos(a * pi * 4.26)
        + 0.693 * pits
        + 0.088 * hill
        + 0.047 * crest
    )
    color = pack(0.849 * pink, 0.661 * pink, 0.584 * pink)
    rim = np.maximum(smooth(t, 0.281, 0.077), smooth(t, 0.827, 1.034) * 0.936)
    rim = np.maximum(rim, smooth(a, 0.709, 0.946) * 0.906)
    color = mix(color, [0.176, 0.124, 0.111], rim)
    color = mix(color, [0.152, 0.087, 0.074], bell(u, 0, 0.041) * (0.087 + 0.732 * (1.0 - t)))
    color = mix(color, [0.037, 0.028, 0.026], np.maximum(smooth(depth, 1.319, 0.758), edge))
    features.place(pack(x, y, z), color, "head", "Rhinarium")
    for topedge in (True, False):
        x0 = x[-1] if topedge else x[0]
        y0 = y[-1] if topedge else y[0]
        z0 = z[-1] if topedge else z[0]
        a, h = np.meshgrid(np.abs(u[0]), np.linspace(0, 1.0, 13))
        xc = x0 * (1.0 + 0.125 * h)
        zc = z0 + h * (4.12 if topedge else -3.47) * (1.0 - a**9)
        deep = skin_y(xc, zc)
        yc = y0 + (deep + 0.379 - y0) * h**1.029
        grey = 0.468 + 0.084 * np.sin(xc * 0.343 + zc * 0.794) + rng.normal(0.0, 0.041, a.shape)
        grey -= 0.118 * bell(a, 0.246, 0.461) * smooth(h, 0.806, 0.0)
        cb = mix(
            [0.175, 0.122, 0.1] if topedge else [0.11, 0.081, 0.075],
            pack(grey, grey * 0.958, grey * 0.938),
            smooth(h, 0.021, 0.716),
        )
        features.place(pack(xc, yc, zc), cb, label="Rhinarium", flip=not topedge)
    for s in [-1, 1]:
        r = np.linspace(0.0, 1.0, 56)
        x = s * (13.16 + 6.631 * r + 2.63 * r * r)
        z = 590.22 + 3.19 * (1.0 - np.exp(-7.11 * r)) + 12.82 * r**3.173
        v = np.minimum(0.999, abs(x) / 22.41)
        lo, hi = shape(v)
        along = np.clip((z - lo) / np.maximum(0.641, hi - lo), 0.0, 1.0)
        depth, crest, edge, hill = mu(v, z)
        height = (
            (1.56 + 4.61 * np.sin(0.087 + 2.93 * along) ** 0.773) * (1.0 - 0.413 * v * v)
            + 3.566 * hill
            + 1.212 * crest
        )
        height *= 1.0 - 0.846 * bell(depth, 0, 0.913)
        y = skin_y(x, z) - 0.431 - height * (1.0 - 0.497 * edge) * (1.0 - 0.94 * v**12)
        rad = 0.401 + 0.891 * bell(r, 0.241, 0.192) + 0.853 * bell(r, 0.711, 0.337) - 0.61 * r**7
        shade = 0.097 + 0.12 * r**2.67
        features.line(pack(x, y, z), rad, pack(shade, shade * 0.742, shade * 0.661), n=7, label="Rhinarium")
    t = np.linspace(0, 1, 26)
    z = 583.18 - t * 15.49
    x = np.zeros_like(z)
    y = skin_y(x, z) - 0.721 - 0.48 * bell(z, 581.26, 2.346)
    features.line(pack(x, y, z), 0.826 - 0.463 * t + 0.737 * t**4, [0.139, 0.108, 0.093], n=9, label="Lid")


def pore(j, k):
    return 11.68 + 8.531 * k + 5.78 * j + 0.57 * math.sin(
        k * 1.76 + j * 0.947
    ), 574.86 + 6.02 * j + k * 0.211 + k * k * 0.192 + 0.527 * j * k + 0.523 * math.sin(k * 2.38 + j)


def whiskers(s):
    a = np.linspace(0, 1, 63)
    x = s * (0.01 + 47.81 * a)
    z = 564.55 + 3.361 * bell(a, 0, 0.142) + 2.697 * a**2.516 - 0.862 * bell(a, 0.461, 0.342)
    y = skin_y(x, z)
    shade = 0.107 + 0.158 * a**2.13
    features.line(
        pack(x, y - 0.514, z),
        0.949 * (1.0 - a**1.986) + 0.227,
        pack(shade, shade * 0.764, shade * 0.639),
        n=9,
        label="Lid",
    )
    t = np.linspace(0, 1, 28)
    for j in range(3):
        for k in range(5):
            d, z = pore(j, k)
            x = s * (d + rng.uniform(-0.711, 0.711))
            z += rng.uniform(-0.69, 0.92)
            y = skin_y(x, z)
            rot = 0.112 + 0.232 * k / 4.0 + rng.uniform(-0.11, 0.12)
            b = np.linspace(-1, 1, 10)
            xp = x + s * b * rng.uniform(1.826, 2.612)
            zp = z + b * rot * 2.31
            yp = skin_y(xp, zp) - 0.096
            shade = rng.uniform(0.123, 0.262)
            features.line(
                pack(xp, yp, zp),
                (0.139 + 1.071 * np.sqrt(1 - b * b)) * rng.uniform(0.847, 1.211),
                [shade, 0.876 * shade, 0.74 * shade],
                n=7,
            )
            if k == 0 and j < 2:
                continue
            length = rng.uniform(83.0, 141.0) + 6.84 * k - 3.376 * j
            ext = rng.uniform(8.76, 15.46) - k * 1.21
            retreat = rng.uniform(1.087, 1.437) + 0.076 * k - 0.084 * j
            drop = rng.uniform(37, 68.5) + 7.33 * (2 - j)
            lift = rng.uniform(-5.23, 9.26) + 4.13 * j + 1.143 * k
            turn = rng.uniform(-0.192, 0.069)
            if k == 1:
                retreat -= 0.069
                ext += 2.71
                length *= 0.857
            if k == 2 and j == 1:
                drop *= 1.171
                lift -= 11.67
            if k == 3 and j == 0:
                lift = -4.24
                retreat = 1.247
            rad = rng.uniform(0.226, 0.327) * (1.0 - 0.977 * t) ** 0.818
            path = pack(
                x + s * length * (1.073 * t - 0.073 * t * t + turn * t**3),
                y
                - 0.695
                - ext * (0.311 * t + 0.906 * np.sin(2.086 * t))
                + retreat * length * (0.624 * t + 0.417 * t**2.182),
                z + lift * np.sin(1.911 * t) - drop * t**2.146,
            )
            tone = rng.uniform(1.033, 1.311)
            col = mix([0.27, 0.236, 0.218], [tone, tone * 0.985, tone * 0.968], smooth(t, 0.0, 0.107))
            filaments.line(path, rad, col, "vibrissa_L" if s > 0 else "vibrissa_R", n=6, label="Whisker")
    for j in range(12):
        x = s * rng.uniform(2.81, 36.78)
        z = rng.uniform(550.0, 572.0)
        y = skin_y(x, z) - 0.821
        start = pack(x, y, z)
        outward = rng.uniform(0.363, 0.949)
        length = rng.uniform(8.4, 28.31)
        side = rng.uniform(-0.276, 0.576)
        path = start + length * pack(
            s * (side * t + 0.153 * t * t), -outward * (t - 0.179 * t * t), -t * (0.569 + 0.45 * t)
        )
        filaments.line(path, 0.123 * (1.0 - 0.993 * t), [0.921, 0.903, 0.896], n=4, label="Whisker")
    for j in range(7):
        x = s * (36.0 + 6.49 * j)
        z = rng.uniform(677, 701)
        y = skin_y(x, z) - 0.643
        dx = rng.uniform(17, 47)
        dz = rng.uniform(11, 43)
        dy = rng.uniform(6, 24)
        path = pack(
            x + s * dx * (0.781 * t + 0.27 * t * t),
            y - dy * np.sin(t * 2.14) + 11.0 * t * t,
            z + dz * (0.791 * t + 0.213 * np.sin(2.35 * t)),
        )
        filaments.line(path, 0.134 * (1 - 0.982 * t), [0.797, 0.778, 0.751], n=4, label="Whisker")


nose()
for sign in [1, -1]:
    whiskers(sign)


def auricle(sign):
    which = "L" if sign > 0 else "R"
    bone = "ear_" + which
    stops = np.array(
        [
            (652, 66, -456, 20, 23),
            (665, 69, -459, 30, 29),
            (676, 71, -462, 39, 33),
            (692, 72, -464, 45, 34),
            (712, 75, -460, 46, 35),
            (732, 79, -456, 43, 33),
            (749, 85, -452, 40, 30),
            (765, 93, -448, 36, 23),
            (779, 101, -445, 28, 18),
            (793, 109, -443, 20, 14),
            (801, 114, -442, 15, 10),
            (806, 117, -442, 10, 6),
            (809, 119, -441, 0.3, 0.4),
        ],
        float,
    )

    def pinnaz(a, z):
        xc, yc, w, h = [np.interp(z, stops[:, 0], r) for r in stops.T[1:]]
        yc = yc - 18.28 - 17.39 * bell(z, 747.0, 57.0) + 4.3 * bell(z, 688.0, 34.0)
        xc = xc - 1.91 - 3.16 * bell(z, 695.0, 38.0) + 4.51 * bell(z, 749.0, 36.0)
        u, v = np.cos(a), np.sin(a)
        axis = 0.454 + 0.149 * smooth(z, 765.0, 706.0) - 0.051 * bell(z, 793.0, 17.0)
        d = smooth(v, 0.291, -0.331)
        pit = smooth(z, 679.0, 712.0) * smooth(z, 809.0, 778.0)
        lobe = bell(z - 12.1 * u, 699.0, 16.83) * bell(u, 0.677, 0.383)
        rim = bell(u, 0.802, 0.134) + 0.68 * bell(u, -0.848, 0.125)
        foldline = 729.3 + 11.8 * np.sin(4.11 * (u - 0.69)) + 1.1 * u
        tragus = bell(z, foldline, 5.91) * bell(u, 0.454, 0.358)
        cup = bell(u, 0.489 - 0.298 * bell(z, 729.0, 16.0), 0.245) * bell(z, 742.0, 22.3)
        root = bell(u, 0.784 - 0.194 * bell(z, 721.0, 14.0), 0.097) * bell(z, 726.0, 18.2)
        helix = bell(u, 0.882 - 0.071 * bell(z, 717, 19), 0.078) * bell(z, 735.0, 35.0)
        notch = bell(z - 16.0 * u, 699.8, 6.5) * bell(u, 0.633, 0.362)
        fold = bell(z + 11.0 * u, 721.0, 6.36) * bell(u, 0.475, 0.312)
        recess = bell(u, 0.112, 0.609) + 0.621 * bell(u, 0.225, 0.211)
        ridge = 0.342 * bell(z - 13.58 * u, 703.0, 6.13) * bell(u, -0.307, 0.36)
        outside = bell(u, 0.921, 0.132) * bell(z, 752.0, 37.0)
        shell = 0.991 * w * (1.0 - 0.073 * bell(z, 698.0, 21.0))
        x = shell * u + 0.066 * w * d * rim * (1.0 - u * u)
        bowl = v + 0.771 * d * v * v * pit * recess - 0.471 * d * pit * rim
        y = 0.844 * h * (bowl - d * (0.954 * notch + 0.567 * fold + ridge) * v * v + 0.117 * outside)
        y += (
            d
            * pit
            * (
                3.57 * u
                + 3.81 * bell(u, 0.549, 0.228)
                + 5.81 * cup
                - 12.13 * helix
                + 10.43 * root
                - 10.94 * tragus
            )
        )
        y -= d * 5.42 * bell(u, -0.737, 0.191) * bell(z, 747.0, 39.0)
        x += d * (1.91 * helix - 6.11 * root + 0.72 * cup)
        x += 3.18 * bell(z, 785.0, 17.0) * bell(u, 0.65, 0.42) - 1.14 * bell(z, 790.0, 13.0) * bell(
            u, -0.79, 0.24
        )
        x1 = xc + x * np.cos(axis) - y * np.sin(axis) - 1.39 * bell(z, 748.0, 67.0) - 2.31 * notch
        y1 = yc + x * np.sin(axis) + y * np.cos(axis)
        z1 = z - 2.88 * lobe + 5.93 * bell(z, 724.0, 47.0) * u * u + 5.46 * bell(z, 728.0, 47.0)
        z1 -= 1.99 * bell(z, 798.0, 10.0) * (u - 0.391)
        z1 += 4.39 * bell(z, 720.0, 22.0) * d * (1.23 * helix - 1.43 * root + tragus)
        charcoal = bell(u, -0.902, 0.082) * smooth(z, 722.0, 791.0)
        bowl = bell(u, 0.219, 0.478) * bell(z, 731.0, 48.0)
        tone = (
            0.648
            - 0.237 * bowl
            - 0.354 * charcoal
            + 0.142 * rim
            - 0.321 * outside
            - 0.227 * lobe
            + 0.354 * notch
        )
        tone += 0.462 * helix - 0.727 * root - 0.152 * cup + 0.393 * tragus
        tone += (
            0.026 * np.cos(u * 28.31 + z * 0.319)
            + 0.219 * fold
            - 0.157 * bell(z - 11 * u, 713, 6) * bell(u, 0.46, 0.32)
        )
        tone = np.clip(tone, 0.067, 0.949)
        inner = pack(tone * 1.021 + 0.003, tone * 0.924, tone * 0.866)
        backmask = bell(u, 0.13, 0.64) * bell(z, 734.0, 27.0)
        back = 0.313 + 0.479 * backmask - 0.146 * smooth(z, 744.0, 795.0)
        outer = pack(back, back * 0.978, back * 1.041)
        color = mix(outer, inner, smooth(v, 0.11, -0.364))
        seam = smooth(z, 717 + u * 14, 775 + u * 7) * smooth(-u, 0.77, 0.954) + 0.731 * smooth(
            z, 739.0, 787.0
        ) * smooth(u, 0.838, 0.981)
        color = mix(color, [0.07, 0.057, 0.049], np.maximum(np.clip(seam, 0, 1), smooth(z, 799.0, 808.0)))
        return pack(sign * x1, y1, z1), color

    a, z = np.meshgrid(np.arange(112) * 2 * pi / 112.0, np.linspace(652, 809, 86))
    p, c = pinnaz(a, z)
    features.place(p, c, bone, "Pinna", True, sign < 0)
    for j in range(187):
        t = np.linspace(0, 1, 16)
        low = rng.uniform(789.0, 805.6)
        a = rng.uniform(0.0, 2.0 * pi)
        source, _ = pinnaz(a, low)
        pivot = np.array([116.3 * sign, -461.0, 802.0])
        delta = source - pivot
        delta[0] *= 0.718
        delta[1] *= 0.819
        height = 807.97 - low
        length = (rng.triangular(20.0, 48.0, 77.0) if j < 146 else rng.triangular(45.0, 68.0, 82.0)) + height
        theta = rng.normal(0.0, 0.101)
        yaw = rng.normal(0.0, 0.115)
        ph = rng.uniform(0.0, 6.28)
        curl = rng.normal(0.963, 0.172)
        w = t * length
        flutter = 0.45 * np.sin(3.41 * t + ph) + 0.32 * np.sin(6.76 * t + ph) + 0.139 * np.sin(13.5 * t - ph)
        base = delta[None, :] + (1.0 - np.exp(-0.036 * w))[:, None] * np.array([-0.728, -0.684, 0.0]) * delta
        radial = (
            w * ((0.557 if sign < 0 else 0.849) + theta)
            + curl * (0.419 if sign < 0 else -0.759) * w * w / 82.0
        )
        x = pivot[0] + base[:, 0] + sign * (radial + flutter) + t**3 * rng.normal(0, 5.61)
        y = pivot[1] + base[:, 1] + w * (yaw + 0.165) + 0.76 * flutter + t**3 * rng.normal(0, 4.9)
        z = pivot[2] + base[:, 2] + w * (1.009 - 0.059 * t**2) + 0.671 * flutter
        tone = rng.uniform(0.057, 0.137)
        tip = rng.uniform(0.211, 0.451)
        if j % 8 == 1:
            tip = rng.uniform(0.768, 0.995)
        black = mix(
            [tone * 0.974, tone * 0.875, tone], [tip, tip * 0.926, tip * 0.998], smooth(t, 0.718, 0.995)
        )
        rad = rng.uniform(0.106, 0.351) * (1.0 - t * 0.976) ** 0.716
        filaments.line(pack(x, y, z), rad, black, "pencil_" + which, n=4, label="Pencils")
    for j in range(387):
        t = np.linspace(0, 1, 7)
        z = rng.uniform(689, 792)
        u = rng.choice([-1, 1]) * rng.uniform(0.407, 0.96)
        p, _ = pinnaz(-np.arccos(u), z)
        u0 = np.sign(u)
        length = rng.uniform(8, 21) * (0.95 - 0.429 * smooth(z, 730, 796))
        dx = -0.75 * u0 + rng.normal(0, 0.21)
        dz = rng.uniform(-0.12, 0.62) - 0.32 * bell(z, 721, 29)
        dy = rng.uniform(0.186, 0.616)
        path = p + length * pack(
            sign * dx * (0.89 * t + 0.115 * t**2),
            -dy * (0.51 * t + np.sin(2.4 * t)) + 0.21 * dx * t,
            dz * t + 0.313 * np.sin(pi * t),
        )
        value = rng.uniform(0.644, 0.981)
        if u > 0 and rng.random() < 0.413:
            value *= 0.584
        tone = mix(
            [value * 0.53, value * 0.485, value * 0.42],
            [value, value * 0.992, value * 0.974],
            smooth(t, 0.0, 0.75),
        )
        filaments.line(path, 0.139 * (1 - 0.965 * t), tone, bone, n=3, label="Down")
    for j in range(6):
        count = [1481, 3867, 1751, 1319, 989, 867][j]
        if j == 0:
            z = rng.uniform(704, 794, count)
            z += 0.94 * np.sin(0.515 * (z - 704.0))
            u = np.clip(rng.normal(-0.601, 0.121, count), -0.824, -0.426)
        elif j == 1:
            z = rng.uniform(679, 806, count)
            a = rng.uniform(-0.403, pi + 0.391, count)
            u = np.cos(a)
        elif j == 3:
            z = rng.uniform(654, 717, count)
            u = rng.uniform(-0.88, 0.98, count)
        elif j == 4:
            z = rng.uniform(705, 797, count)
            u = rng.uniform(0.57, 0.981, count)
        elif j == 5:
            z = rng.uniform(693, 784, count)
            u = rng.uniform(-0.879, 0.927, count)
        else:
            z = rng.uniform(683, 791, count)
            u = rng.choice([-1.0, 1.0], count) * rng.uniform(0.87, 0.997, count)
        if j != 1:
            a = -np.arccos(u)
        p, pig = pinnaz(a, z)
        v, _ = pinnaz(a + 0.009, z)
        w, _ = pinnaz(a, z + 0.37)
        normal = unit(np.cross(v - p, w - p)) * sign
        if j == 0:
            direction = pack(
                sign * rng.uniform(0.663, 1.113, count),
                rng.uniform(-0.452, 0.097, count),
                rng.uniform(-0.373, 0.224, count) - 0.642 * bell(z, 722.0, 24.0) + 0.283 * np.sin(z * 0.172),
            )
            span = (
                rng.uniform(17.0, 32.0, count)
                * (
                    0.814
                    - 0.16 * np.cos(z * 0.181)
                    + 0.139 * np.sin(z * 0.573)
                    + 0.186 * bell(z, 751.0, 21.0)
                )
                * smooth(z, 804.0, 767.0)
            )
            curve = pack(
                -0.045 * sign,
                rng.uniform(-0.288, -0.183, count),
                rng.uniform(0.137, 0.269, count) + 0.066 * np.sin(z * 0.218) - 0.084 * bell(z, 711.0, 17.0),
            )
            lum = (
                rng.uniform(0.728, 1.079, count)
                - 0.224 * bell(z, 713, 16)
                - 0.068 * bell(u, -0.516, 0.24)
                + 0.086 * np.cos(z * 0.723)
            )
        elif j == 1:
            edge = smooth(abs(u), 0.676, 0.997)
            lay = unit(w - p)
            direction = (
                lay
                + 0.313 * normal
                + pack(
                    sign * rng.normal(0.0, 0.204, count),
                    rng.normal(0.039, 0.197, count),
                    rng.uniform(0.017, 0.471, count),
                )
            )
            span = rng.uniform(7.41, 16.34, count) * (1.0 - 0.368 * smooth(z, 761.0, 809.0))
            curve = normal * rng.uniform(0.111, 0.264, count)[:, None] + pack(
                sign * rng.normal(0.0, 0.069, count),
                rng.normal(0.0, 0.047, count),
                rng.uniform(0.037, 0.136, count),
            )
            flash = bell(z - 5.0 * u, 740.0, 23.0) * bell(u, 0.043, 0.677)
            lum = (
                rng.uniform(0.262, 0.634, count)
                + 0.356 * flash
                - 0.093 * edge
                - 0.187 * smooth(z, 758.0, 798.0)
            )
            lum += 0.223 * edge * smooth(z, 787.0, 724.0)
        elif j == 3:
            direction = pack(
                sign * rng.uniform(-0.31, 0.49, count),
                rng.uniform(-1.0, -0.399, count),
                rng.uniform(0.65, 1.23, count) - 0.23 * bell(z, 690, 32),
            )
            span = rng.uniform(6.0, 17.0, count)
            curve = pack(
                sign * rng.uniform(0.066, 0.196, count),
                rng.uniform(-0.352, -0.122, count),
                rng.uniform(0.14, 0.37, count),
            )
            lum = rng.uniform(0.596, 0.983, count) - 0.197 * bell(z, 712, 12) * bell(u, 0.27, 0.49)
        elif j == 4:
            direction = pack(
                -sign * rng.uniform(0.42, 0.943, count),
                rng.uniform(-0.55, 0.14, count),
                rng.uniform(0.973, 1.51, count),
            )
            span = rng.uniform(3.0, 13.0, count)
            curve = pack(
                sign * rng.uniform(0.04, 0.193, count),
                rng.uniform(-0.26, -0.19, count),
                rng.uniform(0.08, 0.15, count),
            )
            lum = (
                0.544 * pig[:, 0]
                + rng.uniform(0.183, 0.519, count)
                - 0.197 * bell(z, 725.0, 14.0) * bell(u, 0.691, 0.12)
            )
        elif j == 5:
            direction = pack(
                -sign * u * rng.uniform(0.1, 0.549, count),
                rng.uniform(-0.586, 0.063, count),
                rng.uniform(0.457, 1.1, count),
            )
            span = rng.uniform(2.83, 7.27, count)
            curve = pack(-u * sign * 0.07, -0.121, 0.03)
            lum = (
                rng.uniform(0.523, 0.848, count)
                + 0.193 * bell(u, 0.718, 0.081)
                - 0.324 * bell(u, 0.253, 0.312) * bell(z, 732.0, 23.0)
            )
        else:
            direction = pack(
                sign * u * rng.uniform(0.28, 0.54, count),
                rng.uniform(-0.34, 0.07, count),
                rng.uniform(0.891, 1.45, count),
            )
            span = rng.uniform(3.7, 10.6, count)
            curve = pack(0.28 * sign * u, rng.uniform(-0.33, 0.12, count), rng.uniform(0.06, 0.24, count))
            warm = rng.uniform(0.593, 0.941, count)
            medial = 0.962 - 0.841 * smooth(z, 718.0, 792.0) * smooth(-u, 0.833, 0.942)
            lateral = 0.931 - 0.689 * smooth(z, 739.0, 796.0) * smooth(u, 0.864, 0.995)
            lum = warm * np.where(u > 0, lateral, medial) + 0.123 * np.cos(z * 0.297) * smooth(
                z, 734.0, 704.0
            )
        distance = np.minimum(span, (812 - z) * 0.66)
        direction = unit(direction)
        width = rng.uniform(0.112, 0.254, count) if j == 1 else rng.uniform(0.097, 0.208, count)
        tangent = unit(np.cross(normal, direction))
        t = np.linspace(0.0, 1.0, 5)[None, :, None]
        path = p[:, None, :] + distance[:, None, None] * (
            direction[:, None, :] * t + curve[:, None, :] * np.sin(pi * t) + 0.152 * t * normal[:, None, :]
        )
        half = tangent[:, None, :] * width[:, None, None] * (1.0 - t * 0.94)
        ochre = 0.049 * bell(u, -0.83, 0.204) * bell(z, 734.0, 39.0) + 0.026 * bell(u, 0.82, 0.19)
        lum = np.clip(lum, 0.064, 1.11)
        wing = pack(lum + ochre, lum * 0.992 + ochre * 0.29, lum * 0.972 - ochre * 0.441)
        tint = pig[:, None, :] + (wing - pig)[:, None, :] * (0.62 + 0.38 * smooth(t, 0.021, 0.558))
        vi = np.stack([path - half, path + half], axis=2)
        ci = np.repeat(tint[:, :, None, :], 2, axis=2)
        ids = np.arange(count * 10).reshape(count, 5, 2)
        f = np.stack([ids[:, :-1, 0], ids[:, :-1, 1], ids[:, 1:, 1], ids[:, 1:, 0]], -1).reshape(-1, 4)
        filaments.add(vi, f, ci, bone, "Down")


for sign in [1, -1]:
    auricle(sign)


def coatgray(t, cold):
    return pack(t - 0.008 * cold, t - 0.004 - 0.004 * cold, t - 0.015 + 0.033 * cold)


def relief(x, y, z):
    u = 819.25 + x * 1.099 + 2.2 * smooth(z, 654, 598)
    v = 359.5 + (657.0 - z) * 1.099 - (y + 583) * 0.218
    a, b = np.clip(u.astype(int), 639, 996), np.clip(v.astype(int), 170, 539)
    f = u - a
    g = v - b
    value = (1 - f) * (facelum[b, a] * (1 - g) + facelum[b + 1, a] * g) + f * (
        facelum[b, a + 1] * (1 - g) + facelum[b + 1, a + 1] * g
    )
    scale = smooth(v, 276, 397)
    soft = smooth(v, 209, 303) * (1.0 - smooth(v, 431, 476) * smooth(abs(x), 58, 34))
    return np.clip(0.50 + (value - 0.49) * 0.93 + 0.024 * scale, 0.065, 0.97), soft


def facial(p):
    x, y, z = p.T
    d = abs(x)
    front = smooth(-y, 449, 552) * smooth(z, 481, 557)
    local, mask = relief(x, y, z)
    mask *= smooth(d, 109, 81) * smooth(z, 544, 590)
    m = d - 42.0
    ridge = z - 0.243 * m
    eye = bell(d, 43, 17) * bell(ridge, 658, 11)
    muzzle = bell(d, 31, 24) * bell(z, 585, 19)
    chin = bell(d, 0, 47) * bell(z, 545, 9.6)
    bridge = bell(d, 0.0, 18.0)
    brow = bell(m, 2, 20) * bell(ridge, 670, 10)
    cheek = bell(d, 89, 29) * bell(z, 606, 56)
    tone = 0.665 - 0.246 * smooth(z, 622, 721) - 0.129 * smooth(d, 54, 106) + 0.016 * cheek
    tone += 0.174 * bell(d, 24, 40) * bell(z, 578, 27)
    tone += mask * ((local - 0.573) * 0.831 - 0.074) * (1.0 - 0.861 * eye)
    tone -= 0.073 * bell(d, 14, 9) * bell(z, 687, 14.0)
    tone -= 0.063 * bell(d, 53, 28) * bell(z, 690, 10)
    tone += 0.114 * bell(d, 37, 9.0) * bell(z, 686, 17)
    tone += 0.096 * bell(d, 26, 14.0) * bell(z, 692, 18.0)
    tone -= 0.046 * bell(d, 0, 41) * bell(z, 716, 34.0)
    tone -= 0.029 * bell(d, 111, 27) * bell(z, 672, 31)
    tone += 0.079 * bell(d, 31.0, 31.0) * bell(z, 698.0, 25.0)
    tone += 0.081 * brow + 0.078 * bell(m, 0, 22.0) * bell(ridge, 667, 5.6)
    tone += 0.087 * bell(d, 57, 19) * bell(z, 667, 6.43)
    tone += 0.072 * bell(d, 67, 18) * bell(z, 657, 9.74)
    tone -= 0.041 * bell(d, 67, 16.2) * bell(z - 0.14 * (d - 55), 661.0, 4.18)
    tone -= 0.419 * bell(d, 24.0, 4.71) * bell(z - 0.657 * (d - 25), 649.0, 11.0)
    tone -= 0.226 * bell(d, 27.0, 4.12) * bell(z - 0.692 * (d - 27), 651.0, 7.0)
    tone -= 0.154 * bell(d, 22.0, 3.47) * bell(z - 0.71 * (d - 22), 640.0, 12.0)
    rim = bell(m, 1, 17) * bell(ridge, 642.6 + 4.69 * np.minimum(m * m / 219, 1.0), 4.939)
    tone += 0.407 * rim + 0.199 * bell(m, 6, 21) * bell(ridge, 645, 8.6)
    tone -= 0.113 * bell(d, 51.0, 18.0) * bell(z - 0.332 * (d - 44), 636.1, 3.17)
    tone -= 0.099 * bell(d, 61.0, 24.0) * bell(z + 0.14 * (d - 61), 632.0, 3.72)
    tone -= 0.086 * bell(d, 72.0, 23.0) * bell(z + 0.42 * (d - 72), 621.0, 2.92)
    tone -= 0.08 * bell(d, 89.0, 31.0) * bell(z + 0.36 * (d - 87), 610.0, 6.8)
    tone -= 0.176 * bridge * bell(z, 607.0, 10.0)
    tone -= 0.098 * bridge * bell(z, 626.0, 24.0)
    tone -= 0.208 * bell(d, 24.0, 5.72) * bell(z, 607.0, 6.37)
    tone += 0.103 * muzzle + 0.059 * bell(d, 54.0, 23.0) * bell(z, 585.0, 26.0)
    tone -= 0.093 * bell(d, 39, 19) * bell(z + 0.147 * m, 590, 4.2)
    tone -= 0.085 * bell(d, 26, 21) * bell(z - 0.268 * d, 582.0, 2.81)
    for j in range(3):
        for k in range(5):
            u, v = pore(j, k)
            tone -= 0.61 * bell(d, u, 3.526) * bell(z, v, 2.327)
    tone += 0.213 * chin + 0.084 * bell(d, 12, 33) * bell(z, 543, 10.96)
    tone -= (
        0.579
        * bell(d, 1.0, 44.94)
        * bell(z - 3.43 * bell(d, 0, 5.69) - 2.85 * (np.minimum(d, 54) / 47.81) ** 2.61, 563.94, 3.916)
    )
    tone -= 0.368 * bell(d, 0, 2.06) * bell(z, 577.0, 8.7)
    tone -= 0.168 * bell(d, 27, 14.0) * bell(z, 561.0, 4.98)
    tone -= 0.129 * bell(d, 12.0, 22.0) * bell(z, 557.4, 4.48)
    tone -= 0.059 * bell(d, 58, 27) * bell(z, 663.0 - 0.268 * (d - 62), 4.71)
    tone += 0.066 * bell(d, 34.0, 21.0) * bell(z - 0.18 * (d - 34.0), 638.0, 5.5)
    tone -= 0.047 * bell(d, 43.0, 21.0) * bell(z - 0.226 * (d - 43.0), 667.38, 5.23)
    tone -= 0.126 * bell(d, 32.0, 21.0) * bell(z, 604.1 - 0.522 * (d - 27), 3.77)
    tone -= 0.075 * bell(d, 18.0, 9.0) * bell(z, 631.0, 34.0)
    tone += 0.056 * bell(d, 61.0, 9.0) * bell(z, 678.0, 21.0)
    tone -= 0.062 * bell(d, 11.0, 9.0) * bell(z, 699.0, 21.0)
    tone += 0.084 * bell(d, 9.0, 8.0) * bell(z, 665.0, 18.0)
    tone -= 0.029 * bell(d, 93.0, 20.0) * bell(z, 647.0, 62.0)
    tone += 0.065 * bell(d, 78.0, 24.0) * bell(z, 664.2, 18.36)
    tone -= 0.037 * bell(d, 52.0, 14.0) * bell(z - 1.02 * (d - 52.0), 704.0, 44.0)
    tone -= 0.053 * bell(d, 44.0, 29.0) * bell(z - 0.189 * (d - 41.0), 656.0, 9.0) * smooth(d, 56, 70)
    tone += 0.045 * bell(d, 76.0, 19.0) * bell(z, 597.0, 42.0)
    tone -= 0.067 * bell(d, 41.0, 28.0) * bell(z, 573.0, 21.0)
    tone += 0.131 * bell(d, 33.0, 32.0) * bell(z, 580.0, 26.0) + 0.061 * bell(d, 47.0, 24.0) * bell(
        z, 597.0, 17.0
    )
    tone += 0.069 * bell(d, 1.0, 21.0) * bell(z, 621.0, 17.0) + 0.09 * bell(d, 61.0, 24.0) * bell(
        z, 637.0, 8.0
    )
    tone -= 0.039 * bell(d, 18.0, 11.0) * bell(z, 688.0, 38.0) + 0.076 * bell(d, 2.0, 14.0) * bell(
        z, 713.0, 31.0
    )
    tone -= 0.071 * bell(d, 91.0, 11.0) * bell(z, 667.0, 36.0)
    tone -= 0.106 * bell(d, 47.0, 21.0) * bell(z, 558.0 + 0.294 * (d - 39.0), 4.21)
    tone -= 0.053 * bell(d, 58.0, 24.0) * bell(z, 666.0 + 0.319 * (d - 51.0), 3.67)
    tone += 0.127 * bell(d, 78.0, 21.0) * bell(z, 619.0 - 0.419 * (d - 57.0), 6.79)
    tone -= 0.093 * bell(d, 82.0, 31.0) * bell(z, 603.0 - 0.576 * (d - 67.0), 4.1)
    tone += 0.083 * bell(d, 66.0, 21.0) * bell(z, 586.0 - 0.639 * (d - 67.0), 6.97)
    return np.clip(tone, 0.068, 0.976), front


def palette_field(p, part):
    tone, f = facial(p)
    x, y, z = p.T
    t = 0.768 - 0.155 * smooth(z, 486, 680)
    t = (1 - f) * t + f * tone
    return coatgray(t, smooth(z, 585, 728))


def finishdetails(layer, name):
    p, f, c = layer.arrays()
    obj = mesh(name, (p * 0.001).tolist(), f.tolist())
    weights = {}
    for joint, start, end in layer.joints:
        if joint.startswith("vibrissa_"):
            for index, a in enumerate(np.linspace(0.0, 1.0, (end - start) // 6)):
                value = float(smooth(a, 0.031, 0.742))
                for key, blend in (("head", 1.0 - value), (joint, value)):
                    if blend > 0.00001:
                        weights.setdefault(key, {}).setdefault(blend, []).extend(
                            range(start + index * 6, start + index * 6 + 6)
                        )
        else:
            weights.setdefault(joint, {1.0: []})[1.0].extend(range(start, end))
    color(obj.data, c)
    bind(obj, weights)
    return obj


facade = finishdetails(features, "Face and ears")
eyes = finishdetails(optics, "Eyes")
wires = finishdetails(filaments, "Ear tufts and whiskers")
cat = D.objects["Body"]
m = cat.data
q = coords(m)
color(m, palette_field(q * 1000, np.zeros(len(q))))


def base_mat(name, rough=0.62, level=0.30, coat=0.0):
    mat = D.materials.get(name) or D.materials.new(name)
    mat.use_nodes = True
    g = mat.node_tree
    g.nodes.clear()
    col = g.nodes.new("ShaderNodeVertexColor")
    col.layer_name = "Coat"
    col.location = (-356, 134)
    ps = g.nodes.new("ShaderNodeBsdfPrincipled")
    ps.inputs["Roughness"].default_value = rough
    ps.inputs["Specular IOR Level"].default_value = level
    ps.inputs["Coat Weight"].default_value = coat
    ps.inputs["Coat Roughness"].default_value = 0.107
    ps.inputs["IOR"].default_value = 1.388
    ps.location = (-35, 126)
    end = g.nodes.new("ShaderNodeOutputMaterial")
    end.location = (348, 104)
    g.links.new(col.outputs[0], ps.inputs["Base Color"])
    g.links.new(ps.outputs[0], end.inputs["Surface"])
    return mat


cat.data.materials[0] = base_mat("Underfur", 0.77, 0.21)
facade.data.materials.clear()
contacts = {
    "Skin": (0.73, 0.17, 0.0),
    "Pinna": (0.71, 0.22, 0.0),
    "Lid": (0.53, 0.27, 0.13),
    "Rhinarium": (0.626, 0.194, 0.043),
}
for label, params in contacts.items():
    facade.data.materials.append(base_mat(label, *params))
matids = np.concatenate([np.full(n, list(contacts).index(tag), np.int32) for tag, n in features.labels])
facade.data.polygons.foreach_set("material_index", matids)
eyes.data.materials[0] = base_mat("Honey • cornea", 0.276, 0.129, 0.099)
wires.data.materials[0] = base_mat("Vibrissae", 0.41, 0.279)


def corneal_surface():
    tissue = eyes.copy()
    tissue.name = "Corneal film"
    eyes.users_collection[0].objects.link(tissue)
    material = D.materials.new("Tear film")
    material.use_nodes = True
    g = material.node_tree
    g.nodes.clear()
    fresnel = g.nodes.new("ShaderNodeFresnel")
    fresnel.inputs["IOR"].default_value = 1.403
    fresnel.location = (-321, 206)
    spec = g.nodes.new("ShaderNodeBsdfAnisotropic")
    spec.inputs["Roughness"].default_value = 0.086
    spec.location = (-321, -178)
    through = g.nodes.new("ShaderNodeBsdfTransparent")
    through.location = (-315, 21)
    layer = g.nodes.new("ShaderNodeMixShader")
    layer.location = (-49, 28)
    output = g.nodes.new("ShaderNodeOutputMaterial")
    output.location = (182, 35)
    for pin, node in enumerate((fresnel, through, spec)):
        g.links.new(node.outputs[0], layer.inputs[pin])
    g.links.new(layer.outputs[0], output.inputs["Surface"])
    p, faces, c = film.arrays()
    mesh = bpy.data.meshes.new("Corneal film")
    mesh.from_pydata((p * 0.001).tolist(), [], faces.tolist())
    mesh.materials.append(material)
    mesh.polygons.foreach_set("use_smooth", np.ones(len(faces), bool))
    mesh.update()
    color(mesh, c)
    tissue.data = mesh
    bind(tissue, {"head": {1.0: list(range(len(p)))}})
    tissue.visible_shadow = False


corneal_surface()
C.view_layer.update()
