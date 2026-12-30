vlist = []
flist = []
part = 0
areas = {}


def loft(stations, axis, n=56):
    base = len(vlist)
    a = np.arange(n) * 2 * pi / n
    for j, row in enumerate(stations):
        level, xc, yc, rx, ry = row[:5]
        c = np.cos(a)
        s = np.sin(a)
        x = xc + c * rx * (1 + (row[5] if len(row) > 5 else 0) * s)
        y = yc + s * ry
        l = np.full(n, level)
        vlist.extend(
            (np.array([2000 * part, 0, 0]) + np.column_stack([x, l, y] if axis == "y" else [x, y, l]))
            * 0.001
        )
        if j:
            for i in range(n):
                u = base + (j - 1) * n + i
                w = base + (j - 1) * n + (i + 1) % n
                flist.append((u, u + n, w + n, w) if axis == "y" else (u, w, w + n, u + n))
    last = base + (len(stations) - 1) * n
    cap = [tuple(range(base, base + n)), tuple(reversed(range(last, last + n)))]
    flist.extend(cap if axis == "y" else [tuple(reversed(f)) for f in cap])


def mass(stations, width=0.0):
    loft(
        [
            (y, 0, (lo + hi) / 2, w, (hi - lo) / 2, more[0] if more else width)
            for y, w, lo, hi, *more in stations
        ],
        "y",
        92,
    )


mass(
    [
        (-482, 40, 515, 644),
        (-455, 64, 483, 689),
        (-425, 83, 438, 713),
        (-391, 98, 395, 712),
        (-357, 106, 357, 709),
        (-338, 109, 342, 701),
        (-305, 115, 326, 689),
        (-271, 119, 316, 677),
        (-238, 125, 312, 672),
        (-196, 128, 311, 669),
        (-147, 130, 315, 667),
        (-100, 128, 322, 662),
        (-45, 124, 332, 657),
        (15, 116, 344, 657),
        (62, 109, 355, 658),
        (100, 103, 362, 661),
        (141, 102, 365, 666),
        (173, 106, 363, 671),
        (220, 113, 359, 676),
        (259, 118, 355, 679),
        (298, 120, 361, 678),
        (335, 117, 377, 669),
        (366, 108, 403, 647),
        (399, 88, 438, 610),
        (422, 45, 482, 574),
        (431, 14, 503, 548),
    ],
    0.085,
)
skull = [
    (504, 41, 426, 338, [481, 477, 470, 459, 442]),
    (516, 55, 439, 338, [528, 524, 512, 491, 470, 452]),
    (526, 64, 449, 338, [565, 561, 547, 532, 513, 494, 466]),
    (533, 72, 454, 338, [589, 584, 571, 553, 535, 511, 489, 466]),
    (538, 77, 458, 339, [604, 601, 590, 571, 551, 527, 503, 483]),
    (543, 81, 463, 342, [612, 609, 602, 586, 562, 538, 514, 492, 469]),
    (549, 85, 468, 343, [616, 613, 606, 595, 572, 546, 525, 503, 484]),
    (555, 89, 472, 344, [618, 616, 609, 598, 582, 558, 537, 519, 494]),
    (560, 93, 474, 344, [618, 619, 616, 606, 585, 557, 538, 522, 497, 481]),
    (565, 96, 476, 344, [620, 621, 620, 612, 598, 577, 544, 529, 507, 492]),
    (573, 100, 477, 344, [622, 624, 625, 621, 609, 592, 561, 544, 521, 504]),
    (581, 102, 479, 344, [626, 625, 624, 619, 609, 591, 565, 551, 536, 519, 492]),
    (590, 104, 481, 345, [634, 630, 625, 617, 606, 590, 568, 556, 544, 525, 501]),
    (603, 106, 483, 345, [638, 631, 618, 608, 595, 587, 578, 571, 552, 531, 508]),
    (614, 107, 485, 345, [628, 620, 610, 600, 592, 584, 581, 576, 561, 540, 514]),
    (624, 107, 486, 345, [619, 612, 604, 593, 585, 582, 579, 574, 563, 541, 517]),
    (635, 107, 486, 346, [611, 605, 594, 587, 579, 574, 571, 566, 555, 538, 514]),
    (645, 105, 486, 348, [605, 600, 589, 578, 575, 570, 566, 560, 551, 535, 513]),
    (657, 106, 485, 349, [598, 593, 585, 577, 572, 569, 565, 559, 548, 532, 511]),
    (668, 104, 484, 353, [592, 589, 586, 581, 578, 574, 569, 562, 550, 532, 506]),
    (677, 103, 483, 357, [582, 580, 579, 579, 577, 573, 567, 559, 547, 528, 501]),
    (692, 101, 483, 364, [574, 573, 573, 572, 568, 563, 554, 544, 533, 517, 494]),
    (706, 97, 483, 371, [562, 561, 560, 558, 554, 549, 541, 531, 520, 505]),
    (719, 91, 484, 381, [545, 544, 542, 541, 538, 533, 527, 518, 507, 493]),
    (730, 82, 485, 393, [530, 529, 528, 526, 523, 518, 513, 505, 494]),
    (739, 69, 485, 410, [516, 515, 513, 511, 509, 504, 498]),
    (745, 53, 483, 427, [504, 502, 501, 497, 494, 489]),
    (748, 36, 481, 446, [494, 493, 491, 487]),
    (750, 16, 480, 465, [485, 484]),
]


def cranium():
    n = 128
    a = np.arange(n) * 2 * pi / n
    start = len(vlist)
    for j, (z, w, mid, back, front) in enumerate(skull):
        x = w * np.cos(a)
        d = np.abs(x)
        forward = np.interp(d, [k * 10.0 for k in range(len(front))] + [w], front + [mid])
        y = np.where(np.sin(a) < 0, -forward, -mid + np.sin(a) * (mid - back))
        vlist.extend(np.column_stack([x, y, np.full(n, z)]) * 0.001)
        if j:
            for i in range(n):
                k = start + (j - 1) * n + i
                t = start + (j - 1) * n + (i + 1) % n
                flist.append((k, t, t + n, k + n))
    flist.append(tuple(range(start + n - 1, start - 1, -1)))
    flist.append(tuple(range(len(vlist) - n, len(vlist))))


