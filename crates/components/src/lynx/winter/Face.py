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
    dx = x - s * 42.56
    dz = z - 658.6
    a = np.arctan2(dz, dx)
    r = np.sqrt((dx * 1.079) ** 2 + (dz * 0.976) ** 2) / 14.69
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
        0.532
        + grain * (0.341 + 0.805 * r)
        + 0.058 * furrow
        + 0.072 * bell(r, 0.67, 0.29)
        - 0.147 * bell(r, 0.32, 0.214)
    )
    gold *= 1.0 - 0.242 * smooth(r, 0.68, 0.91)
    gold *= 0.656 + 0.344 * smooth(dz, 5.6, -4.9)
    gold += 0.021 * bell(dz, -5.0, 5.3)
    core = pack(gold * 1.066, gold * 0.925 - 0.024 * (0.5 - furrow), gold * 0.653 + 0.032 * furrow)
    iris = mix(core, [0.139, 0.098, 0.059], smooth(r, 0.819, 1.03))
    iris = mix(iris, [0.065, 0.05, 0.044], smooth(r, 0.91, 1.081))
    pupil = np.sqrt(((dx + s * 0.185) / 3.046) ** 2 + ((dz - 0.132) / 3.628) ** 2)
    return mix([0.022, 0.019, 0.019], iris, smooth(pupil, 0.883, 1.143))


def corners(u):
    phi = np.clip(1 - u * u, 0, 1) ** 0.701
    c = 657.34 + 2.73 * u - 4.1 * bell(u, -0.983, 0.252) + 1.776 * bell(u, 0.819, 0.218)
    return c - (10.19 - 0.53 * u) * phi, c + (6.472 - 0.724 * u + 0.84 * bell(u, 0.32, 0.341)) * phi


def lens_y(u, z):
    dz = z - 657.1
    arc = np.sqrt(np.maximum(6, 21.12**2 - (16.67 * u) ** 2 - (dz * 0.911) ** 2))
    return -563.69 - arc + 7.483 * u + 0.071 * dz - 0.745 * bell(u, -0.082, 0.661) * bell(dz, 0.0, 9.82)


