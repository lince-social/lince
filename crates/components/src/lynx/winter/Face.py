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
    dx = x - s * 43.04
    dz = z - 657.12
    a = np.arctan2(dz, dx)
    r = np.sqrt((dx * 1.043) ** 2 + (dz * 0.985) ** 2) / 13.88
    grain = (
        0.041 * np.sin(a * 47.0 + r * 3.0)
        + 0.026 * np.sin(111.0 * a + 0.30 * np.sin(a * 22.0) + 1.5 * r)
        + 0.013 * np.cos(145.0 * a + r * 13)
        + 0.014 * np.sin(a * 88.0 + r * 5.7)
    )
    furrow = 0.5 + 0.5 * np.cos(a * 9 + np.sin(a * 4.1) + 5.32 + r * 4)
    gold = (
        0.538
        + grain * (0.397 + 0.807 * r)
        + 0.073 * furrow
        + 0.081 * bell(r, 0.69, 0.27)
        - 0.144 * bell(r, 0.27, 0.22)
    )
    gold *= 1.0 - 0.242 * smooth(r, 0.68, 0.91)
    gold *= 0.723 + 0.277 * smooth(dz, 5.0, -4.2)
    gold += 0.021 * bell(dz, -5.0, 5.3)
    core = pack(gold * 1.033, gold * 0.914 - 0.021 * (0.5 - furrow), gold * 0.621 + 0.042 * furrow)
    iris = mix(core, [0.139, 0.098, 0.059], smooth(r, 0.819, 1.03))
    iris = mix(iris, [0.065, 0.05, 0.044], smooth(r, 0.91, 1.081))
    pupil = np.sqrt(((dx + s * 0.166) / 3.598) ** 2 + ((dz - 0.134) / 3.914) ** 2)
    return mix([0.022, 0.019, 0.019], iris, smooth(pupil, 0.883, 1.143))


def corners(u):
    phi = np.clip(1 - u * u, 0, 1) ** 0.656
    c = 657.15 + 3.46 * u - 3.27 * bell(u, -0.978, 0.248) + 0.717 * bell(u, 0.889, 0.252)
    return c - (9.28 - 0.431 * u) * phi, c + (7.117 - 1.41 * u) * phi


def lens_y(u, z):
    dz = z - 657.1
    arc = np.sqrt(np.maximum(6, 21.12**2 - (16.27 * u) ** 2 - (dz * 0.911) ** 2))
    return -563.63 - arc + 7.39 * u + 0.043 * dz