cranium()
for side in (-1, 1):

    def limb(rows):
        if part in (1, 2):
            areas.setdefault(part, rows)
        loft([(z, side * x, y, rx, ry, *more) for z, x, y, rx, ry, *more in rows], "z", 56)

    part = side
    limb(
        [
            (17, 84, -299, 26, 28),
            (34, 84, -299, 36, 38),
            (57, 84, -298, 39, 38),
            (75, 84, -295, 34, 36),
            (99, 84, -289, 28, 30),
            (121, 84, -284, 32, 35),
            (137, 84, -282, 32, 34),
            (165, 84, -278, 28, 32),
            (201, 84, -270, 31.6, 37.5),
            (227, 85, -266, 37, 42),
            (254, 86, -257, 42, 51, 0.02),
            (279, 87, -251, 45, 54, 0.055),
            (299, 88, -246, 46, 58, 0.08),
            (320, 89, -241, 48, 64, 0.09),
            (347, 90, -240, 51, 70, 0.03),
            (368, 91, -242, 53, 73, -0.045),
            (399, 91, -258, 53, 76, -0.08),
            (438, 88, -273, 55, 81, -0.06),
            (471, 84, -280, 56, 82, -0.05),
            (509, 83, -260, 59, 92),
            (544, 80, -242, 58, 95, 0.046),
            (578, 77, -224, 55, 90, 0.073),
            (611, 71, -204, 49, 74, 0.078),
            (640, 63, -186, 38, 54),
            (652, 53, -178, 21, 36),
            (657, 43, -178, 12, 28),
        ]
    )
    part = 2 * side
    limb(
        [
            (19, 84, 315, 29, 34),
            (43, 84, 315, 34, 37),
            (82, 84, 318, 34, 37),
            (110, 83, 320, 27, 31),
            (150, 83, 326, 27, 33, 0.08),
            (182, 84, 324, 34, 42, 0.02),
            (199, 85, 325, 32, 44, -0.04),
            (215, 85, 310, 37, 46, -0.125),
            (240, 86, 289, 40, 50, 0.03),
            (263, 87, 268, 45, 57, 0.054),
            (286, 87, 252, 49, 66, 0.08),
            (310, 88, 237, 54, 78, 0.09),
            (342, 89, 232, 57, 84, 0.03),
            (372, 89, 234, 60, 94, -0.1),
            (395, 89, 241, 63, 104, -0.11),
            (437, 89, 251, 68, 123, -0.08),
            (478, 87, 266, 71, 134),
            (522, 85, 278, 73, 133),
            (560, 79, 282, 70, 124),
            (604, 71, 277, 63, 102),
            (643, 62, 274, 53, 79),
            (661, 55, 272, 35, 63),
            (668, 49, 263, 27, 42),
            (672, 45, 263, 12, 31),
        ]
    )
    for loc in (-300, 314):
        part = side if loc < 0 else side * 2
        limb(
            [
                (0, 84, loc - 17, 38, 42),
                (8, 84, loc - 17, 46, 47),
                (19, 84, loc - 19, 49, 52),
                (39, 84, loc - 17, 45, 52),
                (55, 84, loc - 14, 42, 46),
                (67, 84, loc - 10, 41, 43),
                (77, 84, loc - 10, 32, 27),
                (83, 84, loc - 6, 24, 19),
            ]
        )
        for dt in [-1.5, -0.5, 0.5, 1.5]:
            u = 84 + dt * 24.38
            yy = loc - 70.41 + 11.53 * abs(dt) + 1.37 * dt
            limb(
                [
                    (0, u, yy + 3, 10, 20),
                    (7, u, yy - 4, 14, 29),
                    (16, u, yy - 6, 15.9, 34),
                    (27, u, yy - 4, 16.1, 34),
                    (39, u - 0.45 * dt, yy, 15.49, 31),
                    (51, u - dt * 1.42, yy + 9, 14.76, 27),
                    (61, u - 3 * dt, yy + 17, 13, 19),
                    (68, u - 4 * dt, yy + 24, 8, 12),
                ]
            )
    part = 0
part = 3
loft(
    [
        (354, 0, 567, 24, 31),
        (392, 0, 549, 31, 39),
        (428, 0, 522, 36, 43),
        (458, 0, 492, 37, 47),
        (488, 0, 460, 37, 47),
        (520, 0, 421, 37, 49),
        (541, 0, 395, 36, 47),
        (551, 0, 384, 35, 41),
        (563, 0, 377, 31, 39),
        (571, 0, 373, 23, 29),
        (575, 0, 370, 9, 16),
    ],
    "y",
    48,
)


def spread(s, z):
    return np.where(np.abs(s) == 1, 61 * smooth(z, 501, 320), 75 * smooth(z, 531, 342))


def displaced():
    a = np.array(vlist) * 1000
    part = np.rint(a[:, 0] / 2000)
    a[:, 0] += np.where(part == 3, 0, np.sign(part) * spread(part, a[:, 2]) - 2000 * part)
    return (a * 0.001).tolist()


cat = mesh("Body", displaced(), flist)
for o in C.selected_objects:
    o.select_set(False)
C.view_layer.objects.active = cat
cat.select_set(True)
arm = cat.modifiers[0]
arm.show_viewport = False
cat.data.remesh_voxel_size = 0.00385
cat.data.remesh_voxel_adaptivity = 0.0
bpy.ops.object.voxel_remesh()
m = cat.data
p = coords(m)
part = np.rint(p[:, 0] * 0.5).astype(np.int32)
p[:, 0] -= part * 2
ed = np.empty((len(m.edges), 2), np.int32)
m.edges.foreach_get("vertices", ed.ravel())
row, col = np.vstack([ed, ed[:, ::-1]]).T
cnt = np.bincount(row)[:, None]
x, y, z = p.T.copy()
amount = 0.91 - 0.58 * smooth(-y, 0.518, 0.589) - 0.61 * smooth(z, 0.107, 0.043)
q = p.copy()


def average(v):
    return np.column_stack([np.bincount(row, weights=a[col]) for a in v.T]) / cnt


for _ in range(30):
    q += amount[:, None] * (average(q) - q)
x, y, z = q.T.copy()
d = np.abs(x)
f = y < 0


def proximity(kind):
    levels = np.array([r[:5] for r in areas[kind]], dtype=float) * 0.001
    u, v, a, b = [np.interp(z, levels[:, 0], c) for c in levels[:, 1:].T]
    dist = spread(kind, z * 1000) * 0.001
    rho = np.sqrt(((d - u - dist) / a) ** 2 + ((y - v) / b) ** 2)
    return np.maximum(np.maximum(z - levels[-1, 0], levels[0, 0] - z), (rho - 1) * (0.65 * a + 0.35 * b))


df = proximity(1)
dh = proximity(2)
dist = np.where(f, 0.061, 0.075) * np.where(f, smooth(z, 0.501, 0.320), smooth(z, 0.531, 0.342))


def blur(x, v, n):
    for _ in range(n):
        x = x + v * (np.bincount(row, weights=x[col]) / cnt[:, 0] - x)
    return x


gate = smooth(np.minimum(df, dh), 0.010, 0.0034)
gate = np.where(z < 0.30, 1.0, gate)
gate *= part == 0
gate = blur(gate, 0.93, 50)
fac = gate * dist
q[:, 0] -= np.sign(x) * fac
morph = (
    0.93
    * smooth(z, 0.246, 0.369)
    * smooth(z, 0.709, 0.568)
    * smooth(abs(y), 0.04, 0.146)
    * smooth(y, -0.472, -0.323)
    * smooth(d, 0.014, 0.077)
)
for _ in range(89):
    q += morph[:, None] * (average(q) - q)
