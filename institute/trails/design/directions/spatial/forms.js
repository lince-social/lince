// Geometry constructors shared by the physical, schematic and orbital desktops.
// Coordinates are in local world units. Y is up; +Z faces the viewer.
const Spatial = (() => {
  const T = THREE,
    v = (...args) => new T.Vector3(...args);
  const scene = new T.Scene(),
    camera = new T.OrthographicCamera(-1, 1, 1, -1, 0.1, 160);
  const canvas = document.querySelector('#scene');
  const place = document.body.dataset.place;
  const dark = ['flux', 'lumen'].includes(place);
  const context = canvas.getContext('webgl2', {
    alpha: true,
    antialias: true,
    powerPreference: 'low-power',
  });
  if (!context) {
    const main = document.querySelector('#desktop');
    main.className = 'still';
    main.innerHTML = `<img src="previews/${place}-desktop.webp" alt="${place} workspace">
     <div class="fallback"><h2>Still preview</h2><p>Enable WebGL 2 to explore this desktop.</p>
       <a href="index.html#desktops">Back to all directions</a></div>`;
    return null;
  }
  const renderer = new T.WebGLRenderer({ canvas, context, alpha: true, antialias: true });
  renderer.shadowMap.enabled = !dark;
  renderer.shadowMap.type = T.PCFSoftShadowMap;
  renderer.shadowMap.autoUpdate = false;
  const world = new T.Group();
  scene.add(world);
  const objects = new Map(),
    shapes = new Map(),
    materials = new Map();
  const hemi = new T.HemisphereLight(
    dark ? 0xbcdfff : 0xfffbef,
    dark ? 0x514363 : 0xd8e3f0,
    dark ? 1.7 : 2.05
  );
  const sun = new T.DirectionalLight(dark ? 0xd3efff : 0xfff1d7, dark ? 2.4 : 2.1);
  sun.position.set(-6, 12, 5);
  sun.castShadow = !dark;
  sun.shadow.mapSize.set(1536, 1536);
  Object.assign(sun.shadow.camera, { left: -10, right: 10, top: 10, bottom: -10, near: 0.5, far: 45 });
  sun.shadow.camera.updateProjectionMatrix();
  sun.shadow.normalBias = 0.016;
  sun.shadow.bias = -0.0004;
  sun.shadow.radius = 3;
  const rim = new T.DirectionalLight(0xbedaff, 0.74);
  rim.position.set(4, 6, -9);
  scene.add(hemi, sun, rim);
  const shadow = () => (renderer.shadowMap.needsUpdate = true);
  function cache(map, key, make) {
    if (!map.has(key)) map.set(key, make());
    return map.get(key);
  }
  function geometry(tag, make) {
    return cache(shapes, tag, make);
  }
  const tint = (c) =>
    typeof c === 'object'
      ? c
      : cache(materials, c, () => new T.MeshStandardMaterial({ color: c, roughness: 0.78 }));
  function flat(c, a = 1) {
    return cache(
      materials,
      'f' + c + '-' + a,
      () =>
        new T.MeshBasicMaterial({
          color: c,
          transparent: a < 1,
          opacity: a,
          depthWrite: a === 1,
          side: T.DoubleSide,
        })
    );
  }
  function glass(c, a = 0.25) {
    return cache(
      materials,
      'g' + c + '-' + a,
      () =>
        new T.MeshPhongMaterial({
          color: c,
          transparent: true,
          opacity: a,
          depthWrite: false,
          side: T.DoubleSide,
          shininess: 80,
          specular: 0xffffff,
        })
    );
  }
  function placeIn(parent, item, x = 0, y = 0, z = 0) {
    parent.add(item);
    item.position.set(x, y, z);
    return item;
  }
  function group(parent, ...args) {
    return placeIn(parent, new T.Group(), ...args);
  }
  function object(id, x, y, z, anchor = [0, 1, 0], angle = 0) {
    const obj = group(world, x, y, z);
    obj.name = id;
    obj.rotation.y = angle;
    obj.userData = { id, anchor: v(...anchor), home: [x, y, z, angle] };
    objects.set(id, obj);
    return obj;
  }
  function mesh(parent, shape, c, x, y, z) {
    const m = placeIn(parent, new T.Mesh(shape, tint(c)), x, y, z);
    m.castShadow = !dark && !m.material.transparent && !m.material.isMeshBasicMaterial;
    m.receiveShadow = !dark;
    return m;
  }
  function block(parent, c, w, h, d, x = 0, y = 0, z = 0, r = 0) {
    const form = r
      ? geometry('b' + [w, h, d, r], () => new T.RoundedBoxGeometry(w, h, d, 2, r))
      : geometry('cube', () => new T.BoxGeometry());
    const m = mesh(parent, form, c, x, y, z);
    if (!r) m.scale.set(w, h, d);
    return m;
  }
  function cyl(parent, c, r, h, x = 0, y = 0, z = 0, sides = 32, r2 = r) {
    const m = mesh(
      parent,
      geometry('c' + [sides, r2 / r], () => new T.CylinderGeometry(r2 / r, 1, 1, sides)),
      c,
      x,
      y,
      z
    );
    m.scale.set(r, h, r);
    return m;
  }
  function ball(parent, c, r, x = 0, y = 0, z = 0, quality = 1) {
    const m = mesh(
      parent,
      geometry('o' + quality, () =>
        quality > 2 ? new T.SphereGeometry(1, 56, 40) : new T.IcosahedronGeometry(1, quality)
      ),
      c,
      x,
      y,
      z
    );
    m.scale.setScalar(r);
    return m;
  }
  function hoop(parent, c, r, thick, x, y, z) {
    const m = mesh(
      parent,
      geometry('h' + [r, thick], () => new T.TorusGeometry(r, thick, 8, 64)),
      c,
      x,
      y,
      z
    );
    m.rotation.x = Math.PI / 2;
    return m;
  }
  function rod(parent, c, r, a, b, n = 10) {
    const p = v(...a),
      q = v(...b),
      d = q.clone().sub(p);
    const m = cyl(parent, c, r, d.length(), ...p.lerp(q, 0.5).toArray(), n);
    m.quaternion.setFromUnitVectors(v(0, 1, 0), d.normalize());
    return m;
  }
  function tube(parent, c, r, points) {
    const path = new T.CatmullRomCurve3(points.map((p) => v(...p)));
    return mesh(parent, new T.TubeGeometry(path, 32, r, 7, false), c, 0, 0, 0);
  }
  function line(parent, c, points, opacity = 1, segments = false) {
    const geo = new T.BufferGeometry().setFromPoints(points.map((p) => v(...p)));
    const mat = cache(
      materials,
      'l' + c + opacity,
      () => new T.LineBasicMaterial({ color: c, transparent: opacity < 1, opacity })
    );
    return placeIn(parent, segments ? new T.LineSegments(geo, mat) : new T.Line(geo, mat));
  }
  function edge(m, c, opacity = 0.6) {
    const edges = geometry('e' + m.geometry.uuid, () => new T.EdgesGeometry(m.geometry, 30));
    const mat = cache(
      materials,
      'e' + c + opacity,
      () => new T.LineBasicMaterial({ color: c, transparent: true, opacity })
    );
    m.add(new T.LineSegments(edges, mat));
    return m;
  }
  function texture(w, h, draw) {
    const sheet = document.createElement('canvas');
    sheet.width = w;
    sheet.height = h;
    draw(sheet.getContext('2d'), w, h);
    const tex = new T.CanvasTexture(sheet);
    tex.colorSpace = T.SRGBColorSpace;
    tex.anisotropy = 4;
    return tex;
  }
  function printed(parent, map, w, h, x, y, z, vertical = false, unlit = false) {
    const mat = new (unlit ? T.MeshBasicMaterial : T.MeshStandardMaterial)({
      map,
      transparent: true,
      side: T.DoubleSide,
    });
    const m = mesh(
      parent,
      geometry('plane', () => new T.PlaneGeometry()),
      mat,
      x,
      y,
      z
    );
    m.scale.set(w, h, 1);
    if (!vertical) m.rotation.x = -Math.PI / 2;
    return m;
  }
  const soft = texture(128, 128, (ctx) => {
    const g = ctx.createRadialGradient(64, 64, 0, 64, 64, 64);
    g.addColorStop(0, '#000b');
    g.addColorStop(0.48, '#0005');
    g.addColorStop(1, '#0000');
    ctx.fillStyle = g;
    ctx.fillRect(0, 0, 128, 128);
  });
  function shade(parent, x, y, z, w, d, a = 0.42) {
    const m = printed(parent, soft, w, d, x, y, z, false, true);
    m.userData.ignore = true;
    m.material.opacity = a;
    m.material.depthWrite = false;
    return m;
  }
  function random(seed = 73) {
    return () => ((seed = (Math.imul(seed, 1664525) + 1013904223) | 0) >>> 0) / 4294967296;
  }
  // Static pieces of the same shape and finish are issued in one draw call per object.
  function batch(node) {
    const parts = new Map();
    function walk(group) {
      if (group.userData.dynamic) return;
      for (const m of group.children) {
        if (m.userData.dynamic) continue;
        if (m.isGroup) {
          walk(m);
          continue;
        }
        if (!m.isMesh || m.isInstancedMesh || m.material.transparent || m.children.length || m.name)
          continue;
        const key = m.material.uuid + m.geometry.uuid;
        if (!parts.has(key)) parts.set(key, []);
        parts.get(key).push(m);
      }
    }
    walk(node);
    node.updateWorldMatrix(true, true);
    const inv = node.matrixWorld.clone().invert();
    for (const list of parts.values()) {
      if (list.length < 3) continue;
      const first = list[0],
        inst = new T.InstancedMesh(first.geometry, first.material, list.length);
      inst.castShadow = first.castShadow;
      inst.receiveShadow = first.receiveShadow;
      list.forEach((m, i) => {
        inst.setMatrixAt(i, inv.clone().multiply(m.matrixWorld));
        m.removeFromParent();
      });
      node.add(inst);
    }
  }
  function project(p) {
    const vec = p.clone().project(camera);
    return { x: ((vec.x + 1) * innerWidth) / 2, y: ((1 - vec.y) * innerHeight) / 2, depth: vec.z };
  }
  const ray = new T.Raycaster();
  function at(x, y) {
    ray.setFromCamera({ x: (x / innerWidth) * 2 - 1, y: 1 - (y / innerHeight) * 2 }, camera);
    return ray;
  }
  function ground(x, y, height = 0) {
    return at(x, y).ray.intersectPlane(new T.Plane(v(0, 1, 0), -height), v());
  }
  // Exclude transparent contact shadows and decorative paths when framing a Sand.
  function bounds(obj) {
    const box = new T.Box3();
    obj.updateWorldMatrix(true, true);
    obj.traverseVisible((node) => {
      if (node.isMesh && !node.userData.ignore) box.expandByObject(node);
    });
    return box;
  }
  function hit(x, y, detail = false) {
    const pick = at(x, y).intersectObjects(
      [...objects.values()].filter((el) => el.visible),
      true
    );
    for (const item of pick) {
      let node = item.object;
      if (!node.isMesh || node.material.opacity < 0.1 || node.userData.ignore) continue;
      while (node && !node.userData.id) node = node.parent;
      if (node?.visible) return detail ? item.object : node.userData.id;
    }
  }
  function render() {
    renderer.render(scene, camera);
  }
  function size() {
    renderer.setPixelRatio(Math.min(devicePixelRatio, 1.75));
    renderer.setSize(innerWidth, innerHeight, false);
  }
  size();
  return {
    T,
    v,
    canvas,
    world,
    scene,
    renderer,
    camera,
    place,
    objects,
    sun,
    rim,
    hemi,
    shadow,
    random,
    group,
    object,
    mesh,
    block,
    cyl,
    ball,
    hoop,
    rod,
    tube,
    line,
    edge,
    flat,
    glass,
    texture,
    printed,
    shade,
    batch,
    project,
    at,
    ground,
    bounds,
    hit,
    render,
    size,
  };
})();
