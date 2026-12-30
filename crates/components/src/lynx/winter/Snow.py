from math import pi, sin, cos, sqrt


def remap(x, a, b):
    u = np.clip((x - a) / (b - a), 0.0, 1.0)
    return u * u * (3.0 - 2.0 * u)


def drift(x, y, size, seed):
    u = x / size
    v = (y + 0.124 * x) / (0.827 * size)
    a = np.floor(u).astype(np.int32)
    b = np.floor(v).astype(np.int32)
    w = remap(u - a, 0, 1)
    h = remap(v - b, 0, 1)
    sample = np.random.default_rng(seed).standard_normal((97, 107), np.float32)

    def val(x, y):
        return sample[(a + x) % 97, (b + y) % 107]

    return (1.0 - h) * (val(0, 0) * (1 - w) + val(1, 0) * w) + h * (val(0, 1) * (1 - w) + val(1, 1) * w)


def plain(name, col, roughness=0.81):
    material = D.materials.get(name) or D.materials.new(name)
    material.use_nodes = True
    tree = material.node_tree
    tree.nodes.clear()
    bs = tree.nodes.new("ShaderNodeBsdfPrincipled")
    bs.inputs["Base Color"].default_value = (*col, 1.0)
    bs.inputs["Roughness"].default_value = roughness
    bs.inputs["Specular IOR Level"].default_value = 0.192
    end = tree.nodes.new("ShaderNodeOutputMaterial")
    end.location = (355, 0)
    tree.links.new(bs.outputs[0], end.inputs[0])
    return material, tree, bs


def winter_white():
    mat, tree, bs = plain("Powder", (0.791, 0.859, 0.973), 0.811)
    bs.inputs["Specular IOR Level"].default_value = 0.263
    uv = tree.nodes.new("ShaderNodeTexCoord")
    uv.location = (-1113, 105)

    def snow_noise(x, level, scale, detail, rough):
        source = tree.nodes.new("ShaderNodeTexNoise")
        source.location = (x, level)
        source.inputs["Scale"].default_value = scale
        source.inputs["Detail"].default_value = detail
        source.inputs["Roughness"].default_value = rough
        tree.links.new(uv.outputs["Object"], source.inputs["Vector"])
        return source.outputs[0]

    value = snow_noise(-843, 278, 97.0, 4.6, 0.731)
    ice = snow_noise(-843, -193, 531.0, 2.7, 0.672)
    hue = tree.nodes.new("ShaderNodeMixRGB")
    hue.location = (-271, 302)
    hue.inputs[1].default_value = (0.301, 0.382, 0.61, 1.0)
    hue.inputs[2].default_value = (0.917, 0.953, 0.998, 1.0)
    tree.links.new(value, hue.inputs[0])
    occlusion = tree.nodes.new("ShaderNodeAmbientOcclusion")
    occlusion.location = (-524, 23)
    occlusion.inputs["Distance"].default_value = 0.126
    occlusion.samples = 4
    shadow = tree.nodes.new("ShaderNodeMixRGB")
    shadow.location = (-232, -4)
    shadow.inputs[1].default_value = (0.222, 0.244, 0.373, 1.0)
    tree.links.new(occlusion.outputs["AO"], shadow.inputs[0])
    tree.links.new(hue.outputs[0], shadow.inputs[2])
    tree.links.new(shadow.outputs[0], bs.inputs["Base Color"])
    prev = None
    for j, (src, distance, gain) in enumerate([(value, 0.00261, 0.692), (ice, 0.000889, 0.573)]):
        bump = tree.nodes.new("ShaderNodeBump")
        bump.location = (-514 + 224 * j, -184)
        bump.inputs["Distance"].default_value = distance
        bump.inputs["Strength"].default_value = gain
        tree.links.new(src, bump.inputs["Height"])
        if prev:
            tree.links.new(prev, bump.inputs["Normal"])
        prev = bump.outputs[0]
    tree.links.new(prev, bs.inputs["Normal"])
    return mat