x, y, z = q.T.copy()
d = np.abs(x)
front = smooth(-y, 0.505, 0.564)
h = z - 0.31 * (d - 0.043)
orbit = bell(d, 0.043, 0.021) * bell(h, 0.656, 0.010)
q[:, 1] += 0.0037 * orbit * front
q[:, 1] -= 0.002 * bell(d, 0.029, 0.019) * bell(z, 0.676, 0.015) * front
q[:, 1] += (
    0.0059
    * front
    * bell(d, 0.021, 0.043)
    * bell(z - 0.003 * bell(d, 0, 0.008) - 0.0019 * smooth(d, 0.023, 0.041), 0.565, 0.0031)
)
q[:, 1] += 0.0026 * front * bell(d, 0, 0.0031) * bell(z, 0.573, 0.013)
q[:, 1] -= 0.0028 * front * bell(d, 0.027, 0.018) * bell(z, 0.585, 0.013)
q[:, 2] += 0.0062 * smooth(-y, 0.512, 0.619) * smooth(z, 0.567, 0.537)
under = smooth(z, 0.595, 0.511)
drift = 0.034 * bell(y, -0.505, 0.061) * smooth(d, 0.095, 0.032) * under
q[:, 2] += 0.272 * drift - 0.0045 * bell(y, -0.600, 0.032) * bell(d, 0, 0.034) * under
q[:, 0] -= np.sign(x) * 0.0026 * bell(y, -0.508, 0.056) * smooth(z, 0.596, 0.522) * smooth(d, 0.035, 0.072)
q[:, 1] -= front * 0.0019 * bell(d, 0.029, 0.026) * bell(z, 0.577, 0.018)
q[:, 1] += 0.0045 * bell(z, 0.565, 0.041) * bell(d, 0.056, 0.016) * front
q[:, 0] += (
    np.sign(x)
    * 0.0037
    * bell(y + 0.237 - 0.63 * (z - 0.52), 0, 0.041)
    * bell(z, 0.548, 0.09)
    * smooth(d, 0.081, 0.12)
)
q[:, 0] -= np.sign(x) * 0.0037 * bell(y, -0.195, 0.029) * bell(z, 0.391, 0.044) * smooth(d, 0.083, 0.122)
q[:, 0] += np.sign(x) * 0.0034 * bell(y, 0.257, 0.073) * bell(z, 0.456, 0.08) * smooth(d, 0.093, 0.123)
u = (d - 0.084) / 0.025
dy = np.where(y < 0, -0.30 - y, 0.314 - y)
toe = smooth(z, 0.077, 0.048) * smooth(dy, 0.018, 0.087)
fold = bell(u, 0, 0.23) + bell(u, 1, 0.218) + bell(u, -1, 0.218)
q[:, 1] += toe * (0.0021 * fold - 0.0014 * bell(u, 0, 0.85))
q[:, 2] -= 0.00188 * toe * fold * smooth(z, 0.005, 0.026)
jaw = bell(y, -0.584, 0.043) * bell(d, 0.016, 0.031) * smooth(z, 0.561, 0.529)
q[:, 2] -= 0.0031 * jaw
q[:, 1] -= 0.0043 * jaw
q[:, 1] += 0.0007 * bell(d, 0, 0.016) * bell(z, 0.60, 0.016) * front
q[:, 0] += np.sign(x) * 0.0028 * bell(y, -0.567, 0.039) * bell(d, 0.058, 0.017) * bell(z, 0.65, 0.032)
q[:, 1] -= 0.00132 * bell(d, 0.050, 0.023) * bell(z, 0.652, 0.018) * front
q[:, 1] -= 0.0023 * bell(d, 0.039, 0.039) * bell(z, 0.566, 0.019) * front
q[:, 2] -= 0.0016 * bell(z, 0.549, 0.018) * bell(d, 0.032, 0.033) * front
q[:, 0] += np.sign(x) * 0.00092 * bell(z, 0.584, 0.029) * bell(d, 0.046, 0.017) * front
q[:, 0] += np.sign(x) * 0.0024 * bell(z, 0.641, 0.027) * bell(d, 0.092, 0.019) * front
q[:, 1] -= 0.0034 * bell(d, 0.026, 0.014) * bell(z, 0.672, 0.014) * front
bridge = bell(z, 0.585, 0.0147) * bell(d, 0.0051, 0.0182)
q[:, 1] -= front * (0.01245 * bridge + 0.00346 * bell(z, 0.597, 0.0094) * bell(d, 0.0165, 0.00845))
q[:, 1] += 0.0013 * bell(d, 0.0, 0.0026) * bell(z, 0.576, 0.009) * front
q[:, 1] -= front * (0.00631 * bell(d, 0.043, 0.0196) * bell(z - 0.16 * (d - 0.043), 0.654, 0.0201))
q[:, 1] -= front * 0.0031 * bell(d, 0.035, 0.0171) * bell(z - 0.20 * (d - 0.043), 0.645, 0.0143)
q[:, 1] -= front * 0.00252 * bell(d, 0.032, 0.015) * bell(z, 0.633, 0.0133)
q[:, 1] -= front * 0.00278 * bell(d, 0.059, 0.016) * bell(z, 0.671, 0.011)
q[:, 2] = np.maximum(0, q[:, 2] - 0.0025 * smooth(z, 0.022, 0))
for _ in range(12):
    q += 0.661 * bell(y, -0.422, 0.101)[:, None] * bell(z, 0.486, 0.086)[:, None] * (average(q) - q)
q[:, 1] -= 0.0041 * smooth(-y, 0.344, 0.473) * smooth(-y, 0.54, 0.465) * smooth(z, 0.58, 0.488)
q[:, 0] += np.sign(x) * 0.0049 * smooth(d, 0.036, 0.096) * bell(y, -0.378, 0.103) * bell(z, 0.499, 0.105)
q[:, 1] -= 0.0016 * front * bell(z, 0.617, 0.011) * bell(d, 0, 0.019)
q[:, 1] += 0.0021 * front * bell(z, 0.691, 0.013) * bell(d, 0, 0.029)
q[:, 2] += 0.0031 * smooth(-y, 0.497, 0.58) * bell(z, 0.549, 0.013)


def phalanges(co):
    p = co * 1.0e3
    x, y, z = p.T.copy()
    u, f, palm, digits, pad, mask = mittens(p)
    sole = smooth(z, 19.0, 0.58)
    ball = smooth(pad, 1.36, 0.492)
    under = sole * (8.2 - 9.44 * ball + 0.81 * np.sin(u * 0.12))
    z1 = np.maximum(-1.29, z + under)
    z1 += sole * 3.1 * smooth(-f, 11, 32)
    toe = smooth(f, 34, 69) * smooth(z, 72, 41)
    branch = u + 0.625 * np.sin((f - 48) * 0.073) + 0.009 * (z - 21)
    split = bell(branch + 0.34, 0.0, 4.56) + bell(abs(branch) + 0.037 * (z - 21), 24.32, 4.31)
    indv = bell(abs(u), 12.5, 8.0) + 0.831 * bell(abs(u), 36.0, 8.4)
    ext = smooth(f, 49, 97)
    y1 = y + toe * split * (2.23 + 2.64 * bell(z, 34, 17.0))
    y1 -= toe * (1.21 * indv + 1.61 * bell(u, -12.0, 10.0) - 0.41 * bell(u, -37.0, 7.0))
    y1 += smooth(abs(u), 18.0, 46.0) * ext * 3.54 + ext * bell(z, 5.0, 7.0) * 1.05
    z1 += smooth(f, 24, 49) * smooth(z, 76, 54) * (2.76 * indv - 3.38 * split) * smooth(z, 8, 36)
    z1 += toe * 0.882 * split * smooth(z, 15.0, 3.0)
    z1 -= 1.89 * bell(u, 0.0, 27.0) * smooth(z, 23.0, 56.0) * smooth(z, 108, 69) * bell(f, 37.0, 29.0)
    z1 -= 8.11 * bell(abs(u), 42, 13.8) * smooth(z, 27.0, 51.0) * toe
    z1 -= 2.3 * bell(f, 91.0, 6.7) * smooth(z, 30.0, 54.0)
    x1 = x + np.sign(x) * (
        4.88 * np.tanh(u / 23.0) * toe
        + 1.32 * bell(f, 17.0, 22.0) * np.tanh(u / 37.0) * smooth(z, 64.0, 34.0)
    )
    y1 += 2.64 * bell(z, 76, 16) * bell(f, -38, 13)
    z1 -= 1.3 * bell(z, 57, 23.6) * smooth(f, 21, 49) * bell(u, 0, 58)
    z1 -= 2.31 * bell(z, 81, 23.0) * bell(f, 32.0, 26.0)
    z1 += 0.658 * smooth(abs(u), 35.0, 51.0) * smooth(z, 18.0, 3.0)
    y1 -= 1.36 * bell(abs(u), 13.1, 9.9) * ext
    y1 += 1.071 * bell(abs(u), 28.0, 7.6) * ext
    y1 += 1.1 * bell(u, 0.0, 5.4) * smooth(z, 53, 39) * ext
    out = np.column_stack([x1, y1, z1]) * 0.001
    return out


