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
    dx = x - s * 42.39
    dz = z - 658.35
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
        0.475
        + grain * (0.31 + 0.78 * r)
        + 0.073 * furrow
        + 0.081 * bell(r, 0.69, 0.27)
        - 0.144 * bell(r, 0.27, 0.22)
    )
    gold *= 1.0 - 0.242 * smooth(r, 0.68, 0.91)
    gold *= 0.649 + 0.351 * smooth(dz, 5.0, -4.2)
    gold += 0.021 * bell(dz, -5.0, 5.3)
    core = pack(gold * 1.033, gold * 0.914 - 0.021 * (0.5 - furrow), gold * 0.594 + 0.042 * furrow)
    iris = mix(core, [0.139, 0.098, 0.059], smooth(r, 0.819, 1.03))
    iris = mix(iris, [0.065, 0.05, 0.044], smooth(r, 0.91, 1.081))
    pupil = np.sqrt(((dx + s * 0.166) / 3.143) ** 2 + ((dz - 0.134) / 3.591) ** 2)
    return mix([0.027, 0.028, 0.031], iris, smooth(pupil, 0.883, 1.143))


def corners(u):
    phi = np.clip(1 - u * u, 0, 1) ** 0.604
    c = 656.96 + 3.71 * u - 3.49 * bell(u, -0.978, 0.25) + 0.479 * bell(u, 0.881, 0.262)
    return c - (10.14 - 0.226 * u) * phi, c + (7.18 - 0.893 * u) * phi


def lens_y(u, z):
    dz = z - 657.1
    arc = np.sqrt(np.maximum(7, 22.96**2 - (16.27 * u) ** 2 - (dz * 0.911) ** 2))
    return -560.83 - arc + 5.91 * u + 0.102 * dz