def link_mesh(group, tag, p, polys, materials, indices=None):
    m = D.meshes.new(tag)
    m.from_pydata(p, [], polys)
    for mat in materials:
        m.materials.append(mat)
    if indices is not None:
        m.polygons.foreach_set("material_index", np.asarray(indices, np.int32))
    m.polygons.foreach_set("use_smooth", np.ones(len(m.polygons), bool))
    m.update()
    ob = D.objects.new(tag, m)
    group.objects.link(ob)
    return ob


def surface_points():
    cat = D.objects["Body"]

    def read(m):
        xyz = np.empty((len(m.vertices), 3), np.float32)
        m.vertices.foreach_get("co", xyz.ravel())
        return xyz

    raw = read(cat.data)
    actual = cat.evaluated_get(C.evaluated_depsgraph_get())
    p = read(actual.data)
    return raw, p


def prints(raw, p):
    x, y, z = raw.T
    if len(raw) != len(p):
        return []
    footprints = []
    for j in [-1, 1]:
        for k in [-1, 1]:
            zone = (x * j > 0.012) & (y * k > 0.064) & (z < 0.067)
            paw = p[zone]
            if len(paw) < 12 or paw[:, 2].min() > 0.039:
                continue
            paw = paw[paw[:, 2] < 0.045]
            if len(paw) < 16:
                continue
            mid = paw[:, :2].mean(0)
            covariance = np.cov(paw[:, :2].T)
            eigen, axis = np.linalg.eigh(covariance)
            radii = np.clip(np.sqrt(eigen) * 1.39 + 0.015, [0.044, 0.055], [0.072, 0.099])
            footprints.append((mid, axis, radii, float(paw[:, 2].min())))
    return footprints