q = phalanges(q)
mixing = 0.621 * smooth(q[:, 2], 0.091, 0.064) * smooth(q[:, 2], -0.009, 0.008)
for _ in range(4):
    q += mixing[:, None] * (average(q) - q)


def malar(co):
    p = co * 1000.0
    x, y, z = p.T.copy()
    d = abs(x)
    anterior = smooth(-y, 492.0, 575.0)
    jaw = bell(z, 571.0, 18.0) * bell(d, 27.0, 20.0)
    pad = bell(z - 0.173 * (d - 31), 582.0, 21.0) * bell(d, 37.0, 20.0)
    taper = bell(z, 566.0, 20.0) * bell(d, 5.0, 27.0)
    tip = bell(z, 591.0, 21.0) * bell(d, 0.0, 21.0)
    groove = bell(z - 1.91 * bell(d, 0.0, 6.0), 564.0, 3.73)
    chin = bell(z, 552.0, 16.0) * bell(d, 9.0, 31.0)
    mid = bell(z, 550.0, 22.0) * bell(d, 38.0, 13.0)
    lower = bell(z, 541.0, 12.0) * bell(d, 26.0, 23.0)
    q = bell(d, 42.0, 17.0) * bell(z - 0.21 * (d - 42.0), 669.0, 8.0)
    brow = bell(d, 35.0, 21.0) * bell(z - 0.31 * (d - 42.0), 674.0, 15.0)
    fold = bell(d, 42.0, 23.0) * bell(z - 0.18 * (d - 42.0), 653.0, 9.0)
    bridge = bell(z, 615.0, 19.0) * bell(d, 0.0, 23.0)
    arch = bell(z, 687.0, 29.0) * bell(d, 16.0, 25.0)
    c = bell(z, 617.0, 35.0) * bell(d, 70.0, 21.0)
    p[:, 1] += anterior * (2.49 * tip - 6.64 * bridge - 1.11 * arch - 2.05 * c)
    p[:, 1] += anterior * (
        -4.97 * jaw
        - 6.72 * pad
        - 6.11 * taper
        + 2.52 * groove * smooth(d, 49.0, 34.0)
        - 11.53 * chin
        - 7.19 * mid
        - 6.44 * lower
    )
    p[:, 1] += anterior * (1.56 * fold - 3.39 * brow - 2.41 * q)
    p[:, 0] += np.sign(x) * anterior * smooth(d, 0, 26) * (4.41 * pad + 2.28 * lower + 2.11 * mid)
    p[:, 0] += np.sign(x) * 2.45 * smooth(-y, 457.0, 534.0) * bell(z, 621.0, 34.0) * bell(d, 92.0, 18.0)
    p[:, 2] += anterior * (1.13 * q + 2.18 * pad + 1.78 * chin + 1.76 * taper + 1.88 * lower)
    p[:, 2] += smooth(-y, 501.0, 586.0) * smooth(z, 576.0, 544.0) * (2.97 - 1.91 * bell(y, -591.0, 25.0))
    dome = bell(z, 664.0, 29.0) * bell(d, 5.0, 17.0)
    p[:, 1] -= anterior * (5.13 * dome + 4.45 * bell(z, 639.0, 27.0) * bell(d, 13.0, 14.0))
    p[:, 1] -= anterior * (3.45 * bell(z, 604.0, 9.0) * bell(d, 0.0, 14.7))
    p[:, 1] += anterior * (3.11 * bell(z - 2.91 * bell(d, 0.0, 8.0), 567.0, 3.18) * bell(d, 0.0, 38.0))
    p[:, 1] -= smooth(-y, 478.0, 551.0) * bell(z, 544.0, 11.0) * bell(d, 5.0, 33.0) * 4.47
    p[:, 0] += np.sign(x) * 1.72 * smooth(-y, 485, 551) * bell(z, 581.0, 26.0) * bell(d, 51.0, 13.0)
    return p * 0.001


q = malar(q)
x, y, z = q.T.copy()
d = abs(x)
q[:, 0] += np.sign(x) * 0.0086 * bell(y, -0.389, 0.077) * bell(z, 0.538, 0.084) * smooth(d, 0.038, 0.096)
q[:, 0] -= np.sign(x) * 0.0031 * bell(y, -0.303, 0.069) * bell(z, 0.466, 0.094) * smooth(d, 0.073, 0.139)
q[:, 1] += 0.0037 * bell(y, -0.333, 0.046) * bell(z, 0.457, 0.074) * smooth(d, 0.048, 0.117)
q[:, 1] += 0.0042 * bell(y, -0.484, 0.05) * bell(z, 0.652, 0.047) * smooth(d, 0.067, 0.098)
q[:, 2] -= 0.0019 * bell(z, 0.545, 0.021) * bell(y, -0.572, 0.039) * smooth(d, 0.061, 0.032)
q[:, 2] -= 0.0023 * bell(z, 0.551, 0.015) * bell(y, -0.605, 0.025) * bell(d, 0.027, 0.021)
q[:, 1] += 0.0027 * bell(z, 0.548, 0.023) * bell(y, -0.605, 0.032) * bell(d, 0.012, 0.024)
q[:, 1] -= 0.0021 * bell(z, 0.616, 0.017) * bell(y, -0.569, 0.037) * bell(d, 0.061, 0.018)
q[:, 0] += np.sign(x) * 0.0021 * bell(z, 0.636, 0.053) * bell(y, -0.541, 0.036) * bell(d, 0.058, 0.028)
q[:, 1] += 0.0022 * bell(z, 0.677, 0.016) * bell(y, -0.582, 0.018) * bell(d, 0.032, 0.018)
q[:, 2] -= 0.0056 * bell(y, -0.499, 0.025) * bell(z, 0.724, 0.051) * bell(d, 0.063, 0.041)
q[:, 0] -= np.sign(x) * 0.0034 * bell(y, -0.431, 0.047) * bell(z, 0.733, 0.025) * bell(d, 0.078, 0.031)