def orbital(s):
    m, n = 50, 94
    u, v = np.meshgrid(np.linspace(-0.99999, 0.99999, n), np.linspace(0, 1, m))
    lo, hi = corners(u)
    z = lo + v * (hi - lo)
    x = s * (42.33 + 16.27 * u)
    y = np.minimum(lens_y(u, z), skin_y(x, z) - 0.492)
    iris = iris_base(x, z, s)
    wet = smooth(v, 0.0, 0.129) * smooth(v, 1.0, 0.61)
    iris *= 0.684 + 0.316 * wet[..., None]
    amber = bell(v, 0.365, 0.314) * bell(u, 0.45, 0.36)
    iris += amber[..., None] * np.array([0.038, 0.036, 0.022])
    optics.place(pack(x, y, z), iris, "head", "Cornea", flip=s < 0)
    a, h = np.meshgrid(np.linspace(0, 2 * pi, 124, endpoint=False), np.linspace(0, 1, 23))
    u = np.cos(a)
    b = np.sin(a)
    lo, hi = corners(u)
    z = np.where(b > 0, hi, lo)
    x = s * (42.33 + 16.27 * u)
    y = np.minimum(lens_y(u, z), skin_y(x, z) - 0.492)
    inner = smooth(u, -0.57, -0.993)
    outer = smooth(u, 0.26, 0.97)
    above = smooth(b, -0.15, 0.131)
    width = 6.64 - 2.67 * above + 0.37 * outer + 1.17 * inner
    ex = width * (u - 0.092 * inner) + 0.87 * outer
    ez = width * (b + 0.325 * u) - 7.7 * inner
    xnew = x + s * ex * h
    znew = z + ez * h
    deep = skin_y(xnew, znew)
    blend = smooth(h, 0, 1)
    raised = 0.732 * bell(h, 0.129, 0.162) + (0.661 + 0.716 * above) * bell(h, 0.393, 0.326)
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
        0.044
        + 0.069 * (1.0 - above)
        + 0.499 * inner
        + 0.057 * outer
        + 0.038 * np.sin(11 * a)
        + 0.047 * bell(u, 0.416, 0.348)
    )
    wall = (
        0.884
        - 0.816 * inner
        - 0.148 * above
        - 0.131 * outer * above
        - 0.101 * outer
        + 0.047 * np.sin(21 * a + 2 * h)
        + 0.042 * np.sin(a * 34.0 + 1.73 * h)
    )
    tone = mix(face_color, pack(wall, wall * 0.967, wall * 0.941), smooth(h - lid, -0.044, 0.226))
    features.place(pack(xnew, ynew, znew), tone, "head", "Lid", wrap=True, flip=s > 0)
    t = np.linspace(0, 1, 17)
    x = s * (26.4 - 4.71 * t + 0.98 * np.sin(pi * t))
    z = 652.35 - 15.26 * t
    y = skin_y(x, z) - 0.341
    features.line(pack(x, y, z), 2.46 * (1 - t) ** 0.865 + 0.055, [0.128, 0.095, 0.086], n=7, label="Lid")
    t = np.linspace(0, 1, 16)
    x = s * (57.85 + 15.76 * t)
    z = 660.03 - 0.942 * t + 0.307 * np.sin(t * pi)
    y = skin_y(x, z) - 0.545
    tint = 0.294 + 0.19 * t
    features.line(
        pack(x, y, z), 0.588 * (1.0 - t) + 0.059, pack(tint, tint * 0.804, tint * 0.679), n=7, label="Lid"
    )
    for i in range(64):
        u = rng.uniform(-0.941, 0.997)
        x = s * (42.33 + 16.27 * u)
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
filaments = Details()
for sign in [1, -1]:
    orbital(sign)


def nose():
    u, t = np.meshgrid(np.linspace(-1.0, 1.0, 135), np.linspace(0.0, 1.0, 73))
    a = np.abs(u)
    x = 19.87 * u

    def shape(r):
        lower = 582.98 + 11.86 * r**0.997 + 2.73 * r**5
        top = lower + (
            598.98 + 2.438 * bell(r, 0.546, 0.238) + 0.411 * bell(r, 0.0, 0.166) + 3.71 * r**9 - lower
        ) * (1.0 - r**28)
        return lower, top

    bottom, top = shape(a)
    z = bottom + (top - bottom) * t

    def pit_depth(a, t):
        outer = (a - 0.601) / 0.293
        floor = np.sqrt(outer * outer + ((t - 0.297 - 0.031 * outer) / 0.397) ** 2)
        height = 1.47 + 5.15 * np.sin(0.061 + t * 2.88) ** 1.13 + 0.77 * t
        height = height * (1.0 - 0.552 * a**3) + 3.9 * bell(a, 0.641, 0.268) * bell(t, 0.763, 0.24)
        height -= 0.621 * bell(a, 0, 0.059) * (1.0 - t)
        height *= 1.0 - 0.902 * bell(floor, 0, 0.906)
        height += 0.309 * bell(floor, 1.11, 0.271)
        height *= 1.0 - 0.919 * a**12
        return height, floor

    height, pit = pit_depth(a, t)
    y = skin_y(x, z) - height
    grain = rng.standard_normal(a.shape) * 0.022
    pink = 0.672 + 0.119 * t - 0.072 * a + 0.034 * np.cos(a * pi * 4.51) + grain
    col = pack(0.789 * pink, 0.594 * pink, 0.521 * pink)
    rim = np.maximum(smooth(t, 0.169, 0.034), smooth(t, 0.916, 1.02) * 0.774)
    rim = np.maximum(rim, smooth(a, 0.751, 0.937))
    col = mix(col, [0.163, 0.098, 0.093], rim)
    col = mix(col, [0.141, 0.077, 0.069], bell(u, 0, 0.049) * (0.204 + 0.673 * (1.0 - t)))
    col = mix(col, [0.046, 0.037, 0.03], smooth(pit, 1.212, 0.694))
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
        x = s * (5.33 + 15.64 * r)
        z = 586.48 + 7.23 * (1.0 - np.exp(-6.11 * r)) + 11.28 * r**3.98 - 0.878 * bell(r, 0.13, 0.094)
        xs = np.minimum(0.999, abs(x) / 19.87)
        lo, hi = shape(xs)
        height, pit = pit_depth(xs, np.clip((z - lo) / np.maximum(0.7, hi - lo), 0.0, 1.0))
        y = skin_y(x, z) - 0.32 - height * 0.93
        rad = 0.479 + 2.06 * bell(r, 0.319, 0.181) + 1.119 * bell(r, 0.659, 0.392) - 0.653 * r**4
        val = 0.059 + 0.124 * r**2.79
        features.line(pack(x, y, z), rad, pack(val, val * 0.812, val * 0.733), n=9, label="Rhinarium")
    t = np.linspace(0, 1, 28)
    z = 584.18 - t * 17.35
    x = np.zeros_like(z)
    y = skin_y(x, z) - 0.714 - 0.33 * bell(z, 582.39, 2.642)
    features.line(pack(x, y, z), 0.941 - 0.531 * t + 0.411 * t**4, [0.109, 0.088, 0.075], n=9, label="Lid")