def orbital(s):
    m, n = 50, 94
    u, v = np.meshgrid(np.linspace(-0.99999, 0.99999, n), np.linspace(0, 1, m))
    lo, hi = corners(u)
    z = lo + v * (hi - lo)
    x = s * (42.33 + 16.27 * u)
    y = np.minimum(lens_y(u, z), skin_y(x, z) - 0.492)
    iris = iris_base(x, z, s)
    wet = smooth(v, 0.0, 0.129) * smooth(v, 1.0, 0.61)
    iris *= 0.607 + 0.393 * wet[..., None]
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
    width = 7.18 - 2.35 * above + 0.67 * outer + 1.71 * inner
    ex = width * (u - 0.092 * inner) + 0.87 * outer
    ez = width * (b + 0.325 * u) - 6.49 * inner
    xnew = x + s * ex * h
    znew = z + ez * h
    deep = skin_y(xnew, znew)
    blend = smooth(h, 0, 1)
    raised = 0.732 * bell(h, 0.129, 0.162) + (0.661 + 0.716 * above) * bell(h, 0.393, 0.326)
    ynew = (1 - blend) * (y - 0.141) + blend * (deep + 0.21) - raised
    ynew = np.minimum(ynew, deep - 0.55 + 0.684 * smooth(h, 0.826, 0.999))
    wet_tone = (
        0.068
        + 0.008 * np.cos(5 * a + 0.43)
        + 0.026 * above
        + 0.087 * bell(h, 0.076, 0.116) * smooth(b, -0.32, -0.93)
    )
    face_color = pack(wet_tone, wet_tone * 0.812, wet_tone * 0.735)
    lid = (
        0.054
        + 0.049 * (1.0 - above)
        + 0.492 * inner
        + 0.071 * outer
        + 0.038 * np.sin(11 * a)
        + 0.047 * bell(u, 0.416, 0.348)
    )
    wall = (
        0.972
        - 0.777 * inner
        - 0.236 * above
        - 0.251 * outer * above
        + 0.047 * np.sin(21 * a + 2 * h)
        + 0.042 * np.sin(a * 34.0 + 1.73 * h)
    )
    tone = mix(face_color, pack(wall, wall * 0.967, wall * 0.941), smooth(h - lid, -0.044, 0.226))
    features.place(pack(xnew, ynew, znew), tone, "head", "Lid", wrap=True, flip=s > 0)
    t = np.linspace(0, 1, 17)
    x = s * (26.4 - 4.71 * t + 0.98 * np.sin(pi * t))
    z = 652.35 - 15.26 * t
    y = skin_y(x, z) - 0.341
    features.line(pack(x, y, z), 2.114 * (1 - t) ** 0.893 + 0.055, [0.128, 0.095, 0.086], n=7, label="Lid")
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
    u, t = np.meshgrid(np.linspace(-1.0, 1.0, 129), np.linspace(0.0, 1.0, 73))
    a = np.abs(u)
    x = 20.44 * u
    bottom = 583.49 + 13.43 * a**1.147
    top = bottom + (600.17 + 2.18 * bell(a, 0.517, 0.228) - 2.17 * a**3 - bottom) * (1.0 - a**21)
    z = bottom + (top - bottom) * t
    w = (a - 0.609) / 0.302
    pit = np.sqrt(w * w + ((t - 0.191 - 0.149 * w) / 0.481) ** 2)
    y = -645.62 + 7.11 * a * a - 1.66 * np.sin(t * pi) + 7.401 * (1 - t) ** 2.77 + 5.342 * t * t
    y += 0.692 * bell(u, 0, 0.067) * (1.0 - t)
    y += 6.68 * bell(pit, 0, 0.99) - 0.491 * bell(pit, 1.09, 0.236)
    y += (-631.33 - y) * a**9
    y = np.minimum(y, skin_y(x, z) - 0.379)
    grain = rng.standard_normal(a.shape) * 0.026
    pink = 0.633 + 0.113 * t - 0.047 * a + 0.043 * np.cos(a * pi * 4.1) + grain
    col = pack(0.682 * pink, 0.51 * pink, 0.424 * pink)
    edge = np.maximum(smooth(t, 0.163, 0.039), smooth(t, 0.979, 1.018) * 0.496)
    edge = np.maximum(edge, smooth(a, 0.838, 0.991) * 0.834)
    col = mix(col, [0.124, 0.081, 0.07], edge)
    col = mix(col, [0.105, 0.076, 0.071], bell(u, 0, 0.044) * (0.147 + 0.684 * (1.0 - t)))
    col = mix(col, [0.038, 0.032, 0.03], smooth(pit, 1.19, 0.763))
    features.place(pack(x, y, z), col, "head", "Rhinarium")
    for topedge in [True, False]:
        x0 = x[-1] if topedge else x[0]
        y0 = y[-1] if topedge else y[0]
        z0 = z[-1] if topedge else z[0]
        a, h = np.meshgrid(np.abs(u[0]), np.linspace(0, 1, 16))
        xc = x0 * (1 + 0.086 * h)
        zc = z0 + h * (6.17 if topedge else -5.15) * (1.0 - a**7)
        deep = skin_y(xc, zc)
        yc = y0 + (deep + 0.29 - y0) * h**1.164
        yc -= 0.321 * np.sin(h * pi)
        grey = 0.566 + 0.094 * np.cos(2.41 * xc) + 0.062 * np.sin(4.14 * xc + 2.4 * zc)
        grey -= 0.117 * bell(a, 0.198, 0.443) * smooth(h, 0.85, 0.0)
        cb = mix(
            [0.277, 0.225, 0.209] if topedge else [0.083, 0.062, 0.053],
            pack(grey, grey * 0.969, grey * 0.95),
            smooth(h, 0.018, 0.373),
        )
        features.place(pack(xc, yc, zc), cb, label="Rhinarium", flip=not topedge)
    for s in [-1, 1]:
        r = np.linspace(0, 1, 34)
        x = s * (5.27 + 17.93 * r)
        z = 587.46 + 7.23 * (1.0 - np.exp(-7.22 * r)) + 11.75 * r**3.93
        y = -642.87 + 0.541 * r + 12.7 * r**2.07
        y += (skin_y(x, z) - 0.414 - y) * smooth(r, 0.522, 1.0)
        y = np.minimum(y, skin_y(x, z) - 0.116)
        rads = 0.641 + 2.137 * bell(r, 0.253, 0.279) + 0.671 * bell(r, 0.726, 0.321) - 0.685 * r**5
        val = 0.053 + 0.147 * r**2.61
        features.line(pack(x, y, z), rads, pack(val, val * 0.754, val * 0.637), n=9, label="Rhinarium")
    t = np.linspace(0, 1, 24)
    z = 585.88 - t * 16.29
    x = np.zeros_like(z)
    y = skin_y(x, z) - 0.653 - 1.07 * bell(z, 584.31, 1.786)
    features.line(pack(x, y, z), 1.071 - 0.49 * t + 0.52 * t**4, [0.097, 0.071, 0.061], n=9, label="Lid")