x, y, z = (q * 1000.0).T.copy()
d = abs(x)
mask = smooth(-y, 538.0, 616.0)
pad = bell(d, 32.0, 22.0) * bell(z, 578.0, 24.0)
dent = bell(d, 20.0, 29.0) * bell(z, 566.0, 20.0)
edge = bell(d, 18.0, 27.0) * bell(z, 548.0, 18.0)
q[:, 1] += 0.001 * mask * (14.21 * pad + 5.16 * dent + 5.98 * edge)
q[:, 1] += 0.001 * mask * (2.74 * bell(d, 13.0, 31.0) * bell(z, 600.0, 27.0))
q[:, 1] -= (
    0.001
    * mask
    * (3.16 * bell(d, 5.0, 13.0) * bell(z, 599.0, 14.0) + 0.97 * bell(d, 0.0, 6.0) * bell(z, 576.0, 9.0))
)
q[:, 2] += 0.0006 * mask * bell(d, 16.0, 23.0) * bell(z, 546.0, 18.0)
q[:, 0] -= 0.0024 * np.sign(x) * mask * bell(z, 579.0, 38.0) * bell(d, 42.0, 26.0)
q[:, 1] += 0.0027 * smooth(-y, 529.0, 568.0) * bell(d, 35.0, 17.0) * bell(z, 664.0, 24.0)
q[:, 2] += 0.0033 * smooth(-y, 546.0, 565.0) * bell(d, 51.0, 19.0) * bell(z, 675.0, 18.0)
q[:, 1] += 0.0027 * bell(y, -585.0, 23.0) * bell(d, 7.0, 28.0) * bell(z, 686.0, 23.0)
q[:, 0] += 0.0038 * np.sign(x) * bell(d, 76.0, 37.0) * bell(y, -471.0, 45.0) * bell(z, 683.0, 37.0)
q[:, 1] += 0.0019 * bell(z, 727.0, 38.0) * bell(d, 46.0, 38.0) * bell(y, -530.0, 37.0)

q[:, 1] += 0.0034 * smooth(-y, 558.0, 603.0) * bell(z, 545.0, 16.0) * bell(d, 22.0, 34.0)
q[:, 1] -= 0.0037 * smooth(-y, 538.0, 591.0) * bell(z, 578.0, 15.0) * bell(d, 31.0, 21.0)
q[:, 1] -= 0.0031 * smooth(-y, 532.0, 603.0) * bell(z, 597.0, 11.0) * bell(d, 21.0, 9.0)
q[:, 1] -= 0.0051 * smooth(-y, 518.0, 574.0) * bell(z, 629.0, 22.0) * bell(d, 6.0, 18.0)
q[:, 1] += 0.0022 * smooth(-y, 532.0, 568.0) * bell(z, 671.0, 24.0) * bell(d, 29.0, 26.0)
q[:, 0] -= 0.0036 * np.sign(x) * smooth(-y, 538.0, 584.0) * bell(z, 546.0, 17.0) * bell(d, 41.0, 14.0)

x, y, z = (q * 1000.0).T.copy()
d = abs(x)
facemask = smooth(-y, 439.0, 556.0)
bridge = bell(z, 677.0, 29.0) * bell(d, 0.0, 21.1)
browplane = bell(z, 694.0, 26.0) * bell(d, 34.0, 26.0)
frontal = bell(z, 714.0, 39.0) * bell(d, 17.0, 43.0)
temple = bell(z, 690.0, 30.0) * bell(d, 63.0, 21.0)
stop = bell(z, 644.0, 18.0) * bell(d, 0.0, 16.0)
q[:, 1] -= (
    0.001 * facemask * (11.21 * bridge + 4.91 * browplane + 4.98 * frontal + 0.97 * temple - 1.61 * stop)
)
q[:, 1] += 0.001 * facemask * (2.13 * bell(z, 609.0, 17.0) * bell(d, 0.0, 13.1))
q[:, 1] -= 0.001 * facemask * (4.96 * bell(z, 601.0, 11.0) * bell(d, 22.0, 9.81))
q[:, 1] -= 0.001 * facemask * (4.72 * bell(z, 580.0, 19.0) * bell(d, 34.0, 15.0))
q[:, 1] -= 0.001 * facemask * (3.11 * bell(z, 564.0, 13.0) * bell(d, 25.0, 12.0))
q[:, 1] += 0.001 * facemask * (1.57 * bell(z, 557.0, 7.81) * bell(d, 0.0, 27.0))
q[:, 1] -= 0.001 * facemask * (3.11 * bell(z, 545.0, 9.81) * bell(d, 0.0, 22.0))
q[:, 0] -= 0.001 * np.sign(x) * facemask * bell(d, 41.0, 16.0) * bell(z, 552.0, 18.0) * 4.77
q[:, 2] += (
    0.001
    * bell(d, 0.0, 63.0)
    * bell(z, 534.0, 17.0)
    * (10.35 * bell(y, -552.0, 28.0) + 3.72 * bell(y, -531.0, 27.0) - 1.76 * bell(y, -590.0, 26.0))
)
q[:, 2] -= 0.001 * smooth(-y, 502.0, 588.0) * bell(z, 551.0, 16.0) * bell(d, 22.0, 25.0) * 2.54
q[:, 0] += 0.0051 * np.sign(x) * bell(d, 84.0, 19.0) * bell(y, -533.0, 28.0) * bell(z, 607.0, 49.0)
q[:, 1] += 0.0033 * facemask * bell(d, 86.0, 19.0) * bell(z, 556.0, 19.0)
q[:, 0] -= 0.0011 * np.sign(x) * bell(d, 102.0, 21.0) * bell(y, -542.0, 44.0) * bell(z, 673.0, 42.0)


def snowshoe(p):
    x, y, z = (p * 1000.0).T.copy()
    d = abs(x)
    t = smooth(z, 58.0, 119.0) * smooth(z, 361.0, 243.0)
    f = smooth(-y, 126.0, 215.0)
    u = d - 84.0

    def joint(kind):
        levels = np.asarray([a[:5] for a in areas[kind]])
        return np.interp(z, levels[:, 0], levels[:, 2])

    center = np.where(y < 0, joint(1), joint(2))
    front = bell(z, 153.0, 111.0) * (0.118 + 0.076 * bell(z, 167.0, 61.0))
    hind = 0.141 * bell(z, 120.0, 134.0) + 0.031 * bell(z, 225.0, 44.0)
    factor = (hind * (1.0 - f) + front * f) * t
    x += np.sign(x) * factor * u
    y += (y - center) * factor * 0.87
    toe = np.where(y < 0, -300.0, 314.0) - y
    top = smooth(z, 6.0, 37.0) * smooth(z, 93.0, 63.0)
    z += top * (5.31 * bell(toe, 53.0, 41.0) + 1.66 * bell(toe, 14.0, 47.0)) * bell(u, 1.0, 51.0)
    z += (
        smooth(z, 68.0, 37.0)
        * smooth(toe, 82.0, 103.0)
        * (4.16 * bell(z, 16.0, 11.0) + 1.5 * bell(z, 7.0, 5.0))
    )
    y += smooth(toe, 66.0, 98.0) * (
        4.22 * bell(z, 8.0, 11.0) + 1.81 * bell(z, 17.0, 12.0) - 1.172 * bell(z, 28.0, 11.0)
    )
    z += bell(z, 29.0, 18.0) * smooth(toe, 91.0, 101.0) * 1.76
    y += smooth(abs(u), 24.0, 45.0) * smooth(toe, 46.0, 88.0) * 2.51 * smooth(z, 65.0, 28.0)
    x -= np.sign(x) * 0.036 * u * smooth(toe, 19.0, 67.0) * smooth(z, 83.0, 47.0)
    front = bell(z, 190.0, 123.0) * bell(y, -272.0, 68.0)
    wrist = bell(z, 114.0, 32.0) * bell(y, -283.0, 42.0)
    y -= 5.17 * front - 3.02 * wrist
    ankle = bell(z, 137.0, 64.0) * bell(y, 299.0, 22.0)
    y -= 3.39 * ankle
    core = bell(z, 625.0, 125.0) * bell(y, 203.0, 124.0)
    z += smooth(d, 145.0, 26.0) * core * 6.27
    skirt = bell(y, 21.0, 138.0) * bell(z, 378.0, 63.0)
    x += np.sign(x) * 3.78 * skirt * smooth(d, 16, 89)
    z -= skirt * 3.11
    slot = bell(u + 0.89, 0.0, 4.82) + bell(abs(u), 26.3, 5.0)
    crest = bell(abs(u), 12.4, 8.2) + 0.66 * bell(abs(u), 38.0, 9.9)
    z += (
        smooth(z, 18.0, 49.0)
        * smooth(z, 88.0, 64.0)
        * smooth(toe, 22.0, 74.0)
        * (3.31 * crest - 3.63 * slot)
    )
    y += smooth(toe, 41.0, 87.0) * smooth(z, 63.0, 31.0) * smooth(z, 9.0, 26.0) * (2.78 * slot - 1.1 * crest)
    y += smooth(z, 21.0, 6.0) * smooth(toe, 65.0, 98.0) * 2.56
    z += bell(z, 54.0, 28.0) * bell(toe, 35.0, 43.0) * bell(u, 0.0, 33.0) * 1.87
    front = smooth(-y, 522.0, 593.0)
    chin = bell(z, 538.0, 16.0) * bell(d, 0.0, 36.0) * front
    pad = bell(z, 578.0, 15.0) * bell(d, 32.0, 18.0) * front
    y += 2.14 * chin - 4.82 * pad - 1.21 * bell(z, 595.0, 12.0) * bell(d, 12.0, 11.0) * front
    x += np.sign(x) * 3.46 * pad
    z += 4.16 * chin + 0.831 * pad
    return np.column_stack([x, y, z]) * 0.001