def pore(j, k):
    return 12.503 + 7.873 * k + 4.32 * j, 573.17 + 6.336 * j + k * 0.816 + k * k * 0.259 + 0.559 * j * k


def whiskers(s):
    a = np.linspace(0, 1, 63)
    x = s * (0.01 + 42.97 * a)
    z = 563.31 + 4.21 * bell(a, 0, 0.157) + 5.82 * a**2.41 - 0.697 * bell(a, 0.314, 0.291)
    y = skin_y(x, z)
    shade = 0.14 + 0.291 * a
    features.line(
        pack(x, y - 0.817, z),
        1.657 * (1.0 - a**1.59) + 0.183,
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
            xp = x + s * b * 2.136
            zp = z + b * rot * 2.31
            yp = skin_y(xp, zp) - 0.345
            shade = rng.uniform(0.141, 0.273)
            features.line(
                pack(xp, yp, zp),
                (0.113 + 1.121 * np.sqrt(1 - b * b)) * rng.uniform(0.821, 1.169),
                [shade, 0.876 * shade, 0.74 * shade],
                n=7,
            )
            if k == 0 and j < 2:
                continue
            length = rng.uniform(78, 131) + 6.97 * k - 4.31 * j
            ext = rng.uniform(1.1, 8.49) - k * 0.767
            retreat = rng.uniform(0.864, 1.214) + 0.043 * k - 0.068 * j
            drop = rng.uniform(28, 66) + 8.46 * (2 - j)
            lift = rng.uniform(-11.81, 3.2) + 6.61 * j + 1.391 * k
            turn = rng.uniform(-0.13, 0.05)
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
            rad = rng.uniform(0.223, 0.378) * (1 - 0.972 * t) ** 0.852
            path = pack(
                x + s * length * (1.061 * t - 0.046 * t * t + turn * t**3),
                y
                - 1.631
                - ext * (0.311 * t + 0.906 * np.sin(2.086 * t))
                + retreat * length * (0.447 * t + 0.619 * t**1.843),
                z + lift * np.sin(1.811 * t) - drop * t**2.041,
            )
            tone = rng.uniform(1.018, 1.148)
            col = mix([0.27, 0.236, 0.218], [tone, tone * 0.985, tone * 0.968], smooth(t, 0.0, 0.107))
            filaments.line(path, rad, col, n=6, label="Whisker")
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
        rim = bell(u, 0.782, 0.119) + 0.66 * bell(u, -0.831, 0.121)
        notch = bell(z - 16.0 * u, 699.8, 6.5) * bell(u, 0.633, 0.362)
        fold = bell(z + 11.0 * u, 721.0, 6.36) * bell(u, 0.475, 0.312)
        recess = bell(u, 0.112, 0.609) + 0.621 * bell(u, 0.225, 0.211)
        ridge = 0.342 * bell(z - 13.58 * u, 703.0, 6.13) * bell(u, -0.307, 0.36)
        outside = bell(u, 0.921, 0.132) * bell(z, 752.0, 37.0)
        shell = 0.991 * w * (1.0 - 0.073 * bell(z, 698.0, 21.0))
        x = shell * u + 0.066 * w * d * rim * (1.0 - u * u)
        bowl = v + 0.671 * d * v * v * pit * recess - 0.232 * d * pit * rim
        y = 0.844 * h * (bowl - d * (0.954 * notch + 0.567 * fold + ridge) * v * v + 0.117 * outside)
        y += d * pit * (3.57 * u + 2.61 * bell(u, 0.549, 0.203))
        x1 = xc + x * np.cos(axis) - y * np.sin(axis) - 1.39 * bell(z, 748.0, 67.0) - 2.31 * notch
        y1 = yc + x * np.sin(axis) + y * np.cos(axis)
        z1 = z - 2.88 * lobe + 5.93 * bell(z, 724.0, 47.0) * u * u + 5.46 * bell(z, 728.0, 47.0)
        z1 += 1.11 * bell(z, 792.0, 17.0) * (u - 0.39)
        charcoal = bell(u, -0.861, 0.123) * smooth(z, 692.0, 762.0)
        bowl = bell(u, 0.219, 0.478) * bell(z, 731.0, 48.0)
        tone = (
            0.622
            - 0.396 * bowl
            - 0.492 * charcoal
            + 0.187 * rim
            - 0.326 * outside
            - 0.017 * lobe
            + 0.239 * notch
        )
        tone += (
            0.026 * np.cos(u * 28.31 + z * 0.319)
            + 0.219 * fold
            - 0.157 * bell(z - 11 * u, 713, 6) * bell(u, 0.46, 0.32)
        )
        inner = pack(tone * 1.031, tone * 0.896, tone * 0.779)
        backmask = bell(u, 0.13, 0.64) * bell(z, 734.0, 27.0)
        back = 0.239 + 0.414 * backmask - 0.146 * smooth(z, 749.0, 799.0)
        outer = pack(back, back * 0.978, back * 1.041)
        color = mix(outer, inner, smooth(v, 0.228, -0.226))
        seam = smooth(z, 711 + u * 14, 798 + u * 17) * smooth(-u, 0.631, 0.926) + 0.77 * smooth(
            z, 703.0, 769.0
        ) * smooth(u, 0.817, 0.989)
        color = mix(color, [0.07, 0.057, 0.049], np.maximum(np.clip(seam, 0, 1), smooth(z, 799.0, 808.0)))
        return pack(sign * x1, y1, z1), color

    a, z = np.meshgrid(np.arange(76) * 2 * pi / 76.0, np.linspace(652, 808, 52))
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
        yaw = rng.normal(0.0, 0.098)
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
        rad = rng.uniform(0.116, 0.426) * (1.0 - t * 0.976) ** 0.716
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
    for j in range(5):
        count = [1857, 2453, 2102, 1688, 1728, 1201][j]
        if j == 0:
            z = rng.uniform(707, 792, count)
            u = np.clip(rng.normal(-0.546, 0.148, count), -0.786, -0.233)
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
                sign * rng.uniform(0.781, 1.172, count),
                rng.uniform(-0.345, 0.293, count),
                rng.uniform(-0.238, 0.181, count) - 0.421 * bell(z, 717, 19) + 0.316 * np.sin(z * 0.114),
            )
            span = rng.uniform(17.1, 38.0, count) * (1.0 + 0.151 * np.cos(z * 0.227))
            curve = pack(-0.041 * sign, rng.uniform(-0.219, -0.103, count), rng.uniform(0.203, 0.386, count))
            lum = rng.uniform(0.71, 1.096, count) - 0.398 * bell(z, 699, 17) - 0.053 * bell(u, -0.516, 0.24)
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
                rng.uniform(0.457, 0.969, count)
                - 0.22 * bell(z, 717, 15)
                - 0.382 * smooth(z, 747.0, 788.0) * smooth(u, 0.677, 0.94)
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
            lum = (
                rng.uniform(0.648, 1.02, count)
                * (0.103 + 0.687 * smooth(u, -0.857, 0.679))
                * (1.0 - 0.83 * smooth(z, 725.0, 782.0) * smooth(u, 0.693, 0.95))
            )
        distance = np.minimum(span, (812 - z) * 0.66)
        direction = unit(direction)
        width = rng.uniform(0.132, 0.279, count)
        tangent = unit(np.cross(normal, direction))
        t = np.linspace(0.0, 1.0, 5)[None, :, None]
        path = p[:, None, :] + distance[:, None, None] * (
            direction[:, None, :] * t + curve[:, None, :] * np.sin(pi * t) + 0.10 * t * normal[:, None, :]
        )
        half = tangent[:, None, :] * width[:, None, None] * (1.0 - t * 0.94)
        wing = pack(lum, lum * 0.998, lum * 0.996)
        tint = pig[:, None, :] + (wing - pig)[:, None, :] * (0.437 + 0.563 * smooth(t, 0.033, 0.613))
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
    tone = 0.661 - 0.246 * smooth(z, 622, 721) - 0.137 * smooth(d, 54, 106) + 0.029 * cheek
    tone += 0.174 * bell(d, 24, 40) * bell(z, 578, 27)
    tone += mask * ((local - 0.598) * 1.08 - 0.119) * (1.0 - 0.733 * eye)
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
    tone += 0.761 * rim + 0.171 * bell(m, 6, 21) * bell(ridge, 645, 8.6)
    tone -= 0.218 * bell(d, 51.0, 18.0) * bell(z - 0.332 * (d - 44), 636.1, 3.17)
    tone -= 0.175 * bell(d, 61.0, 24.0) * bell(z + 0.14 * (d - 61), 632.0, 3.72)
    tone -= 0.126 * bell(d, 72.0, 23.0) * bell(z + 0.42 * (d - 72), 621.0, 2.92)
    tone -= 0.08 * bell(d, 89.0, 31.0) * bell(z + 0.36 * (d - 87), 610.0, 6.8)
    tone -= 0.16 * bridge * bell(z, 604.0, 9.0)
    tone -= 0.089 * bridge * bell(z, 624.0, 21.0)
    tone -= 0.164 * bell(d, 22.0, 5.51) * bell(z, 603.0, 5.8)
    tone += 0.103 * muzzle + 0.059 * bell(d, 54.0, 23.0) * bell(z, 585.0, 26.0)
    tone -= 0.093 * bell(d, 39, 19) * bell(z + 0.147 * m, 590, 4.2)
    tone -= 0.085 * bell(d, 26, 21) * bell(z - 0.268 * d, 582.0, 2.81)
    for j in range(3):
        for k in range(5):
            u, v = pore(j, k)
            tone -= 0.483 * bell(d, u, 2.937) * bell(z, v, 2.07)
    tone += 0.348 * chin + 0.152 * bell(d, 12, 34) * bell(z, 545, 9.76)
    tone -= (
        0.539
        * bell(d, 0, 34.41)
        * bell(z - 3.49 * bell(d, 0, 6.2) - 5.8 * (np.minimum(d, 46) / 43.11) ** 2.41, 563.1, 3.19)
    )
    tone -= 0.419 * bell(d, 0, 2.51) * bell(z, 578.0, 8.0)
    tone -= 0.091 * bell(d, 22, 14.0) * bell(z, 563.0, 3.91)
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
C.view_layer.update()
