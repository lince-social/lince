def porcelain():
    mat = D.objects["Eyes"].data.materials[0]
    g = mat.node_tree
    bs = next(o for o in g.nodes if o.type == "BSDF_PRINCIPLED")
    bs.inputs["Roughness"].default_value = 0.201
    bs.inputs["Specular IOR Level"].default_value = 0.28
    bs.inputs["Coat Roughness"].default_value = 0.067
    bs.inputs["Coat Weight"].default_value = 0.868


porcelain()


def microface(tag, scale, strength, distance):
    g = D.materials[tag].node_tree
    bs = next(o for o in g.nodes if o.type == "BSDF_PRINCIPLED")
    noise = g.nodes.new("ShaderNodeTexNoise")
    noise.inputs["Scale"].default_value = scale
    noise.inputs["Detail"].default_value = 2.5
    noise.inputs["Roughness"].default_value = 0.653
    uv = g.nodes.new("ShaderNodeTexCoord")
    uv.location = (-846, -163)
    noise.location = (-632, -166)
    bump = g.nodes.new("ShaderNodeBump")
    bump.inputs["Strength"].default_value = strength
    bump.inputs["Distance"].default_value = distance
    bump.location = (-317, -152)
    g.links.new(uv.outputs["Object"], noise.inputs["Vector"])
    g.links.new(noise.outputs["Fac"], bump.inputs["Height"])
    g.links.new(bump.outputs["Normal"], bs.inputs["Normal"])


microface("Rhinarium", 1634, 0.508, 0.000247)
microface("Lid", 1364, 0.289, 0.000179)