q = snowshoe(q)


def digital_arch(p):
    x, y, z = p.T.copy()
    u, advance, palm, digits, pad, weight = mittens(p)
    tuft = smooth(z, 122.0, 78.0) * smooth(z, 3.0, 18.0)
    heel = bell(advance, -19.0, 25.0)
    arch = smooth(advance, 5.0, 40.0) * smooth(advance, 103.0, 64.0) * smooth(z, 23.0, 66.0)
    n = u - 0.593 + 0.011 * (advance - 68.0) + 0.022 * (z - 41.0)
    seam = bell(n, 0.0, 3.45) + 0.95 * bell(abs(n), 25.3, 3.35)
    cap = bell(abs(n), 12.3, 8.3) + 0.74 * bell(abs(n), 35.0, 8.39)
    mantle = 1.163 * cap - 1.893 * seam
    x -= np.sign(x) * tuft * 0.064 * u * smooth(advance, -17.0, 22.0)
    y -= tuft * bell(advance, 84.0, 29.0) * bell(z, 33.0, 21.0) * (2.29 + 2.09 * cap - 1.73 * seam)
    y += tuft * bell(advance, 96.0, 23.0) * (2.97 * smooth(abs(u), 21.0, 40.0) + 3.01 * bell(z, 6.0, 13.0))
    y -= 3.16 * tuft * heel * bell(z, 39.0, 24.0)
    a = 1.0 + 0.291 * smooth(y, 71.0, 210.0)
    z += tuft * arch * a * (-6.96 - 1.9 * bell(advance, 57.0, 21.0) + mantle * 1.14)
    z += tuft * bell(advance, 94.0, 18.0) * bell(z, 51.0, 18.0) * (2.16 + 0.61 * mantle)
    z -= tuft * heel * bell(z, 14.0, 19.0) * 1.27
    return np.column_stack((x, y, z))


q = digital_arch(q * 1000.0) * 0.001


