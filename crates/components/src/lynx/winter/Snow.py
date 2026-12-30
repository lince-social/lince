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
    hue.inputs[1].default_value = (0.318, 0.404, 0.697, 1.0)
    hue.inputs[2].default_value = (0.861, 0.892, 0.981, 1.0)
    tree.links.new(value, hue.inputs[0])
    occlusion = tree.nodes.new("ShaderNodeAmbientOcclusion")
    occlusion.location = (-524, 23)
    occlusion.inputs["Distance"].default_value = 0.126
    occlusion.samples = 4
    shadow = tree.nodes.new("ShaderNodeMixRGB")
    shadow.location = (-232, -4)
    shadow.inputs[1].default_value = (0.101, 0.153, 0.238, 1.0)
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
        self.line = [0.551, 0.523, 0.715, 0.617, 0.566, 0.696][number - 1] if number else 0.567
        self.winter_bank = self.width > 1.0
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
            np.linspace(-3.25, -1.21, 53, endpoint=False),
            np.linspace(-1.21, 1.09, 442, endpoint=False),
            np.linspace(1.09, 5.08, 95),
        ]
        i, j = np.meshgrid(u, v)
        x = self.cx + r.x * i + a.x * j
        y = self.cy + r.y * i + a.y * j
        h = 0.009 + np.zeros_like(x)
        texture = np.zeros_like(x)
        for k, (size, strength) in enumerate(
            [
                (0.511, 0.026),
                (0.169, 0.019),
                (0.078, 0.0076),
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
        h += texture * (0.284 + 0.716 * near)
        h += 0.058 * remap(j, 0.79, 2.72)
        h += 0.024 * remap(abs(i), 0.62, 1.08)
        for mid, axis, radii, z in self.foots:
            ls = (x - mid[0]) * axis[0, 0] + (y - mid[1]) * axis[1, 0]
            lg = (x - mid[0]) * axis[0, 1] + (y - mid[1]) * axis[1, 1]
            d = np.sqrt((ls / radii[0]) ** 2 + (lg / radii[1]) ** 2) + 0.077 * drift(x, y, 0.022, 331)
            gain = remap(z, 0.033, 0.011)
            h += (0.00492 - h) * remap(d, 1.68, 0.41) * gain
            h -= 0.016 * np.exp(-d * d * 1.83) * gain
            h += 0.009 * np.exp(-(((d - 1.14) / 0.221) ** 2)) * gain
        h += 0.017 * drift(x, y, 0.118, 13) * remap(j, 0.58, 2.12)
        if self.winter_bank:
            p = self.point(0.5 * self.w, self.h * self.line)
            slope = (p.z - self.pos.z) / (p - self.pos).dot(a)
            b = (p - self.origin).dot(a)
            line = p.z + slope * (j - b)
            blur = remap(j, 0.35, 0.78)
            hill = 0.04 * drift(x, y, 0.296, 46) + 0.018 * drift(x, y, 0.11, 15)
            bank = np.maximum(0.659, min(2.68, b + 0.05))
            rise = remap(j, 0.395, bank)
            cap = remap(j, bank + 0.72, bank)
            wanted = np.minimum(0.322, line) + 0.36 * hill
            if b < 1.18:
                h += np.minimum(0.0, wanted - h) * blur
            else:
                h += np.minimum(0.0, wanted - h) * remap(j, bank - 0.45, bank + 0.16)
            h += np.maximum(0.0, wanted - h) * rise * cap
            h -= 0.335 * remap(j, bank + 0.04, bank + 1.17)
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
        boost.inputs["Scale"].default_value = 1.626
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
        world.inputs[0].default_value = (0.747, 0.776, 0.946, 1.0)
        world.inputs["Strength"].default_value = 0.339
        self.cam.data.dof.use_dof = True
        self.cam.data.dof.aperture_fstop = 55.0 if self.width > 1.1 else 88.0
        self.cam.data.dof.focus_distance = self.focus - (0.205 if self.index == 1 else 0.0)
        self.cam.data.dof.aperture_blades = 9
        center = Vector((0.0, -0.061, 0.467))
        for k, xyz, power, width, col in [
            ("Key", (-1.91, -1.11, 2.56), 99.0, 1.52, (1.0, 0.908, 0.781)),
            ("Sky", (2.43, -0.12, 2.27), 48.0, 2.32, (0.81, 0.849, 1.0)),
            ("Rim", (0.34, 2.43, 1.95), 86.0, 1.614, (1.0, 0.938, 0.901)),
        ]:
            a, b, c = xyz
            pos = self.right * a + self.along * b + Vector((0, 0, c))
            lamp = D.objects[k]
            lamp.data.size = width
            lamp.data.energy = power
            lamp.data.color = col
            aim(lamp, pos, center)
        D.objects["Bounce"].data.energy = 9.0

    def build(self):
        self.daylight()
        self.treeline()
        self.terrain()
        C.view_layer.update()


def snowday(number, name):
    Winter(number, name).build()