def orbital(s):
    m, n = 52, 99
    u, v = np.meshgrid(np.linspace(-0.99999, 0.99999, n), np.linspace(0, 1, m))
    lo, hi = corners(u)
    z = lo + v * (hi - lo)
    x = s * (42.16 + 16.67 * u)
    y = np.minimum(lens_y(u, z), skin_y(x, z) - 0.492)
    iris = iris_base(x, z, s)
    wet = smooth(v, 0.0, 0.129) * smooth(v, 1.0, 0.61)
    iris *= 0.58 + 0.42 * wet[..., None]
    amber = bell(v, 0.365, 0.314) * bell(u, 0.45, 0.36)
    iris += amber[..., None] * np.array([0.038, 0.036, 0.022])
    film.place(pack(x, y, z), iris, "head", "Cornea", flip=s < 0)
    width = smooth(v, 0.0, 0.38) * smooth(v, 1.0, 0.687)
    recess = 0.137 + (1.0 - u * u) ** 1.27 * width * (1.42 + 0.276 * bell(z, 658.0, 3.57))
    inner_y = np.minimum(y + recess, skin_y(x, z) - 0.227)
    optics.place(pack(x, inner_y, z), iris, "head", "Stroma", flip=s < 0)
    a, h = np.meshgrid(np.linspace(0, 2 * pi, 124, endpoint=False), np.linspace(0, 1, 23))
    u = np.cos(a)
    b = np.sin(a)
    lo, hi = corners(u)
    z = np.where(b > 0, hi, lo)
    x = s * (42.16 + 16.67 * u)
    y = np.minimum(lens_y(u, z), skin_y(x, z) - 0.492)
    inner = smooth(u, -0.57, -0.993)
    outer = smooth(u, 0.26, 0.97)
    above = smooth(b, -0.15, 0.131)
    width = 6.34 - 1.47 * above + 1.48 * outer + 1.31 * inner
    ex = width * (u - 0.092 * inner) + 0.87 * outer
    ez = width * (b + 0.251 * u) - 7.71 * inner
    xnew = x + s * ex * h
    znew = z + ez * h
    deep = skin_y(xnew, znew)
    blend = smooth(h, 0, 1)
    raised = (
        0.536 * bell(h, 0.149, 0.176)
        + (0.659 + 0.943 * above) * bell(h, 0.481, 0.336)
        + 0.54 * above * bell(h, 0.622, 0.177) * bell(u, 0.34, 0.416)
    )
    ynew = (1 - blend) * (y - 0.141) + blend * (deep + 0.21) - raised
    ynew = np.minimum(ynew, deep - 0.55 + 0.684 * smooth(h, 0.826, 0.999))
    wet_tone = (
        0.083
        + 0.008 * np.cos(5 * a + 0.43)
        + 0.038 * above
        + 0.087 * bell(h, 0.076, 0.116) * smooth(b, -0.32, -0.93)
    )
    face_color = pack(wet_tone, wet_tone * 0.812, wet_tone * 0.735)
    lid = (
        0.079
        + 0.045 * (1.0 - above)
        + 0.542 * inner
        + 0.074 * outer
        + 0.018 * np.sin(11 * a)
        + 0.034 * bell(u, 0.416, 0.348)
    )
    wall = (
        0.901
        - 0.851 * inner
        - 0.326 * above
        - 0.132 * outer * above
        - 0.119 * outer
        + 0.047 * np.sin(21 * a + 2 * h)
        + 0.042 * np.sin(a * 34.0 + 1.73 * h)
    )
    tone = mix(face_color, pack(wall, wall * 0.967, wall * 0.941), smooth(h - lid, -0.044, 0.226))
    features.place(pack(xnew, ynew, znew), tone, "head", "Lid", wrap=True, flip=s > 0)
    t = np.linspace(0, 1, 17)
    x = s * (26.4 - 4.71 * t + 0.98 * np.sin(pi * t))
    z = 652.35 - 17.1 * t
    y = skin_y(x, z) - 0.341
    features.line(pack(x, y, z), 2.22 * (1 - t) ** 0.903 + 0.049, [0.128, 0.095, 0.086], n=7, label="Lid")
    t = np.linspace(0, 1, 16)
    x = s * (58.37 + 16.13 * t)
    z = 660.96 - 0.943 * t + 0.917 * np.sin(t * pi)
    y = skin_y(x, z) - 0.545
    tint = 0.294 + 0.19 * t
    features.line(
        pack(x, y, z), 0.588 * (1.0 - t) + 0.059, pack(tint, tint * 0.804, tint * 0.679), n=7, label="Lid"
    )
    for i in range(64):
        u = rng.uniform(-0.941, 0.997)
        x = s * (42.16 + 16.67 * u)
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
    u, t = np.meshgrid(np.linspace(-1.0, 1.0, 135), np.linspace(0.0, 1.0, 73))
    a = np.abs(u)
    x = 22.61 * u

    def shape(r):
        lower = 582.41 + 11.91 * r**1.208 + 2.42 * r**3.3 + 7.731 * r**9
        top = lower + (
            600.29 + 3.127 * bell(r, 0.523, 0.234) + 0.332 * bell(r, 0.0, 0.166) + 4.81 * r**11 - lower
        ) * (1.0 - r**28)
        return lower, top

    bottom, top = shape(a)
    z = bottom + (top - bottom) * t

    def pit_depth(a, t):
        outer = (a - 0.589) / 0.287
        floor = np.sqrt(outer * outer + ((t - 0.233 - 0.117 * outer + 0.14 * outer * outer) / 0.352) ** 2)
        height = 1.49 + 4.9 * np.sin(0.045 + t * 2.92) ** 1.22 + 0.066 * t
        height = height * (1.0 - 0.479 * a**3) + 3.77 * bell(a, 0.694, 0.291) * bell(t, 0.712, 0.266)
        height -= 0.621 * bell(a, 0, 0.059) * (1.0 - t)
        height *= 1.0 - 0.894 * bell(floor, 0, 0.881)
        height += 0.309 * bell(floor, 1.11, 0.271)
        height *= 1.0 - 0.919 * a**12
        return height, floor

    height, pit = pit_depth(a, t)
    y = skin_y(x, z) - height
    grain = rng.standard_normal(a.shape) * 0.022
    pink = (
        0.631
        + 0.133 * t
        - 0.062 * a
        + 0.037 * np.cos(a * pi * 4.34)
        + 0.926 * grain
        + 0.068 * bell(a, 0.656, 0.213) * bell(t, 0.651, 0.169)
    )
    col = pack(0.812 * pink, 0.566 * pink, 0.492 * pink)
    rim = np.maximum(smooth(t, 0.169, 0.034), smooth(t, 0.916, 1.02) * 0.774)
    rim = np.maximum(rim, smooth(a, 0.751, 0.937))
    col = mix(col, [0.163, 0.098, 0.093], rim)
    col = mix(col, [0.141, 0.077, 0.069], bell(u, 0, 0.049) * (0.204 + 0.673 * (1.0 - t)))
    col = mix(col, [0.046, 0.037, 0.03], smooth(pit, 1.182, 0.721))
    features.place(pack(x, y, z), col, "head", "Rhinarium")
    for topedge in (True, False):
        x0 = x[-1] if topedge else x[0]
        y0 = y[-1] if topedge else y[0]
        z0 = z[-1] if topedge else z[0]
        a, h = np.meshgrid(np.abs(u[0]), np.linspace(0, 1.0, 17))
        xc = x0 * (1.0 + 0.121 * h)
        zc = z0 + h * (3.95 if topedge else -4.07) * (1.0 - a**9)
        deep = skin_y(xc, zc)
        yc = y0 + (deep + 0.471 - y0) * h**1.064
        grey = 0.515 + 0.049 * np.sin(xc * 0.386 + zc * 0.742) + rng.normal(0.0, 0.034, a.shape)
        grey -= 0.143 * bell(a, 0.244, 0.474) * smooth(h, 0.806, 0.0)
        cb = mix(
            [0.214, 0.165, 0.129] if topedge else [0.093, 0.064, 0.054],
            pack(grey, grey * 0.931, grey * 0.923),
            smooth(h, 0.042, 0.563),
        )
        features.place(pack(xc, yc, zc), cb, label="Rhinarium", flip=not topedge)
    for s in [-1, 1]:
        r = np.linspace(0.0, 1.0, 43)
        x = s * (5.71 + 17.41 * r)
        z = 586.36 + 7.09 * (1.0 - np.exp(-6.961 * r)) + 14.14 * r**3.489 - 0.942 * bell(r, 0.127, 0.104)
        xs = np.minimum(0.999, abs(x) / 22.61)
        lo, hi = shape(xs)
        height, pit = pit_depth(xs, np.clip((z - lo) / np.maximum(0.7, hi - lo), 0.0, 1.0))
        y = skin_y(x, z) - 0.32 - height * 0.93
        rad = 0.497 + 2.18 * bell(r, 0.251, 0.192) + 1.354 * bell(r, 0.579, 0.414) - 0.586 * r**4
        val = 0.059 + 0.124 * r**2.79
        features.line(pack(x, y, z), rad, pack(val, val * 0.812, val * 0.733), n=9, label="Rhinarium")
    t = np.linspace(0, 1, 28)
    z = 584.18 - t * 17.33
    x = np.zeros_like(z)
    y = skin_y(x, z) - 0.714 - 0.33 * bell(z, 582.39, 2.642)
    features.line(pack(x, y, z), 0.786 - 0.524 * t + 0.783 * t**4, [0.109, 0.088, 0.075], n=9, label="Lid")