def craniofacial(p):
    x, y, z = p.T.copy()
    d = abs(x)
    muzzle = smooth(-y, 538, 594)
    cheeks = smooth(-y, 503.0, 558.0)
    chin = bell(y, -574.0, 56.0) * smooth(z, 565.0, 538.0) * bell(d, 2.0, 46.0)
    z -= 6.91 * chin + 2.65 * bell(y, -612.0, 29.0) * bell(z, 552.0, 9.0)
    z += 3.34 * bell(y, -509.0, 42.0) * smooth(z, 572.0, 502.0) * bell(d, 13.0, 61.0)
    y -= muzzle * (
        6.56 * bell(z, 554.0, 13.8) * bell(d, 17.0, 26.0) + 3.69 * bell(z, 562.0, 7.12) * bell(d, 29.0, 22.0)
    )
    y -= 3.77 * chin
    y -= 3.78 * muzzle * bell(d, 0.0, 19.0) * bell(z, 570.0, 3.37)
    y += (
        4.85
        * muzzle
        * bell(z - 3.1 * bell(d, 0, 5.7) - 5.41 * (np.minimum(d, 63) / 48.0) ** 2.55, 563.3, 2.95)
        * bell(d, 17.0, 35.0)
    )
    under = bell(z, 580.0, 16.0) * bell(d, 34.0, 18.0)
    y += muzzle * (11.89 * under + 3.55 * bell(z, 592.0, 9.5) * bell(d, 29.0, 16.0))
    x -= np.sign(x) * muzzle * (3.86 * under + 1.466 * bell(z, 579.0, 12.0) * bell(d, 41.0, 11.0))
    bridge = bell(d, 1.0, 19.2) * bell(z, 619.0, 32.0) + 0.74 * bell(d, 11.0, 12.0) * bell(z, 622.0, 26.0)
    y -= muzzle * 4.39 * bridge
    y -= muzzle * bell(d, 2.0, 14.0) * (2.88 * bell(z, 602.0, 12.0) + 1.11 * bell(z, 640.0, 11.0))
    y += muzzle * bell(d, 16.0, 6.0) * bell(z, 593.0, 7.0) * 2.09
    y += muzzle * bell(d, 0.0, 2.51) * bell(z, 575.0, 6.98) * 1.39
    orbit = bell(d, 46.0, 23.0) * bell(z - 0.189 * (d - 46.0), 656.0, 16.0)
    y += cheeks * (1.98 * orbit + 1.41 * bell(d, 28.0, 8.19) * bell(z, 651.0, 18.0))
    y -= cheeks * (
        3.74 * bell(d, 44.0, 22.0) * bell(z - 0.11 * (d - 44.0), 671.0, 9.74)
        + 2.19 * bell(d, 61.0, 22.0) * bell(z, 645.0, 10.0)
    )
    y -= cheeks * (
        3.82 * bell(z, 613.0, 22.0) * bell(d, 64.0, 21.0) + 2.31 * bell(z, 613.0, 13.0) * bell(d, 34.0, 11.0)
    )
    y += cheeks * 1.56 * bell(z + 0.31 * (d - 46.0), 633.0, 5.21) * bell(d, 56.0, 20.0)
    x += np.sign(x) * 3.46 * bell(z, 608.0, 36.0) * bell(y, -494.0, 51.0) * smooth(d, 70.0, 103.0)
    lip = bell(d, 12.0, 32.0) * bell(z, 556.0, 16.0)
    lower = bell(d, 0.0, 41.0) * bell(z, 544.0, 22.0)
    y += muzzle * (6.216 * lip + 8.36 * lower)
    y -= muzzle * bell(z, 576.0, 14.0) * (2.69 * bell(d, 5.0, 11.0) + 4.92 * bell(d, 26.0, 15.0))
    y += muzzle * bell(d, 4.0, 16.0) * bell(z, 594.0, 9.71) * 1.74
    y -= muzzle * bell(d, 21.0, 11.3) * bell(z, 599.0, 12.71) * 4.43
    y += muzzle * bell(d, 2.0, 14.4) * bell(z, 626.0, 21.2) * 6.84
    y += muzzle * bell(d, 21.0, 15.2) * bell(z, 625.0, 20.3) * 2.98
    z += muzzle * bell(z, 541.0, 19.0) * bell(d, 1.0, 33.0) * 2.86
    z -= cheeks * bell(z, 561.0, 22.0) * bell(d, 51.0, 27.0) * 2.99
    y -= cheeks * bell(d, 5.0, 29.0) * (2.092 * bell(z, 674.0, 19.0) + 5.68 * bell(z, 665.0, 11.4))
    y -= cheeks * bell(d, 52.0, 24.0) * bell(z - 0.173 * (d - 44.0), 673.0, 13.5) * 4.82
    y += cheeks * bell(d, 48.0, 18.0) * bell(z - 0.231 * (d - 44.0), 655.0, 10.5) * 1.88
    x += np.sign(x) * 2.11 * smooth(d, 58.0, 83.0) * bell(z, 632.0, 32.0) * bell(y, -529.0, 30.0)
    x -= np.sign(x) * 3.43 * smooth(d, 54.0, 87.0) * bell(z, 598.0, 39.0) * bell(y, -511.0, 49.0)
    y -= cheeks * bell(z, 616.0, 26.0) * bell(d, 47.0, 22.0) * 4.52
    y -= cheeks * bell(z, 588.0, 18.0) * bell(d, 50.0, 16.0) * 5.12
    d = abs(x)
    chin = smooth(-y, 548.0, 593.0) * smooth(z, 558.0, 538.0)
    z += 2.6 * chin
    y += 3.41 * chin
    z -= 3.14 * cheeks * bell(d, 42.0, 22.0) * bell(z, 568.0, 23.0)
    z -= 3.32 * cheeks * bell(z, 617.0, 39.0) * bell(d, 86.0, 23.0)
    x += (
        np.sign(x)
        * muzzle
        * bell(d, 35.0, 21.0)
        * (2.79 * bell(z, 578.0, 11.0) + 2.08 * bell(z, 561.0, 17.0))
    )
    y -= muzzle * (
        4.63 * bell(d, 27.0, 19.0) * bell(z, 576.0, 11.0) + 2.04 * bell(d, 13.0, 10.0) * bell(z, 581.0, 8.3)
    )
    y += muzzle * bell(d, 20.0, 18.0) * bell(z, 565.0, 3.21) * 1.89
    y -= muzzle * bell(d, 1.0, 22.0) * bell(z, 563.0, 6.27) * 1.74
    y -= muzzle * bell(d, 17.0, 15.7) * bell(z, 601.0, 17.0) * 1.47
    y -= muzzle * bell(d, 11.0, 21.0) * bell(z, 642.0, 12.1) * 2.68
    y += muzzle * bell(d, 27.0, 15.0) * bell(z, 617.0, 16.3) * 2.08
    y -= cheeks * bell(d, 44.0, 11.0) * bell(z - 0.23 * (d - 43.0), 642.0, 10.1) * 1.83
    y -= cheeks * bell(d, 54.0, 13.0) * bell(z, 657.0, 9.27) * 1.32
    y += cheeks * bell(d, 41.0, 23.0) * bell(z - 0.114 * (d - 43.0), 666.0, 8.19) * 1.54
    y -= cheeks * bell(d, 66.0, 11.0) * bell(z, 651.0, 12.0) * 2.79
    y -= cheeks * bell(d, 69.0, 24.0) * bell(z, 616.0, 22.0) * 2.41
    x += np.sign(x) * 3.12 * bell(d, 92.0, 29.0) * bell(y, -483.0, 54.0) * bell(z, 582.0, 51.0)
    z -= 4.19 * bell(d, 78.0, 29.0) * bell(y, -462.0, 48.0) * bell(z, 559.0, 28.0)
    x -= np.sign(x) * 1.98 * bell(d, 81.0, 26.0) * bell(y, -482.0, 57.0) * bell(z, 667.0, 36.0)
    return np.column_stack([x, y, z])


q = craniofacial(q * 1000.0) * 0.001

setco(m, q)
P = coords(m)
color(m, np.full_like(P, 0.72))