def pore(j, k):
    return 13.371 + 8.251 * k + 3.13 * j, 575.29 + 6.66 * j + k * 1.08 + k * k * 0.195 + 0.47 * j * k


def whiskers(s):
    a = np.linspace(0, 1, 63)
    x = s * (0.01 + 43.97 * a)
    z = 565.88 + 3.25 * bell(a, 0, 0.148) + 3.86 * a**2.38 - 0.515 * bell(a, 0.429, 0.272)
    y = skin_y(x, z)
    shade = 0.117 + 0.172 * a
    features.line(
        pack(x, y - 0.817, z),
        1.703 * (1.0 - a**1.64) + 0.129,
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
            xp = x + s * b * 1.913
            zp = z + b * rot * 2.31
            yp = skin_y(xp, zp) - 0.345
            shade = rng.uniform(0.132, 0.284)
            features.line(
                pack(xp, yp, zp),
                (0.093 + 1.026 * np.sqrt(1 - b * b)) * rng.uniform(0.821, 1.169),
                [shade, 0.876 * shade, 0.74 * shade],
                n=7,
            )
            if k == 0 and j < 2:
                continue
            length = rng.uniform(91, 141) + 7.51 * k - 5.3 * j
            ext = rng.uniform(1.1, 8.49) - k * 0.767
            retreat = rng.uniform(0.932, 1.234) + 0.071 * k - 0.051 * j
            drop = rng.uniform(36, 85) + 9.61 * (2 - j)
            lift = rng.uniform(-2.0, 14.4) + 5.11 * j + 1.69 * k
            turn = rng.uniform(-0.13, 0.05)
            if k == 1:
                retreat -= 0.073
                ext += 3.1
                length *= 0.857
            if k == 2 and j == 1:
                drop *= 1.171
                lift -= 11.67
            if k == 3 and j == 0:
                lift = -6.3
                retreat = 0.944
            rad = rng.uniform(0.357, 0.493) * (1 - 0.981 * t) ** 0.923
            path = pack(
                x + s * length * (1.017 * t + 0.08 * t * t + turn * t**3),
                y
                - 0.762
                - ext * (0.16 * t + 0.611 * np.sin(2.086 * t))
                + retreat * length * (0.572 * t + 0.428 * t**1.53),
                z + lift * np.sin(1.811 * t) - drop * t**2.237,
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
        dy = rng.uniform(5, 16)
        path = pack(
            x + s * dx * (0.781 * t + 0.27 * t * t),
            y - dy * np.sin(t * 2.14) + 11.0 * t * t,
            z + dz * (0.791 * t + 0.213 * np.sin(2.35 * t)),
        )
        filaments.line(path, 0.14 * (1 - 0.982 * t), [0.797, 0.778, 0.751], n=4, label="Whisker")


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
        yc = yc - 18.11 - 16.36 * bell(z, 743, 61) + 4.09 * bell(z, 688, 29)
        xc = xc - 1.35 - 3.85 * bell(z, 693, 32) + 3.18 * bell(z, 746, 37)
        u = np.cos(a)
        v = np.sin(a)
        axis = 0.057 + 0.113 * smooth(z, 767, 715)
        d = smooth(v, 0.26, -0.13)
        pit = smooth(z, 680, 714) * smooth(z, 806, 773)
        cavity = 1.094 * bell(u, 0.054, 0.733) + 0.664 * bell(u, 0.39, 0.313) + 0.21 * bell(u, -0.49, 0.237)
        roll = pit * (
            0.315 * bell(u, 0.762, 0.146) + 0.229 * bell(u, -0.689, 0.21) + 0.042 * bell(u, 0.913, 0.144)
        )
        ridge = 0.675 * bell(z - 12.0 * u, 702, 7.1) * bell(u, 0.648, 0.328) + 0.467 * bell(
            z + 21.0 * u, 717, 6.17
        ) * bell(u, 0.43, 0.383)
        ridge += 0.293 * bell(z - 17.0 * u, 703, 7.2) * bell(u, -0.298, 0.367)
        front = (v * v) * (pit * cavity - ridge) - roll
        x = 0.931 * w * u
        y = 0.851 * h * (v + d * front)
        x1 = xc + x * np.cos(axis) - y * np.sin(axis) - 1.88 * bell(z, 750, 64)
        y1 = yc + x * np.sin(axis) + y * np.cos(axis)
        z1 = z - 3.14 * bell(z, 701, 51) * u + 4.42 * bell(z, 722, 42) * u * u + 6.03 * bell(z, 729, 36)
        dark = bell(u, -0.812, 0.158) * smooth(z, 698, 773)
        bowl = bell(u, 0.207, 0.448) * bell(z, 728, 47)
        gloss = bell(u, 0.791, 0.163)
        tone = (
            0.627
            - 0.462 * bowl
            - 0.312 * dark
            + 0.219 * gloss
            - 0.193 * bell(u, 0.981, 0.124)
            + 0.208 * bell(u, -0.55, 0.185)
        )
        tone += 0.031 * np.cos(u * 32.0 + z * 0.27) + 0.121 * ridge
        inner = pack(tone, tone * 0.896, tone * 0.84)
        backmask = bell(u, 0.13, 0.64) * bell(z, 736, 30)
        back = 0.268 + 0.425 * backmask - 0.147 * smooth(z, 757, 797)
        outer = pack(back, back * 0.984, back * 1.003)
        color = mix(outer, inner, smooth(v, 0.232, -0.257))
        edge = smooth(z, 737 + u * 26, 789 + u * 19) * smooth(-u, 0.517, 0.897)
        color = mix(color, [0.071, 0.057, 0.053], np.maximum(edge, smooth(z, 796, 808)))
        return pack(sign * x1, y1, z1), color

    a, z = np.meshgrid(np.arange(76) * 2 * pi / 76.0, np.linspace(652, 808, 52))
    p, c = pinnaz(a, z)
    features.place(p, c, bone, "Pinna", True, sign < 0)
    for j in range(141):
        t = np.linspace(0, 1, 13)
        low = rng.uniform(789, 804.61)
        a = rng.uniform(0.0, 2.0 * pi)
        source, _ = pinnaz(a, low)
        delta = source - np.array([116.3 * sign, -461.0, 802.0])
        delta[0] *= 0.69
        delta[1] *= 0.726
        origin = np.array([116.3 * sign, -461.0, 802.0]) + delta
        height = 808.0 - low
        length = (rng.triangular(24.0, 51.0, 85.0) if j < 121 else rng.triangular(48.0, 65.0, 87.0)) + height
        if j % 15 == 3:
            length *= 1.086
        theta = rng.normal(0, 0.082)
        side = rng.normal(0, 0.089)
        ph = rng.uniform(0.0, 6.28)
        tension = rng.normal(0.947, 0.15)
        w = t * length
        flutter = (
            0.499 * np.sin(2.52 * t + ph) + 0.377 * np.sin(6.41 * t + ph) + 0.181 * np.sin(12.3 * t - ph)
        )
        x = origin[0] - delta[0] * smooth(w, 0.0, 36.0) * 0.749
        x += sign * (
            w * ((0.353 if sign < 0 else 0.84) + theta)
            + tension * (0.586 if sign < 0 else -0.734) * w * w / 85.0
        )
        x += sign * flutter + t**3 * rng.normal(0, 4.97)
        y = (
            origin[1]
            - delta[1] * smooth(w, 0.0, 31.0) * 0.551
            + w * (side + 0.207)
            + 0.91 * flutter
            + t**3 * rng.normal(0, 4.1)
        )
        z = origin[2] + w * (0.981 - 0.094 * t**2) + 0.566 * flutter
        tone = rng.uniform(0.041, 0.157)
        tip = tone + rng.uniform(0.084, 0.76)
        if j % 5 == 1:
            tip = rng.uniform(0.471, 0.851)
        black = mix(
            [tone * 0.963, tone * 0.917, tone], [tip, tip * 0.951, tip * 0.979], smooth(t, 0.47, 0.993)
        )
        rad = rng.uniform(0.149, 0.517) * (1.0 - t * 0.983) ** 0.795
        filaments.line(pack(x, y, z), rad, black, "pencil_" + which, n=4, label="Pencils")
    for j in range(367):
        t = np.linspace(0, 1, 7)
        z = rng.uniform(689, 792)
        u = rng.choice([-1, 1]) * rng.uniform(0.52, 0.94)
        p, _ = pinnaz(-np.arccos(u), z)
        u0 = np.sign(u)
        length = rng.uniform(12, 34) * (0.95 - 0.53 * smooth(z, 730, 796))
        dx = -0.75 * u0 + rng.normal(0, 0.21)
        dz = rng.uniform(-0.12, 0.62) - 0.32 * bell(z, 721, 29)
        dy = rng.uniform(0.186, 0.616)
        path = p + length * pack(
            sign * dx * (0.89 * t + 0.115 * t**2),
            -dy * (0.51 * t + np.sin(2.4 * t)) + 0.21 * dx * t,
            dz * t + 0.245 * np.sin(pi * t),
        )
        value = rng.uniform(0.644, 0.981)
        if u > 0 and rng.random() < 0.812:
            value *= 0.518
        tone = mix(
            [value * 0.53, value * 0.485, value * 0.42],
            [value, value * 0.992, value * 0.974],
            smooth(t, 0.0, 0.75),
        )
        filaments.line(path, 0.201 * (1 - 0.965 * t), tone, bone, n=3, label="Down")
    for j in range(5):
        count = [1656, 3342, 1773, 1843, 1121][j]
        if j == 0:
            z = rng.uniform(698, 797, count)
            u = np.clip(rng.normal(-0.474, 0.133, count), -0.863, -0.215)
        elif j == 1:
            z = rng.uniform(672, 795, count)
            u = rng.uniform(-0.979, 0.956, count)
        elif j == 3:
            z = rng.uniform(654, 717, count)
            u = rng.uniform(-0.88, 0.98, count)
        elif j == 4:
            z = rng.uniform(705, 797, count)
            u = rng.uniform(0.67, 0.992, count)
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
                sign * rng.uniform(0.773, 1.127, count),
                rng.uniform(-0.82, -0.22, count),
                rng.uniform(-0.16, 0.31, count) - 0.377 * bell(z, 723, 18) + 0.347 * np.sin(z * 0.202),
            )
            span = rng.uniform(16.0, 38.0, count) * (1.0 + 0.214 * np.cos(z * 0.221))
            curve = pack(-0.081 * sign, rng.uniform(-0.307, -0.191, count), rng.uniform(0.188, 0.463, count))
            lum = rng.uniform(0.853, 1.18, count) - 0.441 * bell(z, 699, 17) - 0.053 * bell(u, -0.516, 0.24)
        elif j == 1:
            direction = pack(
                sign * rng.uniform(0.18, 0.51, count),
                rng.uniform(-0.071, 0.493, count),
                rng.uniform(0.733, 1.52, count),
            )
            span = rng.uniform(4.0, 14.0, count)
            curve = pack(0.18 * sign, rng.uniform(0.085, 0.36, count), rng.uniform(0.11, 0.37, count))
            lum = rng.uniform(0.17, 0.496, count) + 0.336 * bell(z, 717, 24)
        elif j == 3:
            direction = pack(
                sign * rng.uniform(-0.31, 0.49, count),
                rng.uniform(-1.0, -0.399, count),
                rng.uniform(0.65, 1.23, count) - 0.23 * bell(z, 690, 32),
            )
            span = rng.uniform(9.0, 22.0, count)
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
            span = rng.uniform(4.0, 16.0, count)
            curve = pack(
                sign * rng.uniform(0.04, 0.193, count),
                rng.uniform(-0.26, -0.19, count),
                rng.uniform(0.08, 0.15, count),
            )
            lum = rng.uniform(0.64, 0.979, count) - 0.12 * bell(z, 727, 18)
        else:
            direction = pack(
                sign * u * rng.uniform(0.28, 0.54, count),
                rng.uniform(-0.49, 0.02, count),
                rng.uniform(0.991, 1.48, count),
            )
            span = rng.uniform(6.0, 14.0, count)
            curve = pack(0.28 * sign * u, rng.uniform(-0.33, 0.12, count), rng.uniform(0.06, 0.24, count))
            lum = rng.uniform(0.69, 0.987, count) * (0.177 + 0.799 * smooth(u, -0.63, 0.356))
        distance = np.minimum(span, (812 - z) * 0.66)
        direction = unit(direction)
        width = rng.uniform(0.144, 0.344, count)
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
    chin = bell(d, 0, 47) * bell(z, 548, 11)
    bridge = bell(d, 0.0, 18.0)
    brow = bell(m, 2, 20) * bell(ridge, 670, 10)
    cheek = bell(d, 89, 29) * bell(z, 606, 56)
    tone = 0.636 - 0.246 * smooth(z, 622, 721) - 0.204 * smooth(d, 54, 106) - 0.018 * cheek
    tone += 0.167 * bell(d, 23, 44) * bell(z, 578, 37)
    tone += mask * ((local - 0.601) * 1.19 - 0.127) * (1.0 - 0.733 * eye)
    tone -= 0.073 * bell(d, 14, 9) * bell(z, 687, 14.0)
    tone -= 0.063 * bell(d, 53, 28) * bell(z, 690, 10)
    tone += 0.181 * bell(d, 37, 9.0) * bell(z, 686, 17)
    tone += 0.096 * bell(d, 26, 14.0) * bell(z, 692, 18.0)
    tone -= 0.046 * bell(d, 0, 41) * bell(z, 716, 34.0)
    tone += 0.137 * brow + 0.114 * bell(m, 0, 22.0) * bell(ridge, 667, 5.6)
    tone += 0.089 * bell(d, 57, 19) * bell(z, 667, 6.43)
    tone += 0.072 * bell(d, 67, 18) * bell(z, 657, 9.74)
    tone -= 0.181 * bell(d, 67, 16.2) * bell(z - 0.14 * (d - 55), 661.0, 4.18)
    tone -= 0.425 * bell(d, 25.0, 6.3) * bell(z - 0.657 * (d - 25), 649.0, 11.0)
    tone -= 0.285 * bell(d, 27.0, 5.0) * bell(z - 0.619 * (d - 27), 651.0, 7.0)
    tone -= 0.191 * bell(d, 22.0, 3.41) * bell(z - 0.71 * (d - 22), 640.0, 12.0)
    rim = bell(m, 1, 17) * bell(ridge, 642.6 + 4.69 * np.minimum(m * m / 219, 1.0), 4.939)
    tone += 0.922 * rim + 0.171 * bell(m, 6, 21) * bell(ridge, 645, 8.6)
    tone -= 0.218 * bell(d, 51.0, 18.0) * bell(z - 0.332 * (d - 44), 636.1, 3.17)
    tone -= 0.175 * bell(d, 61.0, 24.0) * bell(z + 0.14 * (d - 61), 632.0, 3.72)
    tone -= 0.126 * bell(d, 72.0, 23.0) * bell(z + 0.42 * (d - 72), 621.0, 2.92)
    tone -= 0.08 * bell(d, 89.0, 31.0) * bell(z + 0.36 * (d - 87), 610.0, 6.8)
    tone -= 0.16 * bridge * bell(z, 604.0, 9.0)
    tone -= 0.126 * bridge * bell(z, 624.0, 21.0)
    tone -= 0.164 * bell(d, 22.0, 5.51) * bell(z, 603.0, 5.8)
    tone += 0.047 * muzzle + 0.041 * bell(d, 54.0, 23.0) * bell(z, 585.0, 26.0)
    tone -= 0.093 * bell(d, 39, 19) * bell(z + 0.147 * m, 590, 4.2)
    tone -= 0.085 * bell(d, 26, 21) * bell(z - 0.268 * d, 582.0, 2.81)
    for j in range(3):
        for k in range(5):
            u, v = pore(j, k)
            tone -= 0.358 * bell(d, u, 2.68) * bell(z, v, 2.01)
    tone += 0.621 * chin + 0.074 * bell(d, 12, 39) * bell(z, 547, 12)
    tone -= (
        0.716
        * bell(d, 0, 36.0)
        * bell(z - 3.14 * bell(d, 0, 6.2) - 3.31 * (np.minimum(d, 48) / 45.21) ** 2.53, 565.9, 4.45)
    )
    tone -= 0.332 * bell(d, 0, 2.37) * bell(z, 578.0, 8.0)
    tone -= 0.17 * bell(d, 22, 14.0) * bell(z, 566.0, 4.02)
    return np.clip(tone, 0.095, 0.976), front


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
eyes.data.materials[0] = base_mat("Honey • cornea", 0.237, 0.26, 0.552)
wires.data.materials[0] = base_mat("Vibrissae", 0.45, 0.333)
C.view_layer.update()
