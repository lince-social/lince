class Graph:
    def __init__(self, tree):
        self.tree = tree
        tree.nodes.clear()

    def node(self, kind, label="", **settings):
        key = kind if "Node" in kind else "GeometryNode" + kind
        n = self.tree.nodes.new(key)
        if label:
            n.name = label
            n.label = label
        for k, v in settings.items():
            setattr(n, k, v)
        return n

    def wire(self, source, socket):
        if isinstance(source, bpy.types.NodeSocket):
            self.tree.links.new(source, socket)
        else:
            socket.default_value = source
        return socket

    def call(self, kind, inputs={}, out=0, label="", **settings):
        n = self.node(kind, label, **settings)
        for key, v in inputs.items():
            if isinstance(key, int):
                pin = n.inputs[key]
            else:
                pin = next(p for p in n.inputs if p.enabled and p.name == key)
            self.wire(v, pin)
        return n.outputs[out]

    def field(self, key, fmt="FLOAT"):
        return self.call("InputNamedAttribute", {"Name": key}, label=key, data_type=fmt)

    def write(self, mesh, key, v, fmt="FLOAT", domain="POINT"):
        return self.call(
            "StoreNamedAttribute",
            {"Geometry": mesh, "Name": key, "Value": v},
            label="Set " + key,
            data_type=fmt,
            domain=domain,
        )

    def math(self, op, a, b=None, c=None, label="", limit=False):
        terms = {i: s for i, s in enumerate([a, b, c]) if s is not None}
        return self.call("ShaderNodeMath", terms, label=label, operation=op, use_clamp=limit)

    def vec(self, op, a, b=None, label=""):
        args = {0: a}
        if b is not None:
            args["Scale" if op == "SCALE" else 1] = b
        return self.call(
            "ShaderNodeVectorMath",
            args,
            "Value" if op in ("DOT_PRODUCT", "LENGTH", "DISTANCE") else "Vector",
            label,
            operation=op,
        )

    def norm(self, a):
        return self.vec("NORMALIZE", a)

    def dot(self, a, b):
        return self.vec("DOT_PRODUCT", a, b)

    def scale(self, a, b):
        return self.vec("SCALE", a, b)

    def cross(self, a, b):
        return self.vec("CROSS_PRODUCT", a, b)

    def add(self, a, b):
        return self.vec("ADD", a, b)

    def minus(self, a, b):
        return self.vec("SUBTRACT", a, b)

    def plus(self, a, b):
        return self.math("ADD", a, b)

    def subtract(self, a, b):
        return self.math("SUBTRACT", a, b)

    def times(self, *args):
        q = args[0]
        for b in args[1:]:
            q = self.math("MULTIPLY", q, b)
        return q

    def lerp(self, lo, hi, t):
        return self.plus(lo, self.times(self.subtract(hi, lo), t))

    def div(self, a, b):
        return self.math("DIVIDE", a, b)

    def xyz(self, v):
        return tuple(self.call("ShaderNodeSeparateXYZ", {0: v}).node.outputs)

    def pack(self, x, y, z):
        return self.call("ShaderNodeCombineXYZ", {0: x, 1: y, 2: z})

    def read(self, key, fmt="Vector"):
        n = self.node("ShaderNodeAttribute", key, attribute_name=key)
        if fmt == "Fac":
            return n.outputs[2]
        return n.outputs[fmt]

    def piece(self, x, a, b, lo=0.0, hi=1.0, label=""):
        return self.call("ShaderNodeMapRange", {0: x, 1: a, 2: b, 3: lo, 4: hi}, label=label, clamp=True)

    def tinted(self, col, new, blend, mode="MIX", label=""):
        return self.call("ShaderNodeMixRGB", {0: blend, 1: col, 2: new}, label=label, blend_type=mode)

    def random(self, id, seed, lo=-1.0, hi=1.0):
        n = self.node("FunctionNodeRandomValue", data_type="FLOAT")
        keep = [p for p in n.inputs if p.enabled]
        for slot, v in zip(keep, [lo, hi, id, seed]):
            self.wire(v, slot)
        return next(p for p in n.outputs if p.enabled)

    def blur(self, v, n=2, fmt="FLOAT"):
        return self.call("BlurAttribute", {"Value": v, "Iterations": n}, data_type=fmt)

    def arrange(self):
        index = {}

        def depth(n):
            if n not in index:
                index[n] = 1 + max([depth(link.from_node) for q in n.inputs for link in q.links] + [-1])
            return index[n]

        stack = {}
        for n in self.tree.nodes:
            level = depth(n)
            offset = stack.get(level, 0)
            n.location = (level * 282, -offset)
            n.width = 213
            height = 142 + 22 * (sum(s.enabled for s in list(n.inputs) + list(n.outputs)))
            if "Bsdf" in n.bl_idname or "Tex" in n.bl_idname:
                height = 765
            if n.bl_idname == "ShaderNodeMixRGB":
                height = 338
            if n.bl_idname == "ShaderNodeValue":
                height = 146
            if n.bl_idname == "ShaderNodeRGB":
                height = 356
            stack[level] = offset + height + 62
        span = max(stack)
        for n in self.tree.nodes:
            n.location.x -= (span - 1) * 141
            n.location.y += 0.5 * stack[depth(n)]