def flesh(p):
    x, y, z = (p * 1000).T
    d = np.abs(x)
    Y = -y
    W = {}
    tail = part == 3
    along = y - 0.78 * (z - 462)
    mid = smooth(along, 346, 488)
    end = smooth(along, 446, 579)
    W.update(tail_base=tail * (1 - mid), tail_mid=tail * mid * (1 - end), tail_tip=tail * end)
    a = np.where(y < 0, -y, y)
    fore = y < 0
    upmask = smooth(d, 28, np.where(fore, 113, 118)) * smooth(z, 666, 475)
    u = np.where(fore, (y + 251 - 0.32 * (z - 390)) / 155, (y - 255 - 0.09 * (z - 410)) / 157)
    u = np.where(fore, u + 0.23 * bell(z, 468, 83), u)
    taper = 1.0 / (1.0 + u**4)
    taper *= smooth(abs(y), 45, 137) * smooth(y, -475, -365)
    crown = upmask * taper * np.where(fore, 0.793, 0.601)
    mount = smooth(z, np.where(fore, 308, 353), np.where(fore, 434, 491))
    limb = gate * (1.0 - mount) + mount * crown
    limb *= part == 0
    core = (part == 0) * (1.0 - limb)
    up = smooth(z, 517, 668)
    low = smooth(z, 520, 365)
    U = Y + 0.11 * (z - 571)
    head = smooth(U, 359, 458) * smooth(z, 391, 535)
    neck = smooth(Y + 0.1 * (z - 600), 178, 345)
    spare = core * (1 - head)
    cen = spare * (1 - neck)
    coat = spare * neck
    hip = smooth(y, 22, 293)
    chest = smooth(Y, -25, 211)
    W.update(
        head=core * head,
        mane=coat * up,
        bib=coat * low,
        scruff=coat * (1.0 - up - low),
        ribcage=cen * chest,
        croup=cen * hip,
        abdomen=cen * (1 - hip - chest),
    )

    def bands(t, names, levels, mask):
        carry = mask
        for key, border in zip(names, levels):
            frac = smooth(t, *border)
            W[key] = carry * frac
            carry = carry * (1 - frac)
        W[names[-1]] = carry

    for sign, s in [(1, "_L"), (-1, "_R")]:
        f = limb * (y < 0) * (sign * x > 0)
        h = limb * (y >= 0) * (sign * x > 0)
        tf = (
            z
            + 0.31 * (y + 300) * smooth(z, 116, 47)
            - 0.18 * (y + 237) * bell(z, 327, 98)
            - 0.29 * (y + 267) * bell(z, 499, 85)
        )
        th = (
            z
            + 0.3 * (y - 314) * smooth(z, 109, 54)
            - 0.39 * (y - 318) * bell(z, 189, 47)
            + 0.26 * (y - 203) * bell(z, 366, 66)
        )
        bands(
            tf,
            [
                k + s
                for k in [
                    "shoulder",
                    "scapula",
                    "deltoid",
                    "humerus",
                    "elbow",
                    "radius",
                    "wrist",
                    "carpus",
                    "dewclaw",
                    "forepaw",
                ]
            ],
            [
                (504, 653),
                (436, 584),
                (377, 489),
                (314, 438),
                (251, 342),
                (113, 177),
                (80, 122),
                (42, 86),
                (15, 53),
            ],
            f,
        )
        bands(
            th,
            [k + s for k in ["thigh", "femur", "knee", "tibia", "heel", "hock", "instep", "hindpaw"]],
            [(398, 578), (344, 467), (291, 387), (179, 263), (137, 211), (47, 101), (17, 52)],
            h,
        )
        for paw, toe, position in [("forepaw", "front_toes", -300), ("hindpaw", "hind_toes", 314)]:
            t = smooth(y - 0.13 * (z - 30) - position, -13, -72)
            W[toe + s] = W[paw + s] * t
            W[paw + s] *= 1.0 - t
    wing = (
        smooth(d, 49, 119)
        * smooth(z, 265, 411)
        * smooth(z, 639, 493)
        * bell(y + 224 - 0.20 * (z - 434), 0, 133) ** 0.64
        * smooth(-y, 42, 142)
    )
    lat = smooth(y, -288, -98)
    rear = smooth(d, 52, 139) * smooth(z, 311, 471) * smooth(z, 648, 511) * smooth(y, 69, 194)
    biceps = smooth(y, 287, 411)
    for name in W:
        W[name] *= 1 - np.clip(wing * 0.82 + rear * 0.641, 0, 1)
    for sign, s in [(1, "_L"), (-1, "_R")]:
        W["triceps" + s] = (sign * x > 0) * 0.78 * wing * (1.0 - lat)
        W["latissimus" + s] = (sign * x > 0) * 0.78 * wing * lat
        W["haunch" + s] = (sign * x > 0) * 0.534 * rear * (1.0 - biceps)
        W["breeches" + s] = (sign * x > 0) * 0.529 * rear * biceps
    throat = bell(Y, 477.0, 57.0) * smooth(z, 588.0, 517.0) * smooth(d, 96.0, 31.0)
    sag = bell(Y, 443.0, 57.0) * smooth(z, 558.0, 483.0) * smooth(d, 91.0, 48.0)
    W["throat"] = W["head"] * throat
    W["head"] -= W["throat"]
    W["dewlap"] = W["scruff"] * sag
    W["scruff"] -= W["dewlap"]
    shell = smooth(Y, 515.0, 579.0) * smooth(z, 493.0, 552.0) * (part == 0)
    for layer in W:
        W[layer] *= 1.0 - shell
    W["head"] += shell
    top = bell(y + 194.0 - 0.17 * (z - 639.0), 0.0, 103.0) * smooth(z, 481.0, 649.0)
    rib = W["ribcage"].copy()
    for sign, s in [(1, "_L"), (-1, "_R")]:
        weight = top * bell(sign * x, 49.0, 48.6) * smooth(sign * x, -29.0, 26.0)
        W["crest" + s] = rib * weight
        W["ribcage"] -= W["crest" + s]
    x = np.stack(list(W.values()), axis=-1).astype(np.float32)
    return list(W), x


def palette(w):
    q = np.argpartition(-w, 6, axis=1)[:, :7]
    a = np.maximum(0.0, np.take_along_axis(w, q, axis=1) - 0.002)
    a /= np.maximum(1.0e-8, a.sum(axis=1, keepdims=True))
    u = np.rint(a * 1023).astype(np.int16)
    u[np.arange(len(u)), u.argmax(1)] += 1023 - u.sum(1)
    if np.any(u.max(1) > 1023):
        raise ValueError("Missing skin weight")
    return q.astype(np.uint8), u.astype(np.float32) / 1023.0


def stable(cs, q, w):
    v = np.zeros((len(w), len(cs)), np.uint16)
    np.put_along_axis(v, q, np.rint(1023 * w).astype(np.uint16), axis=1)
    return {
        key: {k / 1023: np.flatnonzero(v[:, i] == k).tolist() for k in np.unique(v[:, i]) if k > 0}
        for i, key in enumerate(cs)
    }


def diffuse(field, gain, n):
    t = field.copy()
    for j in range(t.shape[1]):
        val = t[:, j].copy().astype(np.float64)
        r = np.flatnonzero((val[row] != 0) | (val[col] != 0))
        adj = row[r]
        neighbor = col[r]
        for _ in range(n):
            av = np.bincount(adj, weights=val[neighbor], minlength=len(field)) / cnt[:, 0]
            val += gain * (av - val)
        t[:, j] = val
    return t


def arch_weights(points, names, w):
    x, y, z = points.T
    u = abs(x) - 84.0
    f = np.where(y < 0.0, -300.0 - y, 314.0 - y)
    top = smooth(z, 136.0, 63.0)
    under = smooth(z - 0.396 * f, 74.0, 11.0) * smooth(f, -42.0, 11.0)
    arch = top * smooth(f - 0.205 * (z - 63.0), -5.0, 74.0)
    grip = 1.0 - (1.0 - 0.491 * under) * (1.0 - 0.902 * arch)
    grip *= smooth(z, 146.0, 58.0) * smooth(abs(y), 113.0, 212.0)
    forward = smooth(f + 0.14 * (z - 47.0) - 0.059 * abs(u), 18.0, 75.0)
    w *= 1.0 - grip[:, None]
    for tag, sole, toes in [(y < 0, "forepaw", "front_toes"), (y >= 0, "hindpaw", "hind_toes")]:
        for suffix, side in [("_L", x > 0), ("_R", x <= 0)]:
            wt = grip * tag * side
            w[:, names.index(sole + suffix)] += wt * (1.0 - forward)
            w[:, names.index(toes + suffix)] += wt * forward
    return w


keys4, W = flesh(P)
gain = 0.84 - 0.55 * smooth(P[:, 2], 0.205, 0.092)
W = arch_weights(P * 1000.0, keys4, diffuse(W, gain, 56))
I, J = palette(W)

import bmesh


def assign_weights(obj, keys4, index, factors):
    obj.vertex_groups.clear()
    for name in keys4:
        obj.vertex_groups.new(name=name)
    bm = bmesh.new()
    bm.from_mesh(obj.data)
    slot = bm.verts.layers.deform.verify()
    for vert, ii, values in zip(bm.verts, index.tolist(), factors.tolist()):
        record = vert[slot]
        for i, value in zip(ii, values):
            if value > 0.0:
                record[i] = value
    bm.to_mesh(obj.data)
    bm.free()
    obj.data.update()


assign_weights(cat, keys4, I, J)
attr(cat.data, "Part", "FLOAT", part)
arm.show_viewport = True
remedial = cat.vertex_groups.new(name="Slide")
w = np.rint(52 * smooth(P[:, 2], 0.160, 0.297) * smooth(P[:, 1], -0.547, -0.438)).astype(int)
for h in np.unique(w):
    if h > 0:
        remedial.add(np.flatnonzero(w == h).tolist(), h / 64, "REPLACE")
modifier = cat.modifiers.new("Skin glide", "SMOOTH")
modifier.vertex_group = remedial.name
modifier.factor = 1.0
modifier.iterations = 12
for ob in C.selected_objects:
    ob.select_set(False)
rig.select_set(True)
C.view_layer.objects.active = rig
C.view_layer.update()
for key in ("Guard hairs", "Winter undercoat"):
    bpy.data.objects[key].hide_viewport = True
    bpy.data.objects[key].hide_render = True