class Sprigs:
    def __init__(self, stage):
        self.stage = stage
        self.r = stage.rng
        self.point = lambda x, y, d: np.asarray(stage.point(float(x), float(y), float(d)))
        self.mm = stage.breadth / stage.w
        self.up = np.array([0.0, 0.0, 1.0])
        self.mats = [stage.snow]
        for name, rgb in [
            ("Twigs", (0.116, 0.067, 0.037)),
            ("Leaves", (0.312, 0.172, 0.076)),
            ("Bark", (0.053, 0.033, 0.021)),
            ("Wood", (0.249, 0.151, 0.084)),
            ("Moss", (0.101, 0.112, 0.051)),
            ("Spruce", (0.037, 0.059, 0.031)),
            ("Shoots", (0.066, 0.081, 0.024)),
            ("Shade", (0.021, 0.029, 0.016)),
            ("Seeds", (0.175, 0.087, 0.034)),
        ]:
            mat, tree, bs = plain(name, rgb, 0.779)
            tex = tree.nodes.new("ShaderNodeTexNoise")
            tex.location = (-758, 43)
            tex.inputs["Scale"].default_value = 268.0
            tex.inputs["Roughness"].default_value = 0.788
            coord = tree.nodes.new("ShaderNodeTexCoord")
            coord.location = (-998, -17)
            tree.links.new(coord.outputs["Object"], tex.inputs["Vector"])
            tone = tree.nodes.new("ShaderNodeMixRGB")
            tone.location = (-333, 124)
            tone.inputs[1].default_value = tuple(np.array(rgb) * 0.26) + (1.0,)
            tone.inputs[2].default_value = tuple(np.array(rgb) * 1.37) + (1.0,)
            tree.links.new(tex.outputs[0], tone.inputs[0])
            tree.links.new(tone.outputs[0], bs.inputs["Base Color"])
            bump = tree.nodes.new("ShaderNodeBump")
            bump.location = (-321, -127)
            bump.inputs["Strength"].default_value = 0.691
            bump.inputs["Distance"].default_value = 0.00267
            tree.links.new(tex.outputs[0], bump.inputs["Height"])
            tree.links.new(bump.outputs["Normal"], bs.inputs["Normal"])
            self.mats.append(mat)
        self.p = []
        self.f = []
        self.keys = []
        self.index = 0

    def add(self, v, f, k):
        v = v.reshape(-1, 3)
        self.p.append(v)
        self.f.append(f + self.index)
        self.keys.append(np.broadcast_to(k, (len(f),)))
        self.index += len(v)

    def tubes(self, paths, radii, key, n=5, ragged=0.0):
        paths = np.asarray(paths)
        b, l = paths.shape[:2]
        t = unit(np.gradient(paths, axis=1))
        ref = np.eye(3)[np.argmin(np.max(abs(t), axis=1), axis=1)][:, None, :]
        side = unit(np.cross(t, ref))
        axis = np.cross(t, side)
        theta = np.arange(n) * 2 * pi / n
        d = side[:, :, None, :] * np.cos(theta)[:, None] + axis[:, :, None, :] * np.sin(theta)[:, None]
        if ragged:
            d *= 1.0 + ragged * self.r.standard_normal((b, l, n, 1))
        q = paths[:, :, None, :] + d * np.broadcast_to(np.asarray(radii), (b, l))[:, :, None, None]
        f = panel(l, n, True)
        self.add(
            q,
            (f[None, :, :] + np.arange(b)[:, None, None] * l * n).reshape(-1, 4),
            np.repeat(np.broadcast_to(key, (b,)), len(f)),
        )

    def wand(self, p, q, radius, material, n=9):
        t = np.linspace(0.0, 1.0, n)
        path = (
            p + (q - p) * t[:, None] + self.r.normal(0.0, radius * 0.369, (n, 3)) * np.sin(pi * t)[:, None]
        )
        self.tubes(path[None, :, :], radius * (1.0 - 0.931 * t), material)
        return path

    def flecks(self, p, span, key=0, k=6, rough=0.176):
        p = np.asarray(p).reshape(-1, 3)
        span = np.broadcast_to(np.asarray(span), p.shape)
        m = k // 2 + 2
        theta = np.arange(k) * 2 * pi / k
        beta = np.linspace(0.002, pi - 0.002, m)[:, None]
        base = pack(np.cos(theta) * np.sin(beta), np.sin(theta) * np.sin(beta), np.cos(beta))
        dispersion = self.r.standard_normal((len(p), m, k, 1))
        directions = base[None, :, :, :] * (1.0 + rough * dispersion)
        points = p[:, None, None, :] + directions * span[:, None, None, :]
        f = panel(m, k, True, True)
        self.add(
            points,
            (f[None, :, :] + np.arange(len(p))[:, None, None] * m * k).reshape(-1, 4),
            np.repeat(np.broadcast_to(key, (len(p),)), len(f)),
        )

    def sprig(self, p, q, width, tips):
        stem = self.wand(p, q, width, 1, tips + 3)
        base = unit(q - p)
        side = unit(np.cross(base, self.up))
        for j in range(1, tips + 2):
            start = stem[j]
            h = 1.0 - j / (tips + 3)
            ext = (
                base * self.r.uniform(0.027, 0.053)
                + side * ((-1) ** j) * self.r.uniform(0.036, 0.133) * (0.45 + h)
                - self.up * self.r.uniform(0.011, 0.069)
            )
            end = start + ext
            if j > tips:
                end = q
            branch = self.wand(start, end, width * 0.452, 1, 13)
            self.sprays(branch, j % 3 != 2)
        self.sprays(stem, True)

    def sprays(self, branch, powder):
        path = unit(branch[-1] - branch[0])
        side = unit(np.cross(self.up, path))
        across = unit(np.cross(path, side))
        count = max(34, int(np.linalg.norm(branch[-1] - branch[0]) * 923))
        t = self.r.uniform(0.0, 0.998, count)
        a = t * (len(branch) - 1)
        k = a.astype(int)
        at = branch[k] + (a - k)[:, None] * (branch[k + 1] - branch[k])
        angle = self.r.uniform(0.0, 2.0 * pi, count)
        fan = np.cos(angle)[:, None] * side + np.sin(angle)[:, None] * across
        length = self.r.uniform(0.012, 0.039, (count, 1)) * (0.645 + 0.49 * np.sin(pi * t))[:, None]
        tips = (fan * 0.741 + path * 0.849 - self.up * 0.316) * length
        tips += self.r.normal(0.0, 0.0024, size=at.shape)
        curves = np.stack([at, at + 0.53 * tips + 0.161 * fan * length, at + tips], 1)
        colors = self.r.choice([6, 7, 8], size=count, p=[0.47, 0.27, 0.26])
        self.tubes(curves, self.r.uniform(0.00061, 0.00126, (count, 1)) * [0.69, 1.0, 0.093], colors, 3)
        if powder:
            n = self.r.integers(5, 17)
            a = np.arange(n)
            foot = branch[
                np.clip(((a / n * 0.64 + 0.19) * (len(branch) - 1)).astype(int), 0, len(branch) - 1)
            ]
            p = foot + self.r.normal(0.0, 0.0033, (n, 3)) + self.up * 0.012
            cloud = self.r.uniform(0.005, 0.015, (n, 1)) * (0.55 + 0.52 * np.sin(pi * a / n))[:, None]
            self.flecks(p, cloud * [1.41, 1.23, 0.651], k=7, rough=0.177)

    def garland(self, x, y, d, extent, tips=8):
        a, b = extent
        p = self.point(x, y, d)
        q = self.point(x + a, y + b, d + self.r.uniform(-0.14, 0.182))
        self.sprig(p, q, 0.00395, tips)

    def twig(self, x, y, h, dx, depth=None):
        r = self.r
        p = np.asarray(self.stage.ground(x, y, -0.006)) if depth is None else self.point(x, y, depth)
        v = Vector(p) - self.stage.origin
        d = v.dot(self.stage.forward)
        q = self.point(x + dx, y - h, d + r.uniform(-0.051, 0.066))
        n = int(np.clip(abs(h) / 18.0, 4, 14))
        branch = self.wand(p, q, max(0.000891, 0.0086 * np.linalg.norm(q - p) ** 0.948), 1, n)
        for j in range(1, n - 1):
            if r.random() < 0.251:
                continue
            end = (
                branch[j]
                + (q - p) * r.uniform(0.039, 0.279)
                + np.asarray(self.stage.right) * (1 if j % 2 else -1) * r.uniform(0.021, 0.053)
            )
            self.wand(branch[j], end, 0.00086, 1, 5)
            self.flecks([end], [0.00142, 0.00155, 0.0035], 9, 4)

    def finish(self):
        if self.index:
            link_mesh(
                self.stage.group,
                "Snow and branches",
                np.concatenate(self.p).tolist(),
                np.concatenate(self.f).tolist(),
                self.mats,
                np.concatenate(self.keys),
            )

    def flurry(self, u, v, d, count, spread, velocity, age, grain):
        r = self.r
        t = r.uniform(0.012, age, (count, 1))
        base = self.point(u, v, d)
        burst = base + r.normal(0.0, 1.0, (count, 3)) * spread
        dx, dy, dz = velocity
        speed = r.normal(0.983, 0.391, (count, 3))
        speed[:, 1] -= 1.0
        speed = speed @ np.array(
            [np.asarray(self.stage.right) * dx, np.asarray(self.stage.along) * dy, self.up * dz]
        )
        snow = burst + speed * t - self.up * 4.905 * t * t
        size = np.clip(r.lognormal(-0.21, 0.591, (count, 1)), 0.161, 3.08) * grain
        self.flecks(snow, size * r.uniform(0.69, 1.34, (count, 3)), k=4, rough=0.223)

    def trunk(self):
        a = self.point(361, 1027, -0.287)
        b = self.point(946, 857, -0.063)
        t = np.linspace(0.0, 1.0, 96)
        path = a + (b - a) * t[:, None]
        path += np.cumsum(self.r.normal(0.0, 0.0021, (len(t), 3)), axis=0)
        path[:, 2] += 0.009 * np.sin(t * 2.94) + 0.011 * np.sin(t * 5.82)
        rad = (0.048 - 0.023 * t + 0.009 * np.sin(t * 2.53)) * (1.0 - 0.81 * remap(t, 0.91, 1.0))
        self.tubes(path[None], rad, 3, 35, 0.135)
        for i in range(46):
            start = self.r.integers(1, 87)
            step = np.arange(start, min(start + self.r.integers(5, 22), 96))
            pos = path[step] - np.asarray(self.stage.along) * rad[step, None] * self.r.uniform(0.49, 0.991)
            pos += self.up * self.r.uniform(-0.016, 0.017)
            self.tubes(
                pos[None],
                rad[step] * self.r.uniform(0.058, 0.243),
                int(self.r.choice([1, 3, 3, 4, 5])),
                6,
                0.276,
            )
        for j, x, y in [(37, 583, 838), (57, 769, 957), (84, 926, 829), (93, 951, 848)]:
            tip = self.point(x, y, -0.215)
            arm = self.wand(path[j], tip, 0.0123, 3)
            self.flecks(arm[:7] + self.up * 0.008, [0.012, 0.009, 0.007], 0)
        flake = path + self.up * (rad[:, None] + 0.006)
        self.flecks(flake, rad[:, None] * [0.832, 1.039, 0.633], 0, 9)
        self.flecks(flake + self.r.normal(0.0, 0.019, flake.shape), rad[:, None] * 0.22, 0, 5)
        self.flurry(59, 552, -0.071, 487, (0.039, 0.027, 0.021), (-0.32, 0.28, -0.339), 0.265, 0.00164)
        self.flurry(88, 821, -0.153, 283, (0.058, 0.012, 0.014), (0.06, 0.58, 1.19), 0.169, 0.00209)

    def cone(self):
        a = self.point(116.0, 789.0, -0.244)
        b = self.point(158.0, 818.0, -0.261)
        t = np.linspace(0.0, 1.0, 63)
        axis = unit(b - a)
        v = unit(np.cross(axis, self.up))
        w = np.cross(axis, v)
        phi = t * 62.0 * 2.4
        radial = np.cos(phi)[:, None] * v + np.sin(phi)[:, None] * w
        width = 0.008 + 0.008 * np.sin(pi * t) ** 0.572
        path = a + (b - a) * t[:, None]
        self.tubes(path[None], 0.68 * width, 3, 13)
        scale = width[:, None] * radial
        rim = path + scale * 0.997 - axis * 0.0092
        self.tubes(
            np.stack(
                [path + 0.485 * scale, path + 0.899 * scale - axis * 0.0038, rim, rim - axis * 0.0017], 1
            ),
            [0.00133, 0.00257, 0.00395, 0.00093],
            self.r.choice([9, 3, 1, 4], len(t)),
            6,
            0.074,
        )
        self.flurry(188.0, 829.0, -0.264, 282, (0.022, 0.017, 0.006), (-1.281, 0.254, 0.945), 0.132, 0.00124)

    def larch(self):
        path = self.wand(self.point(1123.0, -32.0, 0.225), self.point(1581.0, 102.0, 0.278), 0.004, 1, 22)
        for i, j in [(6, 7), (11, 4), (16, 5)]:
            q = path[i]
            end = q - self.up * 0.037 + np.asarray(self.stage.right) * self.r.uniform(-0.053, 0.053)
            self.wand(q, end, 0.00156, 1)
            leaves = end + self.r.normal(0.0, 0.012, (j, 3))
            self.flecks(leaves, [0.009, 0.0031, 0.014], self.r.choice([1, 9, 2], j), 5, 0.18)
        self.flecks(path[4:16] + self.up * 0.004, [0.014, 0.004, 0.004], 0, 6)

    def build(self):
        i = self.stage.index
        if not i:
            return
        branches = {
            1: [(69, 76), (248, 124), (273, 231), (171, 348), (74, 459), (209, 584), (84, 648)],
            2: [(194, 144), (125, 233), (61, 316), (98, 497), (54, 612)],
            3: [(259, 92), (224, 191), (107, 351)],
            4: [(274, 154), (127, 207), (183, 329), (142, 536), (38, 694)],
            5: [(261, 117), (129, 224), (214, 329), (122, 475), (53, 673)],
            6: [
                (168, 97),
                (232, 195),
                (127, 294),
                (24, 411),
                (69, 674),
                (102, 807),
                (188, 946),
                (142, 1134),
            ],
        }
        for j, (x, y) in enumerate(branches[i]):
            depth = (-0.714 if j == 1 else -0.526) if i == 6 else 0.511 + 0.074 * math.sin(j * 2.44)
            self.garland(-55, y - x * 0.52 - 53, depth, (x + 55, x * 0.52 + 53), int(4 + x / 34))
        if i in (1, 5):
            self.larch()
        twigs = {
            1: [
                (47, 955, 91, 64),
                (132, 970, 130, 56),
                (1232, 834, 356, -103),
                (1269, 837, 213, 61),
                (1374, 857, 83, 55),
                (1179, 979, 124, 41),
            ],
            2: [
                (1493, 572, 123, 33),
                (1417, 987, 107, -65),
                (1357, 958, 65, 31),
                (518, 1025, 73, 51),
                (549, 1026, 59, -43),
            ],
            3: [(267, 888, 93, -33), (301, 913, 129, 39), (1184, 977, 58, -42), (1478, 977, 139, -63)],
            4: [
                (102, 1451, 169, -112),
                (107, 1452, 122, 119),
                (47, 1389, 87, 7),
                (883, 1324, 137, 44),
                (942, 1252, 151, -29),
            ],
            5: [(1173, 1016, 83, 88), (1231, 1013, 48, 91), (1511, 821, 144, -36)],
            6: [
                (211, 1421, 194, -21),
                (221, 1410, 92, 102),
                (308, 1415, 115, 66),
                (59, 1529, 196, 76),
                (934, 1491, 103, 41),
            ],
        }
        for x, y, h, dx in twigs[i]:
            self.twig(x, y, h, dx)
        if i == 3:
            self.trunk()
        if i == 5:
            self.cone()
        if i == 6:
            self.flurry(171, 211, -0.684, 328, (0.041, 0.051, 0.05), (-0.154, 0.321, -0.671), 0.242, 0.00181)
            self.flurry(734, 1248, 0.142, 401, (0.062, 0.054, 0.029), (-0.622, 0.287, 1.401), 0.201, 0.00212)
            self.flurry(767, 1251, 0.184, 294, (0.049, 0.039, 0.053), (0.211, 0.26, 0.847), 0.147, 0.00231)
        self.finish()