class Geometry(Graph):
    def __init__(self, key, extra=()):
        tree = D.node_groups.new(key, "GeometryNodeTree")
        super().__init__(tree)
        tree.interface.new_socket(name="Geometry", in_out="INPUT", socket_type="NodeSocketGeometry")
        tree.interface.new_socket(name="Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
        for name, f, lo, hi in extra:
            item = tree.interface.new_socket(name=name, in_out="INPUT", socket_type="NodeSocketInt")
            item.default_value = f
            item.min_value = lo
            item.max_value = hi
        self.entry = self.node("NodeGroupInput")
        self.params = self.entry.outputs
        self.input = self.params[0]
        self.pos = self.call("InputPosition")

    def end(self, obj, output):
        terminal = self.node("NodeGroupOutput")
        self.wire(output, terminal.inputs[0])
        self.arrange()
        mod = obj.modifiers.new(self.tree.name, "NODES")
        mod.node_group = self.tree
        return mod

    def obj(self, o):
        return self.call("ObjectInfo", {"Object": o}, "Geometry", o.name, transform_space="RELATIVE")

    def indexed(self, val, idx, fmt="FLOAT_VECTOR"):
        return self.call("FieldAtIndex", {"Value": val, "Index": idx}, data_type=fmt, domain="POINT")

    def sample(self, body, val, idx, fmt="FLOAT_VECTOR"):
        return self.call(
            "SampleIndex", {"Geometry": body, "Value": val, "Index": idx}, data_type=fmt, domain="POINT"
        )

    def choose(self, flag, on, off, fmt="INT"):
        return self.call("Switch", {"Switch": flag, "False": off, "True": on}, input_type=fmt)

    def move(self, mesh, p):
        return self.call("SetPosition", {"Geometry": mesh, "Position": p})

    def ground(self, mesh, clearance=0.00003):
        return self.move(mesh, self.vec("MAXIMUM", self.pos, (-100.0, -100.0, clearance), "Settle contact"))


cat = D.objects["Body"]
guide = D.objects["Guard hairs"]


def strand_frame():
    g = Geometry("Follicle orientation")
    c = coords(cat.data) * 1000

    def sense(point):
        return int(np.argmin(np.sum((c - point) ** 2, axis=1)))

    pelvis = sense([0, 220, 681])
    shoulder = sense([0, -210, 669])
    vertex = g.pos
    hp = g.xyz(g.indexed(vertex, pelvis))[2]
    sp = g.xyz(g.indexed(vertex, shoulder))[2]

    def sense_pad(s, y):
        return g.indexed(vertex, sense([s * 91.0, y, 0.0]))

    def span(y):
        return g.scale(g.add(sense_pad(-1.0, y), sense_pad(1.0, y)), 0.5)

    front = span(-300.0)
    back = span(314.0)
    f = g.subtract(sp, g.xyz(front)[2])
    h = g.subtract(hp, g.xyz(back)[2])
    stride = g.xyz(g.minus(back, front))[1]

    def blend(a, lo, hi, label):
        t = g.piece(a, lo, hi, 0.0, 1.0, label)
        return g.times(t, t, g.subtract(3.0, g.times(2.0, t)))

    def free(t):
        return g.subtract(1.0, t)

    flight = blend(stride, 1.03, 1.401, "Hind extension")
    rise = g.times(
        blend(f, 0.383, 0.113, "Forelimbs raised"), blend(h, 0.337, 0.479, "Hind lift"), free(flight)
    )
    resting = g.times(
        blend(h, 0.488, 0.317, "Hip folded"),
        blend(f, 0.494, 0.314, "Elbows folded"),
        free(flight),
        free(rise),
    )
    seated = g.times(blend(h, 0.515, 0.342, "Haunches down"), blend(f, 0.456, 0.589, "Forelimbs planted"))
    bat = g.times(
        blend(f, 0.656, 0.551, "Withers lowered"),
        free(seated),
        free(flight),
        free(resting),
        free(rise),
        blend(h, 0.423, 0.572, "Hind brace"),
    )
    neutral = free(
        g.math("MINIMUM", 1.0, g.plus(g.plus(resting, seated), g.plus(g.plus(flight, rise), bat)))
    )
    delta = g.scale(g.field("Stride", "FLOAT_VECTOR"), neutral)
    for key, factor in [
        ("Resting", resting),
        ("Seated", seated),
        ("Flight", flight),
        ("Swat", bat),
        ("Rise", rise),
    ]:
        delta = g.add(delta, g.scale(g.field(key, "FLOAT_VECTOR"), factor))
    muscle = g.add(vertex, delta)
    average = g.blur(muscle, 27, "FLOAT_VECTOR")
    relief = g.add(muscle, g.scale(g.minus(average, muscle), g.field("Fascia")))
    cuff, elbow, hind = g.xyz(g.field("Joint volume", "FLOAT_VECTOR"))
    flexion = g.plus(g.plus(g.times(bat, 0.951), g.times(resting, 0.812)), rise)
    width = g.plus(g.times(cuff, g.plus(0.11, flexion)), g.times(elbow, flexion))
    width = g.plus(width, g.times(hind, g.plus(g.times(flight, 0.7), g.times(bat, 0.526))))
    radial = g.blur(g.call("InputNormal"), 23, "FLOAT_VECTOR")
    relaxed = g.add(relief, g.scale(radial, width))

    low = g.piece(hp, 0.532, 0.31, 0.0, 1.0, "Folded leg")
    down = g.piece(sp, 0.487, 0.312, 0.0, 1.0, "Compressed chest")
    hip, arm, ruff = g.xyz(g.field("Lay", "FLOAT_VECTOR"))
    z = g.xyz(g.indexed(vertex, g.field("Pad index", "INT")))[2]
    load = g.piece(z, 0.043, 0.003, 0.0, 1.0, "Planting weight")
    pressure = g.scale(g.field("Toe spread", "FLOAT_VECTOR"), load)
    skin = g.ground(g.move(g.input, g.add(relaxed, pressure)))
    n = g.norm(g.blur(g.call("InputNormal"), 6, "FLOAT_VECTOR"))
    d = g.minus(g.indexed(vertex, g.field("Spine index", "INT")), vertex)
    w = g.minus(g.indexed(vertex, g.field("Weft index", "INT")), vertex)
    tang = g.norm(g.minus(d, g.scale(n, g.dot(n, d))))
    heading = g.add(g.scale(tang, g.field("Heading")), g.scale(g.cross(n, tang), g.field("Crossing")))

    def lay(v, dest, weight):
        target = g.norm(g.minus(dest, g.scale(n, g.dot(dest, n))))
        return g.norm(g.add(g.scale(v, g.subtract(1.0, weight)), g.scale(target, weight)))

    sign = g.math("SIGN", hip)
    folded = g.pack(g.times(sign, 0.19), 0.551, -1.0)
    heading = lay(heading, folded, g.times(low, g.math("ABSOLUTE", hip), 0.956))
    heading = lay(heading, (0.0, 0.704, -1.0), g.times(arm, g.plus(0.557, g.times(0.427, down))))
    heading = lay(heading, (0.0, 0.58, -1.0), g.times(ruff, 0.68))
    reach = g.field("Forearm")
    heading = lay(heading, (0.0, 0.59, -0.926), g.times(down, reach, 0.773))
    comb = g.norm(g.blur(heading, 9, "FLOAT_VECTOR"))

    def strain(t, k):
        r = g.div(g.vec("LENGTH", t), g.field(k))
        return g.piece(r, 1.017, 1.265, 0.0, 1.0, "Tension")

    stretch = g.math("MAXIMUM", strain(d, "Rest length"), strain(w, "Rest across"))
    offset = g.add(vertex, g.scale(n, 0.00089))
    plume = g.norm(g.add(comb, g.scale(n, 0.56)))
    hit = g.call(
        "Raycast",
        {"Target Geometry": skin, "Source Position": offset, "Ray Direction": plume, "Ray Length": 0.053},
        "Hit Distance",
        "Fold clearance",
        data_type="FLOAT",
    ).node
    air = g.choose(hit.outputs["Is Hit"], hit.outputs["Hit Distance"], 0.053, "FLOAT")
    pressure = g.blur(g.piece(air, 0.052, 0.00091, 0.0, 1.0), 7)
    skin = g.write(skin, "Fold", pressure)
    skin = g.write(skin, "Stretch", g.blur(stretch, 13))
    skin = g.write(skin, "Facing", n, "FLOAT_VECTOR")
    skin = g.write(skin, "Growth", comb, "FLOAT_VECTOR")
    g.end(cat, skin)


def anchors():
    g = Geometry("Surface attachment")
    skin = g.obj(cat)
    ids = [g.field(k, "INT") for k in "ABC"]
    weights = g.xyz(g.field("Root barycentric", "FLOAT_VECTOR"))
    root = [g.scale(g.sample(skin, g.pos, i), w) for i, w in zip(ids, weights)]
    geo = g.move(g.input, g.add(root[0], g.add(root[1], root[2])))
    for name, key in [("Facing", "Axis"), ("Growth", "Comb")]:
        v = g.field(name, "FLOAT_VECTOR")
        data = [g.scale(g.sample(skin, v, i), w) for i, w in zip(ids, weights)]
        value = g.norm(g.add(data[0], g.add(data[1], data[2])))
        geo = g.write(geo, key, value, "FLOAT_VECTOR")
    fold = [g.times(g.sample(skin, g.field("Fold"), i, "FLOAT"), w) for i, w in zip(ids, weights)]
    free = g.plus(fold[0], g.plus(fold[1], fold[2]))
    L, W, S = g.xyz(g.field("Shape", "FLOAT_VECTOR"))
    trim = g.pack(
        g.times(L, g.subtract(1.0, g.times(0.663, free))),
        W,
        g.times(S, g.subtract(1.0, g.times(0.295, free))),
    )
    geo = g.write(geo, "Comb size", trim, "FLOAT_VECTOR")
    q = g.sample(skin, g.field("Stretch"), ids[0], "FLOAT")
    geo = g.write(geo, "Tension", q)
    g.end(guide, geo)


strand_frame()
anchors()


def follicles(guard, mat, view, final, steps):
    label = "Winter guards" if guard else "Winter undercoat"
    key = "Silver guard hairs" if guard else "Soft winter down"
    obj = D.objects.get(label)
    if not obj:
        obj = D.objects.new(label, D.hair_curves.new(label))
        C.scene.collection.objects.link(obj)
    obj.hide_viewport = False
    obj.hide_render = False
    obj.hide_set(False)
    obj.modifiers.clear()
    obj.data.materials.clear()
    obj.data.materials.append(mat)
    g = Geometry(
        key, [("Preview hairs", view, 0, 12), ("Render hairs", final, 0, 18), ("Samples", steps, 2, 10)]
    )
    viewer = g.call("IsViewport")
    count = g.choose(viewer, g.params["Preview hairs"], g.params["Render hairs"])
    tips = g.call("MeshToPoints", {"Mesh": g.obj(guide), "Radius": 0.0001})
    cloud = g.call("DuplicateElements", {"Geometry": tips, "Amount": count}, domain="POINT")
    index = g.call("InputIndex")

    def random(seed, lo=-1, hi=1):
        return g.random(index, seed + (227 if guard else 105), lo, hi)

    L, W, S = g.xyz(g.field("Comb size", "FLOAT_VECTOR"))
    base, coal, tail = g.xyz(g.field("Dye", "FLOAT_VECTOR"))
    swirl, tile, variation = g.xyz(g.field("Nap", "FLOAT_VECTOR"))
    n = g.field("Axis", "FLOAT_VECTOR")
    u = g.field("Comb", "FLOAT_VECTOR")
    v = g.norm(g.cross(n, u))
    warm, gloves, bib = g.xyz(g.field("Cream", "FLOAT_VECTOR"))
    seed = random(12, 0, 1)
    pale = g.piece(seed, 0.739, 0.849, 0.0, 1.0)
    pale = g.times(pale, g.piece(base, 0.23, 0.49), g.piece(L, 0.005, 0.013))
    tilt = g.plus(swirl, random(33, -0.278, 0.282))
    direction = g.norm(g.add(u, g.scale(v, tilt)))
    slope = g.plus(S, random(34, -0.067, 0.081))
    if guard:
        slope = g.math("MINIMUM", g.plus(slope, g.times(pale, 0.044)), 0.92)
    heading = g.norm(
        g.add(g.scale(direction, g.math("SQRT", g.subtract(1.0, g.times(slope, slope)))), g.scale(n, slope))
    )
    distance = g.times(L, random(22, 0.864, 1.104) if guard else random(22, 0.624, 0.892))
    width = g.times(W, random(23, 0.798, 1.239) if guard else random(23, 1.164, 1.724))
    dark = g.math("LESS_THAN", random(37, 0.0, 1.0), coal)
    tipfade = g.subtract(1.0, tail)
    if guard:
        width = g.times(width, g.plus(1.0, g.times(0.481, pale)))
        level = g.plus(0.092, random(2, -0.106, 0.14))
        gray = g.plus(base, g.times(g.subtract(level, g.times(0.248, dark)), tipfade))
    else:
        gray = g.plus(base, g.times(tipfade, random(2, -0.079, 0.083)))
    gray = g.lerp(gray, g.plus(0.113, g.times(base, 0.936)), g.times(0.748, bib))
    gray = g.lerp(gray, g.plus(g.times(base, 0.951), random(5, -0.052, 0.146)), g.times(0.425, gloves))
    depth = g.piece(L, 0.0, 0.033, 0.19, 1.0)
    scatter = g.scale(g.add(g.scale(u, random(105)), g.scale(v, random(106))), g.times(0.00218, depth))
    root = g.add(g.minus(g.pos, g.scale(n, g.times(0.00048, depth))), scatter)
    cloud = g.move(cloud, root)
    for name, value in [
        ("Bristle", heading),
        ("Cross", v),
        ("Dim", g.pack(distance, width, random(123))),
        ("Albedo", g.pack(gray, dark, seed)),
    ]:
        cloud = g.write(cloud, name, value, "FLOAT_VECTOR")
    for name in [
        "A",
        "B",
        "C",
        "Root barycentric",
        "Comb",
        "Comb size",
        "Shape",
        "Dye",
        "Direction",
        "Dormant normal",
    ]:
        cloud = g.call("RemoveAttribute", {"Geometry": cloud, "Name": name})
    pair = g.call("CurvePrimitiveLine", {"Start": (0, 0, 0), "End": (0, 0, 0.000001)})
    curve = g.call("ResampleCurve", {"Curve": pair, "Count": g.params["Samples"]})
    instance = g.call("InstanceOnPoints", {"Points": cloud, "Instance": curve})
    hairs = g.call("RealizeInstances", {"Geometry": instance})
    t = g.call("SplineParameter")
    n = g.field("Axis", "FLOAT_VECTOR")
    h = g.field("Bristle", "FLOAT_VECTOR")
    side = g.field("Cross", "FLOAT_VECTOR")
    distance, width, wiggle = g.xyz(g.field("Dim", "FLOAT_VECTOR"))
    arc = g.math("SINE", g.times(t, pi))
    mid = g.times(arc, 0.052 if guard else 0.037)
    sway = g.plus(
        g.times(wiggle, 0.058, arc),
        g.times(0.049, g.math("SINE", g.times(2 * pi, t)), g.plus(wiggle, g.times(swirl, 1.51))),
    )
    offset = g.add(g.scale(h, t), g.add(g.scale(n, mid), g.scale(side, sway)))
    hairs = g.move(hairs, g.add(g.pos, g.scale(offset, distance)))
    taper = g.subtract(1.0, g.times(0.959, g.math("POWER", t, 1.927 if guard else 1.923)))
    rad = g.times(width, taper)
    hairs = g.call("SetCurveRadius", {"Curve": hairs, "Radius": rad}, label="Taper")
    hairs = g.ground(hairs, 0.00024)
    hairs = g.call("SetMaterial", {"Geometry": hairs, "Material": mat})
    g.end(obj, hairs)
    return obj


def assemble_coat():
    scene.render.hair_type = "STRIP"
    a = follicles(False, fiber_material(False), 2, 4, 4)
    b = follicles(True, fiber_material(True), 2, 2, 5)
    C.view_layer.update()
    return a, b


def control_tree():
    key = "Winter silver • controls"
    g = Graph(D.node_groups.new(key, "ShaderNodeTree"))
    out = g.node("NodeGroupOutput")
    controls = [
        ("Strength", 0.841),
        ("Eligible fraction", 0.671),
        ("Roughness", 0.169),
        ("Plum", (0.397, 0.145, 0.493, 1.0)),
        ("Violet", (0.446, 0.117, 0.832, 1.0)),
        ("Tension gain", 0.793),
    ]
    for j, (tag, val) in enumerate(controls):
        rgb = isinstance(val, tuple)
        g.tree.interface.new_socket(
            name=tag, in_out="OUTPUT", socket_type="NodeSocketColor" if rgb else "NodeSocketFloat"
        )
        row = g.node("ShaderNodeRGB" if rgb else "ShaderNodeValue", tag)
        row.outputs[0].default_value = val
        row.location = (-324, 560 - 168 * j - 202 * max(0, j - 3))
        g.wire(row.outputs[0], out.inputs[tag])
    out.location = (36, 224)
    return g.tree


def fiber_material(guard):
    key = "Charcoal and silver" if guard else "Soft down"
    mat = D.materials.get(key) or D.materials.new(key)
    mat.use_nodes = True
    g = Graph(mat.node_tree)
    hair = g.node("ShaderNodeHairInfo", "Shaft")
    geometry = g.node("ShaderNodeNewGeometry", "Observation")
    t = hair.outputs["Intercept"]
    n = g.norm(g.read("Axis"))
    tangent = g.norm(g.read("Bristle"))
    incoming = geometry.outputs["Incoming"]
    luma, dark, seed = g.xyz(g.read("Albedo"))
    warm, gloves, bib = g.xyz(g.read("Cream"))
    depth = g.piece(t, 0.108, 0.861, 0.546, 1.182 if guard else 1.014)
    darker = g.times(dark, 0.101, g.piece(t, 0.12, 0.82, 0.0, 1.0))
    intensity = g.times(luma, g.subtract(depth, darker))
    if guard:
        band = g.math(
            "MAXIMUM",
            0.0,
            g.subtract(
                1.0, g.times(4.1, g.math("ABSOLUTE", g.subtract(t, g.plus(0.531, g.times(0.129, seed)))))
            ),
        )
        pale = g.piece(seed, 0.739, 0.849, 0.0, 1.0)
        light = g.times(pale, g.piece(t, 0.283, 0.537, 0.0, 1.0), g.piece(luma, 0.136, 0.342, 0.0, 1.0))
        intensity = g.lerp(
            g.times(intensity, g.subtract(1.0, g.times(0.164, band))),
            g.plus(0.776, g.times(0.178, seed)),
            light,
        )
    intensity = g.times(intensity, g.plus(1.0, g.times(0.098, bib)))
    intensity = g.math("MAXIMUM", intensity, 0.053)
    level = g.math("POWER", g.piece(intensity, 0.0, 1.0), 2.2)
    pigment = g.scale(g.tinted((1.074, 0.984, 1.034, 1.0), (1.088, 1.0, 0.896, 1.0), warm), level)
    iridescent = pigment
    reflection = pigment
    if guard:
        tension = g.read("Tension", "Fac")
        tile, patch, angle = g.xyz(g.read("Nap"))
        knobs = g.node("ShaderNodeGroup", "Sheen", node_tree=controls).outputs
        strength = knobs["Strength"]
        powered = g.times(knobs["Tension gain"], tension)
        rough = knobs["Roughness"]
        eligible = g.math("LESS_THAN", seed, knobs["Eligible fraction"])
        pick = g.times(
            eligible, g.times(g.piece(luma, 0.132, 0.243, 0.016, 1.0), g.plus(0.071, g.times(0.929, dark)))
        )
        axis = g.dot(tangent, incoming)
        facing = g.dot(n, incoming)
        across = g.dot(g.norm(g.cross(tangent, n)), incoming)
        rotation = g.plus(g.times(5.131, axis), g.times(3.817, across))
        phase = g.plus(rotation, g.plus(g.times(1.12, angle), g.times(1.183, facing)))
        focus = g.math("COSINE", g.plus(phase, -0.42))
        aperture = g.times(rough, g.plus(2.94, g.times(0.71, seed)))
        phi = g.piece(focus, g.subtract(1.0, aperture), 0.974, 0.0, 1.0, "Angular window")
        part = g.plus(g.times(0.614, patch), g.times(0.536, angle))
        glint = g.piece(g.plus(part, powered), -0.132, 0.878, 0.0, 1.0, "Irregular islands")
        gate = g.piece(facing, -0.018, 0.137, 0.0, 1.0)
        shaft = g.piece(t, 0.0, 0.704, 0.031, 1.0)
        mask = g.times(pick, g.math("SQRT", phi), gate, glint, shaft, strength)
        mask.node.label = "Reflection weight"
        variation = g.piece(g.math("SINE", phase), -0.493, 1.0, 0.0, 1.0)
        dye = g.tinted(knobs["Plum"], knobs["Violet"], variation)
        reflection = g.scale(dye, 0.893)
        iridescent = g.tinted(pigment, reflection, mask)
    coat = g.node("ShaderNodeBsdfHairPrincipled", "Neutral keratin", parametrization="COLOR")
    g.wire(pigment, coat.inputs["Color"])
    g.wire(g.piece(seed, 0.0, 1.0, 0.294, 0.442), coat.inputs["Roughness"])
    g.wire(0.462, coat.inputs["Radial Roughness"])
    g.wire(0.041, coat.inputs["Random Roughness"])
    g.wire(0.024, coat.inputs["Coat"])
    final = coat.outputs[0]
    if guard:
        gleam = g.node("ShaderNodeBsdfHair", "Structural reflection", component="Reflection")
        g.wire(reflection, gleam.inputs["Color"])
        g.wire(g.plus(g.piece(seed, 0.0, 1.0, -0.107, 0.124), g.times(0.066, tile)), gleam.inputs["Offset"])
        g.wire(g.times(rough, g.piece(seed, 0.0, 1.0, 0.775, 1.219)), gleam.inputs["RoughnessU"])
        g.wire(g.times(rough, 0.873), gleam.inputs["RoughnessV"])
    preview = g.node("ShaderNodeBsdfPrincipled", "Studio fibers")
    g.wire(g.scale(iridescent, g.piece(luma, 0.261, 0.722, 0.699, 0.847)), preview.inputs["Base Color"])
    g.wire(0.716, preview.inputs["Roughness"])
    g.wire(0.132, preview.inputs["Specular IOR Level"])
    g.wire(n, preview.inputs["Normal"])
    if guard:
        g.wire(g.tinted((1.0, 1.0, 1.0, 1.0), dye, mask), preview.inputs["Specular Tint"])
    soft = g.node("ShaderNodeBsdfDiffuse", "Multiple scattering")
    scatter = g.scale(pigment, g.plus(1.0, g.times(0.138, light))) if guard else pigment
    g.wire(scatter, soft.inputs["Color"])
    g.wire(
        g.norm(
            g.add(
                n,
                g.scale(
                    (0.0, 0.0, 1.0), g.plus(g.times(0.633, bib), g.times(0.187, g.piece(luma, 0.94, 0.37)))
                ),
            )
        ),
        soft.inputs["Normal"],
    )
    g.wire(0.57, soft.inputs["Roughness"])
    final = g.call(
        "ShaderNodeMixShader",
        {
            0: g.times(
                g.lerp(0.376, 0.203, light) if guard else 0.338, g.subtract(1.0, g.times(0.745, bib))
            ),
            1: soft.outputs[0],
            2: final,
        },
    )
    if guard:
        final = g.call("ShaderNodeMixShader", {0: g.times(mask, 0.897), 1: final, 2: gleam.outputs[0]})
    path = g.node("ShaderNodeLightPath", "Fiber transmission")
    final = g.call(
        "ShaderNodeMixShader",
        {
            0: g.times(path.outputs["Is Shadow Ray"], 0.441 if guard else 0.557),
            1: final,
            2: g.call("ShaderNodeBsdfTransparent", {}),
        },
    )
    for engine, output in [("CYCLES", final), ("EEVEE", preview.outputs[0])]:
        terminal = g.node("ShaderNodeOutputMaterial", engine, target=engine)
        g.wire(output, terminal.inputs["Surface"])
    g.arrange()
    return mat


controls = control_tree()

objs = assemble_coat()