def pore(j, k):
    return (
        12.163 + 8.361 * k + 6.37 * j,
        573.57 + 6.12 * j + k * 0.543 + k * k * 0.137 + 0.447 * j * k + 0.23 * math.sin(k * 2.38 + j),
    )


def whiskers(s):
    a = np.linspace(0, 1, 63)
    x = s * (0.01 + 48.47 * a)
    z = 563.19 + 3.258 * bell(a, 0, 0.108) + 5.69 * a**2.73 - 0.786 * bell(a, 0.427, 0.275)
    y = skin_y(x, z)
    shade = 0.093 + 0.171 * a**2
    features.line(
        pack(x, y - 0.603, z),
        1.36 * (1.0 - a**2.19) + 0.246,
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
            xp = x + s * b * rng.uniform(1.762, 2.59)
            zp = z + b * rot * 2.31
            yp = skin_y(xp, zp) + 0.312
            shade = rng.uniform(0.186, 0.348)
            features.line(
                pack(xp, yp, zp),
                (0.133 + 1.046 * np.sqrt(1 - b * b)) * rng.uniform(0.861, 1.21),
                [shade, 0.876 * shade, 0.74 * shade],
                n=7,
            )
            if k == 0 and j < 2:
                continue
            length = rng.uniform(88.0, 138.0) + 6.38 * k - 2.739 * j
            ext = rng.uniform(7.9, 17.21) - k * 1.43
            retreat = rng.uniform(0.727, 1.12) + 0.087 * k - 0.041 * j
            drop = rng.uniform(46, 89) + 10.71 * (2 - j)
            lift = rng.uniform(-5.11, 8.76) + 5.49 * j + 0.891 * k
            turn = rng.uniform(-0.192, 0.069)
            if k == 1:
                retreat -= 0.118
                ext += 4.19
                length *= 0.857
            if k == 2 and j == 1:
                drop *= 1.171
                lift -= 11.67
            if k == 3 and j == 0:
                lift = -4.24
                retreat = 1.082
            rad = rng.uniform(0.234, 0.346) * (1.0 - 0.977 * t) ** 0.818
            path = pack(
                x + s * length * (1.061 * t - 0.046 * t * t + turn * t**3),
                y
                - 0.695
                - ext * (0.311 * t + 0.906 * np.sin(2.086 * t))
                + retreat * length * (0.386 * t + 0.664 * t**1.922),
                z + lift * np.sin(1.903 * t) - drop * t**1.95,
            )
            tone = rng.uniform(0.911, 1.166)
            col = mix([0.27, 0.236, 0.218], [tone, tone * 0.985, tone * 0.968], smooth(t, 0.0, 0.107))
            filaments.line(path, rad, col, "vibrissa_L" if s > 0 else "vibrissa_R", n=6, label="Whisker")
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
            (692, 72, -464, 42, 34),
            (712, 73, -460, 44, 35),
            (732, 78, -456, 42, 33),
            (749, 84, -452, 39, 30),
            (765, 93, -448, 34, 25),
            (779, 100, -445, 26, 19),
            (793, 108, -443, 19, 14),
            (801, 114, -442, 13, 10),
            (806, 117, -442, 8, 6),
            (809, 119, -441, 1, 2),
        ],
        float,
    )

    def pinnaz(a, z):
        xc, yc, w, h = [np.interp(z, stops[:, 0], r) for r in stops.T[1:]]
        yc = yc - 18.28 - 17.39 * bell(z, 747.0, 57.0) + 4.3 * bell(z, 688.0, 34.0)
        xc = xc - 1.91 - 3.16 * bell(z, 695.0, 38.0) + 4.51 * bell(z, 749.0, 36.0)
        u, v = np.cos(a), np.sin(a)
        axis = 0.499 + 0.132 * smooth(z, 765.0, 708.0) - 0.073 * bell(z, 792.0, 13.0)
        d = smooth(v, 0.21, -0.221)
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
        bowl = v + 0.72 * d * v * v * pit * recess - 0.287 * d * pit * rim
        y = 0.844 * h * (bowl - d * (0.954 * notch + 0.567 * fold + ridge) * v * v + 0.117 * outside)
        y += (
            d
            * pit
            * (
                3.57 * u
                + 3.81 * bell(u, 0.549, 0.228)
                + 5.81 * cup
                - 9.67 * helix
                + 7.3 * root
                - 8.1 * tragus
            )
        )
        y -= d * 5.3 * bell(u, -0.737, 0.191) * bell(z, 748.0, 39.0)
        x += d * (1.69 * helix - 3.97 * root + 1.21 * cup)
        x += 1.72 * bell(z, 785.0, 17.0) * bell(u, 0.65, 0.42) - 1.14 * bell(z, 790.0, 13.0) * bell(
            u, -0.79, 0.24
        )
        x1 = xc + x * np.cos(axis) - y * np.sin(axis) - 1.39 * bell(z, 748.0, 67.0) - 2.31 * notch
        y1 = yc + x * np.sin(axis) + y * np.cos(axis)
        z1 = z - 2.88 * lobe + 5.93 * bell(z, 724.0, 47.0) * u * u + 5.46 * bell(z, 728.0, 47.0)
        z1 += 1.11 * bell(z, 792.0, 17.0) * (u - 0.39)
        charcoal = bell(u, -0.902, 0.082) * smooth(z, 722.0, 791.0)
        bowl = bell(u, 0.219, 0.478) * bell(z, 731.0, 48.0)
        tone = (
            0.497
            - 0.324 * bowl
            - 0.323 * charcoal
            + 0.209 * rim
            - 0.336 * outside
            - 0.078 * lobe
            + 0.251 * notch
        )
        tone += 0.368 * helix - 0.417 * root - 0.126 * cup + 0.265 * tragus
        tone += (
            0.026 * np.cos(u * 28.31 + z * 0.319)
            + 0.219 * fold
            - 0.157 * bell(z - 11 * u, 713, 6) * bell(u, 0.46, 0.32)
        )
        tone = np.clip(tone, 0.067, 0.949)
        inner = pack(tone * 1.054 + 0.004, tone * 0.904, tone * 0.777)
        backmask = bell(u, 0.13, 0.64) * bell(z, 734.0, 27.0)
        back = 0.239 + 0.414 * backmask - 0.146 * smooth(z, 749.0, 799.0)
        outer = pack(back, back * 0.978, back * 1.041)
        color = mix(outer, inner, smooth(v, 0.228, -0.226))
        seam = smooth(z, 762 + u * 14, 804 + u * 7) * smooth(-u, 0.79, 0.974) + 0.75 * smooth(
            z, 739.0, 791.0
        ) * smooth(u, 0.847, 0.99)
        color = mix(color, [0.07, 0.057, 0.049], np.maximum(np.clip(seam, 0, 1), smooth(z, 799.0, 808.0)))
        return pack(sign * x1, y1, z1), color

    a, z = np.meshgrid(np.arange(112) * 2 * pi / 112.0, np.linspace(652, 809, 86))
    p, c = pinnaz(a, z)
    features.place(p, c, bone, "Pinna", True, sign < 0)
    for j in range(158):
        t = np.linspace(0, 1, 16)
        low = rng.uniform(789.0, 805.6)
        a = rng.uniform(0.0, 2.0 * pi)
        source, _ = pinnaz(a, low)
        pivot = np.array([116.3 * sign, -461.0, 802.0])
        delta = source - pivot
        delta[0] *= 0.624
        delta[1] *= 0.819
        height = 807.97 - low
        length = (rng.triangular(18.0, 44.0, 78.0) if j < 139 else rng.triangular(47.0, 70.0, 82.0)) + height
        theta = rng.normal(0.0, 0.097)
        yaw = rng.normal(0.0, 0.115)
        ph = rng.uniform(0.0, 6.28)
        curl = rng.normal(1.0, 0.146)
        w = t * length
        flutter = 0.45 * np.sin(3.41 * t + ph) + 0.32 * np.sin(6.76 * t + ph) + 0.139 * np.sin(13.5 * t - ph)
        base = delta[None, :] + (1.0 - np.exp(-0.036 * w))[:, None] * np.array([-0.728, -0.684, 0.0]) * delta
        radial = (
            w * ((0.507 if sign < 0 else 0.832) + theta)
            + curl * (0.373 if sign < 0 else -0.684) * w * w / 82.0
        )
        x = pivot[0] + base[:, 0] + sign * (radial + flutter) + t**3 * rng.normal(0, 5.61)
        y = pivot[1] + base[:, 1] + w * (yaw + 0.165) + 0.76 * flutter + t**3 * rng.normal(0, 4.9)
        z = pivot[2] + base[:, 2] + w * (1.009 - 0.059 * t**2) + 0.671 * flutter
        tone = rng.uniform(0.057, 0.137)
        tip = rng.uniform(0.211, 0.451)
        if j % 7 == 1:
            tip = rng.uniform(0.688, 0.905)
        black = mix(
            [tone * 0.974, tone * 0.875, tone], [tip, tip * 0.926, tip * 0.998], smooth(t, 0.718, 0.995)
        )
        rad = rng.uniform(0.099, 0.364) * (1.0 - t * 0.976) ** 0.716
        filaments.line(pack(x, y, z), rad, black, "pencil_" + which, n=4, label="Pencils")
    for j in range(468):
        t = np.linspace(0, 1, 7)
        z = rng.uniform(689, 792)
        u = rng.choice([-1, 1]) * rng.uniform(0.407, 0.96)
        p, _ = pinnaz(-np.arccos(u), z)
        u0 = np.sign(u)
        length = rng.uniform(10, 27) * (0.95 - 0.53 * smooth(z, 730, 796))
        dx = -0.75 * u0 + rng.normal(0, 0.21)
        dz = rng.uniform(-0.12, 0.62) - 0.32 * bell(z, 721, 29)
        dy = rng.uniform(0.186, 0.616)
        path = p + length * pack(
            sign * dx * (0.89 * t + 0.115 * t**2),
            -dy * (0.51 * t + np.sin(2.4 * t)) + 0.21 * dx * t,
            dz * t + 0.245 * np.sin(pi * t),
        )
        value = rng.uniform(0.644, 0.981)
        if u > 0 and rng.random() < 0.548:
            value *= 0.517
        tone = mix(
            [value * 0.53, value * 0.485, value * 0.42],
            [value, value * 0.992, value * 0.974],
            smooth(t, 0.0, 0.75),
        )
        filaments.line(path, 0.201 * (1 - 0.965 * t), tone, bone, n=3, label="Down")
    for j in range(6):
        count = [1261, 1987, 1981, 1167, 934, 529][j]
        if j == 0:
            z = rng.uniform(704, 794, count)
            z += 0.94 * np.sin(0.515 * (z - 704.0))
            u = np.clip(rng.normal(-0.615, 0.099, count), -0.845, -0.364)
        elif j == 1:
            z = rng.uniform(672, 795, count)
            u = rng.uniform(-0.979, 0.956, count)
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
        a = np.arccos(u) * (-1.0 if j != 1 else 1.0)
        p, pig = pinnaz(a, z)
        v, _ = pinnaz(a + 0.009, z)
        w, _ = pinnaz(a, z + 0.37)
        normal = unit(np.cross(v - p, w - p)) * sign
        if j == 0:
            direction = pack(
                sign * rng.uniform(0.78, 1.101, count),
                rng.uniform(-0.17, 0.379, count),
                rng.uniform(-0.29, 0.14, count) - 0.55 * bell(z, 725.0, 21.0) + 0.264 * np.sin(z * 0.148),
            )
            span = rng.uniform(17.0, 35.0, count) * (
                1.0 - 0.146 * np.cos(z * 0.181) + 0.188 * np.sin(z * 0.563) + 0.121 * bell(z, 751.0, 21.0)
            )
            curve = pack(
                -0.024 * sign,
                rng.uniform(-0.261, -0.068, count),
                rng.uniform(0.154, 0.286, count) + 0.065 * np.sin(z * 0.288) - 0.116 * bell(z, 711.0, 17.0),
            )
            lum = (
                rng.uniform(0.653, 1.07, count)
                - 0.286 * bell(z, 713, 16)
                - 0.067 * bell(u, -0.516, 0.24)
                + 0.065 * np.cos(z * 0.73)
            )
        elif j == 1:
            direction = pack(
                sign * rng.uniform(0.18, 0.51, count),
                rng.uniform(-0.071, 0.493, count),
                rng.uniform(0.733, 1.52, count),
            )
            span = rng.uniform(4.0, 14.0, count)
            curve = pack(0.18 * sign, rng.uniform(0.085, 0.36, count), rng.uniform(0.11, 0.37, count))
            lum = rng.uniform(0.123, 0.431, count) + 0.398 * bell(z, 717, 24)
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
            lum = rng.uniform(0.417, 0.921, count) - 0.246 * bell(z, 708, 12) * bell(u, 0.27, 0.49)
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
                0.348 * pig[:, 0]
                + rng.uniform(0.171, 0.589, count)
                - 0.224 * bell(z, 725.0, 17.0) * bell(u, 0.705, 0.16)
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
                rng.uniform(0.43, 0.827, count)
                + 0.193 * bell(u, 0.718, 0.081)
                - 0.413 * bell(u, 0.214, 0.312) * bell(z, 732.0, 23.0)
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
            medial = 0.838 - 0.728 * smooth(z, 717.0, 785.0) * smooth(-u, 0.905, 0.979)
            lateral = 0.734 - 0.602 * smooth(z, 733.0, 781.0) * smooth(u, 0.744, 0.987)
            lum = warm * np.where(u > 0, lateral, medial) + 0.123 * np.cos(z * 0.297) * smooth(
                z, 734.0, 704.0
            )
        distance = np.minimum(span, (812 - z) * 0.66)
        direction = unit(direction)
        width = rng.uniform(0.095, 0.215, count)
        tangent = unit(np.cross(normal, direction))
        t = np.linspace(0.0, 1.0, 5)[None, :, None]
        path = p[:, None, :] + distance[:, None, None] * (
            direction[:, None, :] * t + curve[:, None, :] * np.sin(pi * t) + 0.10 * t * normal[:, None, :]
        )
        half = tangent[:, None, :] * width[:, None, None] * (1.0 - t * 0.94)
        ochre = 0.11 * bell(u, -0.83, 0.204) * bell(z, 734.0, 39.0) + 0.026 * bell(u, 0.82, 0.19)
        wing = pack(lum + ochre, lum * 0.992 + ochre * 0.29, lum * 0.972 - ochre * 0.441)
        tint = pig[:, None, :] + (wing - pig)[:, None, :] * (0.24 + 0.76 * smooth(t, 0.053, 0.771))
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
    tone = 0.619 - 0.239 * smooth(z, 622, 721) - 0.153 * smooth(d, 54, 106) + 0.016 * cheek
    tone += 0.174 * bell(d, 24, 40) * bell(z, 578, 27)
    tone += mask * ((local - 0.598) * 1.08 - 0.119) * (1.0 - 0.688 * eye)
    tone -= 0.073 * bell(d, 14, 9) * bell(z, 687, 14.0)
    tone -= 0.063 * bell(d, 53, 28) * bell(z, 690, 10)
    tone += 0.114 * bell(d, 37, 9.0) * bell(z, 686, 17)
    tone += 0.096 * bell(d, 26, 14.0) * bell(z, 692, 18.0)
    tone -= 0.046 * bell(d, 0, 41) * bell(z, 716, 34.0)
    tone -= 0.029 * bell(d, 111, 27) * bell(z, 672, 31)
    tone += 0.079 * bell(d, 31.0, 31.0) * bell(z, 698.0, 25.0)
    tone += 0.081 * brow + 0.078 * bell(m, 0, 22.0) * bell(ridge, 667, 5.6)
    tone += 0.089 * bell(d, 57, 19) * bell(z, 667, 6.43)
    tone += 0.072 * bell(d, 67, 18) * bell(z, 657, 9.74)
    tone -= 0.099 * bell(d, 67, 16.2) * bell(z - 0.14 * (d - 55), 661.0, 4.18)
    tone -= 0.596 * bell(d, 24.0, 5.26) * bell(z - 0.657 * (d - 25), 649.0, 11.0)
    tone -= 0.285 * bell(d, 27.0, 5.0) * bell(z - 0.692 * (d - 27), 651.0, 7.0)
    tone -= 0.213 * bell(d, 22.0, 3.95) * bell(z - 0.71 * (d - 22), 640.0, 12.0)
    rim = bell(m, 1, 17) * bell(ridge, 642.6 + 4.69 * np.minimum(m * m / 219, 1.0), 4.939)
    tone += 0.512 * rim + 0.169 * bell(m, 6, 21) * bell(ridge, 645, 8.6)
    tone -= 0.146 * bell(d, 51.0, 18.0) * bell(z - 0.332 * (d - 44), 636.1, 3.17)
    tone -= 0.099 * bell(d, 61.0, 24.0) * bell(z + 0.14 * (d - 61), 632.0, 3.72)
    tone -= 0.086 * bell(d, 72.0, 23.0) * bell(z + 0.42 * (d - 72), 621.0, 2.92)
    tone -= 0.08 * bell(d, 89.0, 31.0) * bell(z + 0.36 * (d - 87), 610.0, 6.8)
    tone -= 0.203 * bridge * bell(z, 607.0, 10.0)
    tone -= 0.142 * bridge * bell(z, 626.0, 24.0)
    tone -= 0.208 * bell(d, 24.0, 5.72) * bell(z, 607.0, 6.37)
    tone += 0.103 * muzzle + 0.059 * bell(d, 54.0, 23.0) * bell(z, 585.0, 26.0)
    tone -= 0.093 * bell(d, 39, 19) * bell(z + 0.147 * m, 590, 4.2)
    tone -= 0.085 * bell(d, 26, 21) * bell(z - 0.268 * d, 582.0, 2.81)
    for j in range(3):
        for k in range(5):
            u, v = pore(j, k)
            tone -= 0.551 * bell(d, u, 3.571) * bell(z, v, 2.29)
    tone += 0.213 * chin + 0.084 * bell(d, 12, 33) * bell(z, 543, 10.96)
    tone -= (
        0.634
        * bell(d, 0, 43.6)
        * bell(z - 3.26 * bell(d, 0, 5.7) - 5.6 * (np.minimum(d, 54) / 48.11) ** 2.71, 563.1, 4.22)
    )
    tone -= 0.419 * bell(d, 0, 2.51) * bell(z, 578.0, 8.0)
    tone -= 0.193 * bell(d, 27, 14.0) * bell(z, 561.0, 4.11)
    tone -= 0.227 * bell(d, 12.0, 22.0) * bell(z, 557.4, 4.48)
    tone -= 0.157 * bell(d, 58, 27) * bell(z, 663.0 - 0.268 * (d - 62), 4.71)
    tone += 0.066 * bell(d, 34.0, 21.0) * bell(z - 0.18 * (d - 34.0), 638.0, 5.5)
    tone -= 0.094 * bell(d, 43.0, 21.0) * bell(z - 0.226 * (d - 43.0), 667.38, 5.23)
    tone -= 0.126 * bell(d, 32.0, 21.0) * bell(z, 604.1 - 0.522 * (d - 27), 3.77)
    tone -= 0.075 * bell(d, 18.0, 9.0) * bell(z, 631.0, 34.0)
    tone += 0.056 * bell(d, 61.0, 9.0) * bell(z, 678.0, 21.0)
    tone -= 0.062 * bell(d, 11.0, 9.0) * bell(z, 699.0, 21.0)
    tone += 0.084 * bell(d, 9.0, 8.0) * bell(z, 665.0, 18.0)
    tone -= 0.048 * bell(d, 93.0, 20.0) * bell(z, 647.0, 62.0)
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
    "Rhinarium": (0.47, 0.276, 0.126),
}
for label, params in contacts.items():
    facade.data.materials.append(base_mat(label, *params))
matids = np.concatenate([np.full(n, list(contacts).index(tag), np.int32) for tag, n in features.labels])
facade.data.polygons.foreach_set("material_index", matids)
eyes.data.materials[0] = base_mat("Honey • cornea", 0.193, 0.211, 0.363)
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
    fresnel.inputs["IOR"].default_value = 1.368
    fresnel.location = (-321, 206)
    spec = g.nodes.new("ShaderNodeBsdfAnisotropic")
    spec.inputs["Roughness"].default_value = 0.082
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
    mesh.update()
    color(mesh, c)
    tissue.data = mesh
    bind(tissue, {"head": {1.0: list(range(len(p)))}})
    tissue.visible_shadow = False


corneal_surface()
C.view_layer.update()