class Winter:
    def __init__(self, number, name):
        self.rng = np.random.default_rng(17816 + number)
        self.index = number
        self.name = name
        old = D.collections.get("Forest study")
        if old:
            for ob in list(old.objects):
                m = ob.data
                D.objects.remove(ob, do_unlink=True)
                if not m.users:
                    D.meshes.remove(m)
            D.collections.remove(old)
        self.group = D.collections.new("Forest study")
        scene.collection.children.link(self.group)
        ground = D.objects["Ground"]
        ground.hide_render = True
        C.view_layer.update()
        self.cam = cam = scene.camera
        self.pos = cam.matrix_world.translation.copy()
        self.view = cam.matrix_world.to_quaternion()
        self.forward = self.view @ Vector((0, 0, -1))
        self.right = self.view @ Vector((1, 0, 0))
        self.up = self.view @ Vector((0, 1, 0))
        self.focus = (Vector((0, 0, 0.421)) - self.pos).dot(self.forward)
        if not number:
            self.focus = (Vector(framed[name][4]) - self.pos).dot(self.forward)
        self.w, self.h = (1024, 1536) if number in (4, 6) else (1536, 1024)
        if not number:
            self.w, self.h = framed[name][-2:]
        if name.startswith("face_"):
            self.w = self.h = 1024
        self.width = self.focus * cam.data.sensor_width / cam.data.lens
        self.breadth = self.width * self.w / max(self.w, self.h)
        self.height = self.width * self.h / max(self.w, self.h)
        self.origin = (
            self.pos
            + self.forward * self.focus
            + self.width * (cam.data.shift_x * self.right + cam.data.shift_y * self.up)
        )
        self.along = Vector((-self.right.y, self.right.x, 0.0))
        self.cx = self.origin.x
        self.cy = self.origin.y
        self.line = [0.526, 0.467, 0.732, 0.591, 0.539, 0.684][number - 1] if number else 0.567
        self.winter_bank = self.width > 1.0 or name in artwork
        self.snow = winter_white()
        self.raw, self.points = surface_points()
        self.foots = prints(self.raw, self.points)

    def point(self, x, y, d=0.0):
        p = (
            self.origin
            + self.right * ((x / self.w - 0.5) * self.breadth)
            + self.up * ((0.5 - y / self.h) * self.height)
        )
        return p + (p - self.pos) * (d / self.focus)

    def ground(self, u, v, z=0.006):
        p = self.point(u, v)
        return self.pos + (p - self.pos) * ((z - self.pos.z) / (p.z - self.pos.z))

    def terrain(self):
        r = self.right
        a = self.along
        u = np.r_[
            np.linspace(-3.64, -1.43, 35, endpoint=False),
            np.linspace(-1.43, 1.43, 472, endpoint=False),
            np.linspace(1.43, 3.64, 36),
        ]
        v = np.r_[
            np.linspace(-min(6.11, self.focus * 0.826), -1.21, 147, endpoint=False),
            np.linspace(-1.21, 1.09, 442, endpoint=False),
            np.linspace(1.09, 5.08, 95),
        ]
        i, j = np.meshgrid(u, v)
        x = self.cx + r.x * i + a.x * j
        y = self.cy + r.y * i + a.y * j
        h = 0.011 + np.zeros_like(x)
        texture = np.zeros_like(x)
        for k, (size, strength) in enumerate(
            [
                (0.511, 0.022),
                (0.169, 0.016),
                (0.078, 0.0081),
                (0.039, 0.0041),
                (0.017, 0.0022),
                (0.0094, 0.0016),
                (0.0061, 0.0014),
            ]
        ):
            n = drift(x, y, size, k + 718)
            if k < 3:
                texture += strength * n
            else:
                h += strength * n
        near = remap(x * x + 0.84 * y * y, 0.241, 1.15)
        h += texture * (0.354 + 0.639 * near)
        h += 0.041 * remap(j, 0.79, 2.72)
        h += 0.016 * remap(abs(i), 0.69, 1.08)
        h += 0.046 * remap(j, -1.39, -3.31)
        if self.index == 5:
            h *= 0.401 + 0.599 * remap(j, -1.4, -0.314)
            h -= 0.007 * remap(j, -0.31, -0.79)
        for mid, axis, radii, z in self.foots:
            ls = (x - mid[0]) * axis[0, 0] + (y - mid[1]) * axis[1, 0]
            lg = (x - mid[0]) * axis[0, 1] + (y - mid[1]) * axis[1, 1]
            d = np.sqrt((ls / radii[0]) ** 2 + (lg / radii[1]) ** 2) + 0.077 * drift(x, y, 0.022, 331)
            gain = remap(z, 0.033, 0.011)
            h += (0.00492 - h) * remap(d, 1.68, 0.41) * gain
            h -= 0.016 * np.exp(-d * d * 1.83) * gain
            h += 0.0112 * np.exp(-(((d - 1.14) / 0.273) ** 2)) * gain
            h += 0.013 * drift(x, y, 0.014, 262) * np.exp(-(((d - 1.36) / 0.506) ** 2)) * gain
        h += 0.027 * drift(x, y, 0.118, 13) * remap(j, 0.58, 2.12)
        if self.winter_bank:
            p = self.point(0.5 * self.w, self.h * self.line)
            slope = (p.z - self.pos.z) / (p - self.pos).dot(a)
            b = (p - self.origin).dot(a)
            line = p.z + slope * (j - b)
            blur = remap(j, 0.691, 1.05)
            hill = 0.04 * drift(x, y, 0.296, 46) + 0.018 * drift(x, y, 0.11, 15)
            bank = np.maximum(0.659, min(2.68, b + 0.05))
            rise = remap(j, 0.866, bank + 0.591)
            cap = remap(j, bank + 1.31, bank + 0.287)
            wanted = np.minimum(0.348, line) + 0.733 * hill
            if b < 1.18:
                h += np.minimum(0.0, wanted - h) * blur
            else:
                h += np.minimum(0.0, wanted - h) * remap(j, bank - 0.45, bank + 0.16)
            h += np.maximum(0.0, wanted - h) * rise * cap
            h -= 0.294 * remap(j, bank + 0.31, bank + 1.594)
        else:
            h += 0.032 * remap(j, 0.95, 1.65)
        p = pack(x, y, h)
        link_mesh(self.group, "Drifts", p.reshape(-1, 3).tolist(), panel(*i.shape).tolist(), [self.snow])

    def treeline(self):
        mat, g, bs = plain("Spruce grove", (0.05, 0.052, 0.048))
        tex = g.nodes.new("ShaderNodeTexImage")
        tex.location = (-733, 103)
        tex.image = D.images["Winter fleece"]
        tex.interpolation = "Cubic"
        boost = g.nodes.new("ShaderNodeVectorMath")
        boost.operation = "SCALE"
        boost.location = (-334, 75)
        boost.inputs["Scale"].default_value = 2.039
        g.links.new(tex.outputs["Color"], boost.inputs[0])
        g.links.new(boost.outputs[0], bs.inputs["Base Color"])
        bs.inputs["Specular IOR Level"].default_value = 0.0
        bs.inputs["Roughness"].default_value = 1.0
        dist = 3.36
        ratio = self.line + 0.119 if self.winter_bank else 1.04
        yl = self.h * ratio
        ur, ul = self.w * 1.03, -0.03 * self.w
        pts = [
            self.point(ul, yl, dist),
            self.point(ur, yl, dist),
            self.point(ur, -self.h * 0.042, dist),
            self.point(ul, -self.h * 0.042, dist),
        ]
        tree = link_mesh(self.group, "Treeline", pts, [(0, 1, 2, 3)], [mat])
        uv = tree.data.uv_layers.new()
        fraction = min(0.544, (0.977 - 0.696) * self.w * 0.69 / (self.h * (ratio + 0.042)))
        l = 0.443 + 0.44 * (0.544 - fraction)
        r = l + fraction
        if self.index in (1, 3, 5):
            l, r = r, l
        uv.uv.foreach_set(
            "vector", np.asarray([(l, 0.695), (r, 0.695), (r, 0.992), (l, 0.992)], np.float32).ravel()
        )
        tree.visible_shadow = False
        tree.visible_diffuse = False

    def daylight(self):
        world = scene.world.node_tree.nodes["Background"]
        world.inputs[0].default_value = (0.901, 0.905, 0.974, 1.0)
        world.inputs["Strength"].default_value = 0.472
        self.cam.data.dof.use_dof = True
        self.cam.data.dof.aperture_fstop = 72.0 if self.width > 1.1 else 99.0
        self.cam.data.dof.focus_distance = self.focus - (
            0.42 if name.startswith("face_") and self.index == 1 else 0.205 if self.index == 1 else 0.0
        )
        self.cam.data.dof.aperture_blades = 9
        center = Vector((0.0, -0.061, 0.467))
        for k, xyz, power, width, col in [
            ("Key", (-1.96, -1.39, 2.48), 104.0, 1.929, (1.0, 0.902, 0.796)),
            ("Sky", (2.26, -0.97, 1.96), 60.0, 2.69, (0.918, 0.938, 1.0)),
            ("Rim", (0.43, 2.42, 1.92), 77.0, 1.827, (1.0, 0.948, 0.923)),
        ]:
            a, b, c = xyz
            pos = self.right * a + self.along * b + Vector((0, 0, c))
            lamp = D.objects[k]
            lamp.data.size = width
            lamp.data.energy = power
            lamp.data.color = col
            aim(lamp, pos, center)
        bounce = D.objects["Bounce"]
        bounce.data.energy = 15.21
        bounce.data.size = 2.29
        bounce.data.color = (1.0, 0.943, 0.889)
        aim(bounce, center - self.along * 2.42 + Vector((0.0, 0.0, -0.223)), center)

    def build(self):
        self.daylight()
        self.treeline()
        self.terrain()
        if self.name in artwork:
            Sprigs(self).build()
        C.view_layer.update()


def snowday(number, name):
    Winter(number, name).build()
