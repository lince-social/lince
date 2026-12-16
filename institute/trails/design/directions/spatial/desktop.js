(() => {
  'use strict';
  if (!Spatial) return;
  const { T, v, camera, objects, canvas, place, project, world, render, ground, hit, object } = Spatial;
  // Lucide, see ../assets/lucide-license.txt
  glyphs.help =
    '<circle cx="12" cy="12" r="10"/><path d="M9 9.5a3 2.5 0 0 1 6 0c0 2-2 2-3 3.5M12 17h.01"/>';
  const { state: s, meta, caption, commit, actual, log, preview, projected, stages } = Records;
  const $ = (q) => document.querySelector(q),
    $$ = (q) => Array.from(document.querySelectorAll(q));
  const g = glyph,
    esc = htmlSafe;
  const presets = {
    canopy: ['Canopy', 'Direct manipulation', 13.75, 0.64, 0.63, 0.63, 17.2],
    flux: ['Flux', 'Trace a rule', 12.3, 0.46, 0.54, 1.18, 19],
    keepsake: ['Keepsake', 'Handle objects', 12.05, 0.052, 1.08, 0.46, 19.6],
    lumen: ['Lumen', 'Spatial instruments', 11, 0.15, 0.33, 0.99, 18.9],
  };
  const [, , baseSize, yaw, pitch, height, width] = presets[place];
  const offset = {
    canopy: {
      stock: [-83, -46],
      rule: [95, -53],
      world: [-48, -53],
      transfer: [161, 63],
      collection: [-117, 102],
    },
    flux: {
      stock: [-48, -53],
      rule: [-31, -58],
      world: [-65, 72],
      transfer: [191, 49],
      collection: [55, -49],
    },
    keepsake: {
      stock: [-94, 99],
      rule: [-102, -97],
      world: [81, -107],
      transfer: [75, 72],
      collection: [-20, 54],
    },
    lumen: {
      stock: [-105, -61],
      rule: [-110, -37],
      world: [1, -86],
      transfer: [72, 54],
      collection: [90, -55],
    },
  };
  const offsetNarrow = {
    canopy: {
      stock: [-83, -105],
      rule: [108, -108],
      world: [-55, -145],
      collection: [-90, 156],
      transfer: [96, 135],
    },
    keepsake: { stock: [-118, 132] },
    lumen: { stock: [-120, -30], rule: [-70, -126] },
  };
  const small = () => innerWidth < 760;
  const clamp = (x, min, max) => Math.max(min, Math.min(max, x));
  const on = (x) => (x ? ' on' : '');
  function button(key, body, title = '', cls = '', attrs = '') {
    return `<button type="button" class="${cls}" data-do="${key}" ${title ? 'title="' + esc(title) + '" aria-label="' + esc(title) + '"' : ''} ${attrs}>${body}</button>`;
  }
  const icon = (key, id, title, cls = '') => button(key, g(id, 17), title, 'ic ' + cls);
  const action = (key, text, id, cls = '') =>
    button(key, (id ? g(id, 15) : '') + esc(text), '', 'btn ' + cls);
  const main = (key, text, id) => action(key, text, id, 'primary');
  const label = (name) => `<span class="kicker">${esc(name)}</span>`;
  const end = (key) => icon(key, 'x', 'Close');
  const view = { yaw, pitch, size: 1, aim: v(0, height, 0), flat: false };
  let chosen = null,
    collapsed = false,
    mode = 'orbit',
    labels = true,
    hidden = false,
    panel = '',
    menu = '',
    filter = '',
    noteIndex = 0,
    onlyStars = false;
  let alertTimer,
    timer,
    frame = 0,
    menuXY = null;
  const drafts = new Map();
  let hover = '',
    arrangementUndo = [],
    outline;
  const pinned = {},
    windows = [];
  const axis = ['x', 'y', 'z'];
  const active = (id) => objects.get(id);
  function invalidate() {
    if (!frame)
      frame = requestAnimationFrame(() => {
        frame = 0;
        position();
        render();
      });
  }
  // Give the world its own visible rectangle while the layout inspector is open.
  function reserved() {
    return panel === 'edit' && !hidden && !small() ? $('.edit')?.offsetWidth || 0 : 0;
  }
  function sizing() {
    const aspect = (innerWidth - reserved()) / innerHeight;
    return Math.max(baseSize, width / aspect) * (small() ? 1.02 : 1);
  }
  function cameraUpdate() {
    const size = sizing() / view.size;
    const x = ((size / 2) * innerWidth) / innerHeight;
    const adjust = (x * reserved()) / innerWidth;
    Object.assign(camera, { left: -x - adjust, right: x - adjust, top: size / 2, bottom: -size / 2 });
    const p = view.flat ? Math.PI / 2 - 0.001 : view.pitch;
    const a = view.flat ? 0 : view.yaw;
    camera.position
      .copy(view.aim)
      .add(v(32 * Math.cos(p) * Math.sin(a), 32 * Math.sin(p), 32 * Math.cos(p) * Math.cos(a)));
    camera.lookAt(view.aim);
    camera.updateProjectionMatrix();
    camera.updateMatrixWorld();
    invalidate();
  }
  function home() {
    Object.assign(view, { yaw, pitch, size: 1 });
    view.aim.set(0, height, 0);
    cameraUpdate();
  }
  function frameObject(id) {
    const obj = active(id);
    if (!obj) return;
    if (small() && panel === 'edit') collapsed = true;
    obj.visible = true;
    const box = Spatial.bounds(obj);
    box.getCenter(view.aim);
    const span = box.getSize(v()).length();
    view.size = clamp(
      (sizing() / span) * Math.min((innerWidth - reserved()) / innerHeight, 0.89) * 0.91,
      0.4,
      7
    );
    if (innerWidth > 850 && windows.length) {
      const axis = v(1, 0, 0).applyQuaternion(camera.quaternion);
      view.aim.addScaledVector(axis, ((sizing() / view.size) * 168) / innerHeight);
    }
    cameraUpdate();
  }
  function zoom(factor) {
    view.size = clamp(view.size * factor, 0.4, 7);
    cameraUpdate();
  }
  function outlineObject() {
    if (outline) {
      outline.removeFromParent();
      outline.geometry.dispose();
      outline.material.dispose();
      outline = null;
    }
    if (hidden || !chosen || !active(chosen)?.visible) return;
    const obj = active(chosen);
    const box = Spatial.bounds(obj);
    const d = box.getSize(v()),
      c = box.getCenter(v());
    const color = place === 'canopy' ? 0x145851 : place === 'keepsake' ? 0xfff4bf : 0x77f6ff;
    const pts = [];
    for (const x of [-1, 1])
      for (const y of [-1, 1])
        for (const z of [-1, 1]) {
          const a = c
            .clone()
            .add(v(x * (d.x * 0.5 + 0.072), y * (d.y * 0.5 + 0.072), z * (d.z * 0.5 + 0.072)));
          for (const dir of [v(-x, 0, 0), v(0, -y, 0), v(0, 0, -z)])
            pts.push(a, a.clone().addScaledVector(dir, 0.14));
        }
    outline = new T.LineSegments(
      new T.BufferGeometry().setFromPoints(pts),
      new T.LineBasicMaterial({ color, opacity: 0.91, transparent: true, depthTest: false })
    );
    outline.renderOrder = 100;
    world.add(outline);
  }
  // Only animate changes in the model. All quantities in the controls are exact.
  const reduceMotion = matchMedia('(prefers-reduced-motion: reduce)');
  let displayed, transition;
  function updateScene() {
    const target = preview.start ? projected() : actual();
    const previous = displayed;
    cancelAnimationFrame(transition);
    if (
      !previous ||
      gesture ||
      reduceMotion.matches ||
      (target.day === previous.day && target.water === previous.water)
    ) {
      displayed = target;
      Garden.update(target);
    } else {
      const start = performance.now();
      const animate = (now) => {
        const elapsed = clamp((now - start) / 420, 0, 1);
        const k = elapsed * elapsed * (3 - 2 * elapsed);
        displayed = {
          ...target,
          day: previous.day + (target.day - previous.day) * k,
          water: previous.water + (target.water - previous.water) * k,
        };
        Garden.update(displayed);
        invalidate();
        if (elapsed < 1) transition = requestAnimationFrame(animate);
      };
      transition = requestAnimationFrame(animate);
    }
    outlineObject();
    invalidate();
  }
  function message(text, undo = '') {
    const box = $('#message');
    clearTimeout(alertTimer);
    box.innerHTML = esc(text) + (undo ? action(undo, 'Undo') : '');
    box.className = 'up';
    alertTimer = setTimeout(() => (box.className = ''), 3500);
  }
  function stockChange(value) {
    const v = clamp(Math.round(value), 0, 500);
    if (v === s.water) return;
    const text = 'Tank changed from ' + s.water + ' to ' + v + ' L';
    commit(text, () => (s.water = v));
    message(s.alert ? text + ' · Refill due' : text, 'undo');
  }
  function shell() {
    const tips = {
      canopy: 'Drag to orbit · Drag from tank to truck for a transfer',
      flux: 'Drag the amber limit to change the rule',
      keepsake: 'Turn the switch on the timer · Select the journal to write',
      lumen: 'Select a satellite for its tools · Drag to orbit',
    };
    const chip = preview.start ? 'Day ' + preview.day + ' / 7' : 'Simulate';
    const html = `<nav class="origin glass" aria-label="Desktop">
    <a href="index.html#desktops" title="All design directions" aria-label="All design directions">${mark}</a>
    ${button('places', presets[place][0] + g('chevron-down', 13), 'Switch desktop', 'place')}
   </nav>
   <nav class="utilities glass" aria-label="Workspace tools">
     ${icon('search', 'search', 'Find an object or action · /') + icon('labels', labels ? 'eye' : 'scan', 'Toggle object labels · L', on(!labels))}
     ${icon('help', 'help', 'Controls · ?') + icon('hide', 'maximize', 'Hide interface · F')}
   </nav>
   <nav class="bottom-left glass" aria-label="Create and arrange">
     ${button('add', g('plus', 17) + '<span>Add</span>', 'Add a Sand · A', 'with-name')}
     ${icon('edit', 'pencil', 'Edit layout · E', on(panel === 'edit'))}
     ${icon('history', 'history', 'View history')}
   </nav>
   <nav class="timebar glass" aria-label="Simulation">
     ${icon('play', preview.playing ? 'pause' : 'play', preview.playing ? 'Pause preview' : 'Play seven-day preview', 'run')}
     ${button('open:world', chip, 'Simulation settings', 'sim-name')}
     ${preview.start ? `<input aria-label="Simulation day" data-change="day" type="range" min="0" max="7" value="${preview.day}">${icon('exitSim', 'rotate-ccw', 'Return to current data')}` : icon('step', 'move-right', 'Step one day')}
   </nav>
   <nav class="view glass" aria-label="Camera">
     ${icon('pan', 'hand', 'Pan · hold Shift', on(mode === 'pan'))}
     ${button('flat', view.flat ? '3D' : '2D', view.flat ? 'Return to 3D' : 'Top view · 2', 'ic dim')}
     ${icon('home', 'focus', 'Fit workspace · Home')}
     ${icon('zoomOut', 'minus', 'Zoom out', 'step-zoom') + icon('zoomIn', 'plus', 'Zoom in', 'step-zoom')}
   </nav>
   <div class="hint">${preview.start ? 'Simulation copy · ' + projected().water + ' L on day ' + preview.day : mode === 'drag' ? 'Drag the selected object · Esc to finish' : mode === 'pan' ? 'Drag to pan · Esc to orbit' : tips[place]}</div>`;
    $('#shell').innerHTML = hidden ? icon('hide', 'minimize', 'Show interface · F', 'restore glass') : html;
  }
  function markers() {
    const nodes = [];
    for (const [id, obj] of objects) {
      if (!obj.visible) continue;
      const pin = pinned[id];
      if (hidden || (!labels && !pin && id !== chosen)) continue;
      const [name, icategory, glyph] = meta[id];
      const value = id === 'stock' && preview.start ? projected().water + ' L *' : caption(id);
      const nameText =
        id === 'rule'
          ? 'Karma'
          : id === 'collection'
            ? 'Field notes'
            : id === 'world'
              ? 'Garden'
              : id === 'transfer'
                ? 'Transfer'
                : id === 'stock'
                  ? 'Rain tank'
                  : name;
      nodes.push(
        `<div class="tag ${pin ? 'pinned' : ''} ${chosen === id ? 'selected' : ''}" data-tag="${id}">${button('open:' + id, g(glyph, 15) + '<span>' + esc(nameText) + '</span>' + (value ? '<b>' + esc(value) + '</b>' : ''), name + ' · ' + icategory, 'readout')}${pin ? icon('pin:' + id, 'x', 'Unpin reading') : ''}</div>`
      );
    }
    // A finger-sized grip projects the threshold ring into screen space.
    if (
      place === 'flux' &&
      active('stock').visible &&
      !preview.start &&
      !hidden &&
      labels &&
      panel !== 'edit' &&
      !view.flat
    ) {
      nodes.push(
        button(
          'open:rule',
          g('grip-vertical', 14) + '<b>' + s.threshold + ' L</b>',
          'Drag up or down to change the refill threshold',
          'limit'
        )
      );
    }
    $('#markers').innerHTML = nodes.join('');
    position();
  }
  function position() {
    const lines = [],
      used = [];
    const W = innerWidth,
      H = innerHeight;
    for (const tag of $$('.tag')) {
      const id = tag.dataset.tag,
        node = active(id);
      const spot = project(node.localToWorld(node.userData.anchor.clone()));
      const { x, y } = spot;
      const [dx, dy] = (small() && offsetNarrow[place]?.[id]) || offset[place][id] || [70, -38],
        pin = pinned[id];
      if (!pin && (x < 0 || x > W || y < 0 || y > H)) {
        tag.hidden = true;
        continue;
      }
      tag.hidden = false;
      const w = tag.offsetWidth,
        h = tag.offsetHeight;
      const k = small() ? 0.6 : clamp(Math.min(W / 1280, H / 780), 0.66, 1.24);
      let left = clamp(pin ? pin.x : x + dx * k - w / 2, reserved() + 9, W - w - 9);
      let top = clamp(pin ? pin.y : y + dy * k - h / 2, small() ? 67 : 61, H - h - (small() ? 125 : 92));
      if (!pin) {
        const start = top;
        for (
          let n = 1;
          n <= 14 &&
          used.some(
            (rect) =>
              left < rect.left + rect.w + 6 &&
              left + w + 6 > rect.left &&
              top + h + 5 > rect.top &&
              top < rect.top + rect.h + 5
          );
          n++
        ) {
          const delta = (h + 7) * Math.ceil(n / 2) * (n % 2 ? -1 : 1);
          top = clamp(start + delta, 65, H - h - (small() ? 125 : 95));
        }
        used.push({ left, top, w, h });
        const ax = clamp(x, left + 6, left + w - 6),
          ay = clamp(y, top + 6, top + h - 6);
        lines.push(
          `<path d="M${x} ${y} ${place === 'flux' ? 'V' + ay + 'H' + ax : 'L' + ax + ' ' + ay}"/><circle cx="${x}" cy="${y}" r="3.2"/>`
        );
      }
      tag.style.transform = `translate3d(${Math.round(left)}px,${Math.round(top)}px,0)`;
    }
    const grip = $('.limit');
    if (grip) {
      const { x, y } = limitPoint(gesture?.threshold ?? s.threshold);
      grip.hidden = x < 0 || x > W || y < 70 || y > H - 100;
      if (!grip.hidden) {
        const left = Math.max(5, x - grip.offsetWidth - (small() ? 12 : 25));
        const top = y - grip.offsetHeight / 2;
        grip.style.transform = 'translate(' + left + 'px,' + top + 'px)';
        lines.push(`<path style="stroke:#ffb65d" d="M${x} ${y}H${left + grip.offsetWidth - 8}"/>`);
      }
    }
    $('#leaders').innerHTML = lines.join('');
    for (const win of $$('.window')) {
      const state = windows.find((w) => w.id === win.dataset.id);
      if (!state) continue;
      if (small()) {
        win.style.left = '';
        win.style.top = '';
        continue;
      }
      const obj = active(state.id),
        position = project(obj.localToWorld(obj.userData.anchor.clone()));
      const w = win.offsetWidth,
        h = win.offsetHeight;
      const left =
        state.x ??
        (position.x < W * 0.54 ? Math.min(W - w - 22, position.x + 95) : Math.max(20, position.x - w - 95));
      const top = state.y ?? position.y - h * 0.37;
      win.style.left = clamp(left, 10, W - w - 10) + 'px';
      win.style.top = clamp(top, 65, Math.max(65, H - h - 87)) + 'px';
    }
  }

  // Compact controls are shared across inspectors and can be pinned as readings.
  function stepper(key, value, min, max, step, unit = '') {
    return `<div class="stepper">${button('dec:' + key, g('minus', 14), 'Decrease ' + key, 'ic', value <= min ? 'disabled' : '')}
  <label><input type="number" min="${min}" max="${max}" step="${step}" value="${value}" data-change="${key}" aria-label="${key}">${unit}</label>
  ${button('inc:' + key, g('plus', 14), 'Increase ' + key, 'ic', value >= max ? 'disabled' : '')}</div>`;
  }
  const range = (key, value, min, max, step = 1) =>
    `<input type="range" min="${min}" max="${max}" step="${step}" value="${value}" data-change="${key}" aria-label="${key}">`;
  const row = (name, ctrl) => `<div class="row"><span>${esc(name)}</span>${ctrl}</div>`;
  const actions = (...items) => `<div class="actions">${items.join('')}</div>`;
  const go = (id, label) => action('open:' + id, label, 'arrow-up-right', 'link');
  function contents(id) {
    if (id === 'stock') {
      return `<div class="read"><strong>${s.water}</strong> L <small>of 500 L</small></div>
      <div class="meter"><i style="width:${s.water / 5}%"></i><b style="left:${s.threshold / 5}%"></b></div>
      ${row('Measured', stepper('water', s.water, 0, 500, 10, 'L'))}
      ${range('water', s.water, 0, 500, 5)}
      <div class="explain">${s.enabled ? (s.alert ? 'Refill due. ' : 'Watching the tank. ') : 'Rule paused. '}Below ${s.threshold} L, add a refill reminder.</div>
      ${actions(go('rule', 'Rule'), go('transfer', 'Transfer'))}
      ${preview.start ? `<p class="notice">Day ${preview.day} projects ${projected().water} L. The measured quantity above stays separate.</p>` : ''}`;
    }
    if (id === 'world') {
      const sim = projected();
      const sequence = Array.from({ length: 8 }, (_, day) => {
        const value = clamp((preview.start || s).water + (preview.rain - preview.usage) * day, 0, 500);
        return button(
          'day:' + day,
          `<i style="height:${Math.max(3, value / 5)}%"></i><small>${day}</small>`,
          'Day ' + day + ' · ' + value + ' L',
          on(preview.day === day)
        );
      }).join('');
      return `<div class="row"><b>${preview.start ? 'Day ' + preview.day : 'Seven-day trial'}</b><small>Simulation copy</small></div>
    <div class="read"><strong>${sim.water}</strong> L <small>from ${(preview.start || s).water} L</small></div>
    <div class="plot">${sequence}</div>
    ${row('Daily use', stepper('usage', preview.usage, 0, 120, 10, 'L'))}
    ${row('Daily rain', stepper('rain', preview.rain, 0, 120, 10, 'L'))}
    ${actions(main('play', preview.playing ? 'Pause' : preview.day === 7 ? 'Replay' : 'Run', preview.playing ? 'pause' : 'play'), action('step', 'Step', 'move-right'), icon('exitSim', 'rotate-ccw', 'Return to measured state'))}
    <p>${sim.fired ? 'A refill reminder would be due. ' : ''}This preview leaves your records and agreements unchanged.</p>`;
    }
    if (id === 'rule') {
      return `<div class="rule-body"><div>${label('When')}<strong>Rain tank falls below</strong></div>
   ${row('Threshold', stepper('threshold', s.threshold, 10, 490, 10, 'L'))}
   ${range('threshold', s.threshold, 10, 490, 5)}
   <div>${label('Then')}<strong>Add a refill reminder</strong><p>One entry in Field notes each time the condition becomes true.</p></div></div>
   <div class="notice">${s.water} L now · ${s.water < s.threshold ? (s.alert ? 'Reminder added' : 'Would trigger now') : 'No action due'}</div>
   ${actions(main('toggleRule', s.enabled ? 'Pause rule' : 'Enable rule', s.enabled ? 'pause' : 'play'), go('collection', 'Notes'))}`;
    }
    if (id === 'transfer') {
      return `<div class="route"><span>You</span>${g('arrow-right', 21)}<span>${s.recipient}</span></div>
    ${row('Rainwater', s.stage ? '<b>' + s.amount + ' L</b>' : stepper('amount', s.amount, 10, 500, 10, 'L'))}
    <div class="trail">${stages.map((t, i) => `<span class="${s.stage >= i ? 'met' : ''}">${g(s.stage >= i ? 'circle-check' : 'circle', 13)}${t}</span>`).join('')}</div>
    <p>${['Propose a handoff from your tank.', 'Waiting for Lia. Simulate agreement to continue.', 'Agreed. Confirm delivery only after the handoff.', 'Delivery recorded in the tank history.'][s.stage]}</p>
    <div class="notice">${s.stage === 3 ? s.water + ' L left in stock' : s.water + ' L measured · ' + (s.amount > s.water ? 'insufficient stock' : s.water - s.amount + ' L after delivery')}</div>
    ${actions(main('advance', ['Propose', 'Simulate agreement', 'Confirm delivery', 'New transfer'][s.stage], s.stage === 2 ? 'check' : 'arrow-right'), s.stage === 1 ? action('cancelOffer', 'Withdraw') : go('stock', 'Tank'))}
    <small>Local example · nothing is sent</small>`;
    }
    if (id === 'collection') {
      const notes = s.notes
        .map((n, i) => ({ n, i }))
        .filter(
          ({ n }) =>
            (!onlyStars || n.star) &&
            (n.name + ' ' + n.body + ' ' + n.tag).toLowerCase().includes(filter.toLowerCase())
        );
      return `<div class="row"><span>${g('lock-keyhole', 14)} Private · ${s.notes.length} entries</span>${icon('stars', 'star', 'Only favorites', on(onlyStars))}</div>
      <input class="filter" type="search" placeholder="Find in notes" aria-label="Find in notes" data-filter value="${esc(filter)}">
      <div class="entries">${
        notes
          .map(
            ({
              n,
              i,
            }) => `<div class="entry">${button('note:' + i, `<small>${esc(n.tag)}</small><b>${esc(n.name)}</b>`, '', 'entry-open')}
        ${icon('star:' + i, 'star', 'Favorite ' + n.name, on(n.star))}</div>`
          )
          .join('') || '<p>No matching entries.</p>'
      }</div>
      ${actions(main('newNote', 'New note', 'plus'), action('history', 'History', 'history'))}`;
    }
    const item = s.items[id];
    if (!item) return '';
    return item.type === 'count'
      ? row('Quantity', stepper(id, item.quantity, -9999, 9999, 1))
      : `<form data-form="custom:${id}"><textarea name="body" aria-label="Note text" maxlength="600">${esc(drafts.get(id)?.body ?? item.text)}</textarea><button class="btn primary">Save</button></form>`;
  }
  function drawWindows() {
    const host = $('#windows');
    const saved = {};
    for (const el of $$('.window')) saved[el.dataset.id] = el.scrollTop;
    host.innerHTML = hidden
      ? ''
      : (small() ? windows.slice(-1) : windows)
          .map(({ id, x, compact }) => {
            const [title, kind, glyph] = meta[id];
            return `<section data-id="${id}" class="window panel ${chosen === id ? 'active' : ''}" aria-label="${esc(title)}">
     <header data-grab="${id}">${g(glyph, 19)}<div><small>${kind}</small><h2>${esc(title)}</h2></div>
       ${icon('pin:' + id, 'bookmark', pinned[id] ? 'Unpin reading' : 'Pin reading to screen', on(pinned[id]))}
       ${icon('compact:' + id, compact ? 'chevron-down' : 'chevron-up', compact ? 'Expand' : 'Collapse')}
       ${end('close:' + id)}
     </header>
     ${
       compact
         ? ''
         : `<div class="inner">${contents(id)}</div><footer>${action('frame:' + id, 'Frame', 'focus')}
      ${action('layout:' + id, 'Arrange', 'move')}${icon('context:' + id, 'ellipsis', 'More actions')}</footer>`
     }
   </section>`;
          })
          .join('');
    for (const el of $$('.window')) el.scrollTop = saved[el.dataset.id] || 0;
    position();
  }
  function openWindow(id) {
    if (!Object.hasOwn(meta, id)) return;
    panel = menu = '';
    hidden = false;
    mode = 'orbit';
    const obj = active(id);
    obj.visible = true;
    chosen = id;
    const existing = windows.findIndex((w) => w.id === id);
    if (existing !== -1) {
      const old = windows.splice(existing, 1)[0];
      old.compact = false;
      windows.push(old);
    } else {
      if (windows.length >= 3) windows.shift();
      const n = windows.length;
      const fixed = place === 'flux' || n > 0;
      windows.push({
        id,
        x: fixed ? innerWidth - (place === 'flux' ? 416 : 360) - 24 * n : undefined,
        y: fixed ? 96 + n * 47 : undefined,
      });
    }

    const p = project(obj.localToWorld(obj.userData.anchor.clone()));
    if (p.x < 0 || p.x > innerWidth || p.y < 0 || p.y > innerHeight) frameObject(id);
  }
  function closeWindow(id) {
    const index = windows.findIndex((w) => w.id === id);
    if (index !== -1) windows.splice(index, 1);
    chosen = windows.at(-1)?.id || null;
  }
  function toolPanel() {
    const host = $('#tools');
    const scroll = host.firstChild?.scrollTop;
    if (hidden || !panel) {
      host.innerHTML = '';
      return;
    }
    const head = (title) => `<header><h2>${title}</h2>${end('dismiss')}</header>`;
    const nodes = Object.entries(meta)
      .map(
        ([
          id,
          [name, kind, ic],
        ]) => `<div class="object-row ${chosen === id ? 'on' : ''}">${button('select:' + id, g(ic, 16) + esc(name), '', 'object-name')}
   ${icon('show:' + id, active(id).visible ? 'eye' : 'circle', active(id).visible ? 'Hide in space' : 'Show in space')}</div>`
      )
      .join('');
    const obj = active(chosen);
    let html = '';
    if (panel === 'edit') {
      const coord = (axis, key, value, min, max, step) =>
        `<label class="coord"><span>${axis}</span>${range(key, value, min, max, step)}<output>${Number(value.toFixed(2))}</output></label>`;
      const props = obj
        ? `<section class="transform"><div class="row"><h3>${esc(meta[chosen][0])}</h3>${icon('frame:' + chosen, 'focus', 'Frame selected')}</div>
    <p>Drag the object to move it. Shift-drag to lift.</p>
    ${coord('X', 'x', obj.position.x, -10, 10, 0.1) + coord('Z', 'z', obj.position.z, -8, 8, 0.1) + coord('Height', 'y', obj.position.y, -2, 7, 0.05)}
    ${coord('Turn', 'yaw', (obj.rotation.y * 180) / Math.PI, -180, 180, 1) + coord('Scale', 'size', obj.scale.x, 0.35, 2.5, 0.05)}
    ${actions(action('resetObject', 'Reset', 'rotate-ccw'), action('open:' + chosen, 'Inspect', 'arrow-up-right'))}</section>`
        : '';
      html = `<header><h2>Edit space</h2>${small() ? action('place', 'Move in 3D', 'move') : ''}${end('dismiss')}</header><div class="inner">${actions(main('add', 'Add Sand', 'plus'), action('layoutUndo', 'Undo move', 'rotate-ccw'))}
    ${props}<h3>In this space</h3>${nodes}
    <p>Hiding a Sand keeps its record.</p></div>`;
    } else if (panel === 'history') {
      html = head('History') + '<ol>' + log.map((t) => '<li>' + esc(t) + '</li>').join('') + '</ol>';
    } else {
      const note = s.notes[noteIndex];
      const draft = drafts.get(note || 'new') || note;
      html =
        head(note ? 'Edit note' : 'New note') +
        `<form data-form="note" class="inner">
     <input name="name" maxlength="50" required placeholder="Title" aria-label="Title" value="${esc(draft?.name || '')}">
     <textarea name="body" placeholder="Write a note…" aria-label="Note" maxlength="1400">${esc(draft?.body || '')}</textarea>
     <div class="row"><p>${g('lock-keyhole', 15)} Private field notes</p>
     ${note ? '<div>' + icon('note:' + ((noteIndex + s.notes.length - 1) % s.notes.length), 'chevron-left', 'Previous page') + icon('note:' + ((noteIndex + 1) % s.notes.length), 'chevron-right', 'Next page') + '</div>' : ''}</div>
     <div class="actions"><button class="btn primary">Save</button>${action('open:collection', 'All notes', 'book-open')}</div>
     </form>`;
    }
    host.innerHTML = `<aside class="panel ${panel}">${html}</aside>`;
    if (scroll && panel === 'edit') host.firstChild.scrollTop = scroll;
    if (panel === 'edit' && small() && collapsed) {
      host.innerHTML = `<nav class="glass moving">${action('expandEdit', 'Edit space', 'sliders-horizontal')}${main('dismiss', 'Done', 'check')}</nav>`;
    }
  }

  function popup() {
    const host = $('#popup');
    if (!menu || hidden) {
      host.innerHTML = '';
      return;
    }
    const title = (name) => `<header><h2>${name}</h2>${end('cancel')}</header>`;
    const entry = (cmd, icon, text, key = '') =>
      button(cmd, g(icon, 17) + `<span>${esc(text)}</span><small>${esc(key)}</small>`, '', 'entry-command');
    let body = '';
    if (menu === 'wheel') {
      body = wheelItems();
    } else if (menu === 'context' && chosen) {
      body =
        title(esc(meta[chosen][0])) +
        entry('open:' + chosen, meta[chosen][2], 'Inspect') +
        entry('frame:' + chosen, 'focus', 'Frame object') +
        entry('pin:' + chosen, 'bookmark', pinned[chosen] ? 'Unpin reading' : 'Pin reading') +
        entry('layout:' + chosen, 'move', 'Edit placement', 'E') +
        entry('show:' + chosen, 'eye', 'Hide in space');
    } else if (menu === 'places') {
      body =
        title('3D desktops') +
        Object.entries(presets)
          .map(
            ([key, [name, desc]]) =>
              `<a class="entry-command ${on(key === place)}" href="${key}.html">${g(key === place ? 'check' : 'arrow-up-right', 16)}<span>${name}</span><small>${desc}</small></a>`
          )
          .join('') +
        `<a class="entry-command" href="index.html">${g('layout-grid', 16)}All directions</a>`;
    } else if (menu === 'add') {
      body =
        title('Add a Sand') +
        `<form data-form="add" class="inner">
    <label>Type<select name="type" aria-label="Sand type"><option value="note">Text note</option><option value="count">Quantity</option></select></label>
    <input data-first name="name" required maxlength="36" placeholder="Give it a name" aria-label="Sand name">
    <textarea name="body" placeholder="Write a note…" maxlength="600" aria-label="Text"></textarea>
    <p>Place it in this workspace. Drag it to move it.</p><button class="btn primary">Place in space</button>
   </form>`;
    } else if (menu === 'search') {
      body =
        `<header>${g('search', 18)}<input type="search" data-first aria-label="Find" placeholder="Find an object or action…">${end('cancel')}</header><div class="results">` +
        Object.entries(meta)
          .map(([id, [name, kind, ic]]) => entry('open:' + id, ic, name, kind))
          .join('') +
        entry('add', 'plus', 'Add a Sand', 'A') +
        entry('edit', 'pencil', 'Edit layout', 'E') +
        entry('home', 'focus', 'Fit workspace', 'Home') +
        entry('flat', 'layers-2', view.flat ? 'Return to 3D' : 'Top view', '2') +
        entry('history', 'history', 'History') +
        entry('help', 'help', 'Controls', '?') +
        '</div>';
    } else {
      body =
        title('In this space') +
        `<div class="inner">
    <p>Explore a sample rooftop garden. Select the tank, garden, automation, transfer or journal to work on it.</p>
    ${[
      ['Orbit', 'Drag the background'],
      ['Pan', 'Shift + drag'],
      ['Zoom', 'Wheel or pinch'],
      ['Frame', 'Double-click an object'],
      ['Actions', 'Right-click an object'],
      ['Pin a reading', 'Bookmark in inspector'],
      ['Move a reading', 'Drag its label'],
      ['Place an object', 'E, then drag'],
      ['Find', '/'],
      ['Hide controls', 'F'],
      ['Return home', 'Home'],
    ]
      .map(([a, b]) => row(a, '<small>' + b + '</small>'))
      .join('')}
    <p>All changes stay in this tab. Switching desktops or reloading resets this example.</p>
   </div>`;
    }
    host.innerHTML = `<div class="veil ${menu}" data-shade><section role="dialog" aria-label="${menu}" class="panel dialog">${body}</section></div>`;
    const dialog = host.querySelector('.dialog');
    if (menu === 'wheel') {
      dialog.style.left =
        clamp(menuXY.x - dialog.offsetWidth * 0.5, 5, innerWidth - dialog.offsetWidth - 5) + 'px';
      dialog.style.top =
        clamp(menuXY.y - dialog.offsetHeight * 0.5, 5, innerHeight - dialog.offsetHeight - 5) + 'px';
    }
    if (menu === 'context' && menuXY && !small()) {
      dialog.style.position = 'absolute';
      dialog.style.left = clamp(menuXY.x, 12, innerWidth - dialog.offsetWidth - 12) + 'px';
      dialog.style.top = clamp(menuXY.y, 12, innerHeight - dialog.offsetHeight - 12) + 'px';
    }
    host.querySelector('[data-first]')?.focus();
  }
  function refresh() {
    if (preview.playing && !timer) timer = setInterval(tick, 1400);
    if (!preview.playing && timer) {
      clearInterval(timer);
      timer = null;
    }
    root.dataset.tool = panel;
    root.classList.toggle('inspecting', !!windows.length && !hidden);
    root.classList.toggle('simulating', !!preview.start);
    if (panel !== 'edit') collapsed = false;
    shell();
    toolPanel();
    cameraUpdate();
    markers();
    drawWindows();
    popup();
    updateScene();
  }
  function layoutSnapshot() {
    return [...objects].map(([id, node]) => [
      id,
      ...node.position.toArray(),
      node.rotation.y,
      node.scale.x,
      node.visible,
    ]);
  }
  function savePlacement() {
    arrangementUndo.push(layoutSnapshot());
    if (arrangementUndo.length > 30) arrangementUndo.shift();
  }
  function undoPlacement() {
    const changes = arrangementUndo.pop();
    if (!changes) {
      message('No earlier placement');
      return;
    }
    for (const [id, x, y, z, yaw, size, visible] of changes) {
      const n = active(id);
      n.position.set(x, y, z);
      n.rotation.y = yaw;
      n.scale.setScalar(size);
      n.visible = visible;
    }
  }
  function newObject(name, type, text) {
    const id = 'sand' + objects.size;
    Records.register(id, name, type, text);
    const p = ground(innerWidth * (small() ? 0.5 : 0.65), innerHeight * 0.64, 0.6) || view.aim;
    const node = object(id, p.x, Math.max(1, p.y), p.z, [0, 0.58, 0]);
    Spatial.block(node, place === 'flux' ? '#144250' : '#f1d693', 2.28, 1.44, 0.081, 0, 0.05, 0, 0.04);
    const image = Spatial.texture(640, 384, (ctx, w, h) => {
      const dark = place === 'flux';
      ctx.fillStyle = dark ? '#11303c' : '#fff0b8';
      ctx.fillRect(0, 0, w, h);
      ctx.fillStyle = dark ? '#a2eff7' : '#493923';
      ctx.font = '600 45px Geist';
      ctx.fillText(name, 38, 78, 550);
      ctx.font = '35px Geist';
      let line = '',
        y = 150;
      for (const word of text.split(/\s+/)) {
        if (ctx.measureText(line + ' ' + word).width > 560 && line) {
          ctx.fillText(line, 38, y, 560);
          line = '';
          y += 49;
        }
        if (y < 364) line += (line ? ' ' : '') + word;
        else break;
      }
      if (y < 364) ctx.fillText(line, 38, y, 560);
    });
    Spatial.printed(node, image, 2.23, 1.39, 0, 0.05, 0.044, true, true);
    node.rotation.x = -0.37;
    node.rotation.y = view.yaw;
    node.userData.home = [p.x, 1, p.z, node.rotation.y];
    node.userData.sheet = image;
    if (type === 'count') {
      const ctx = image.image.getContext('2d');
      ctx.font = '100px Geist';
      ctx.fillText('0', 40, 272);
    }
    chosen = id;
    panel = 'edit';
    collapsed = small();
    mode = 'drag';
    windows.splice(0);
    message(small() ? 'Drag to place · Done to finish' : 'Drag to place · Esc to finish');
  }
  function updateSheet(id) {
    const item = s.items[id],
      map = active(id).userData.sheet,
      ctx = map.image.getContext('2d');
    ctx.fillStyle = place === 'flux' ? '#11303c' : '#fff0b8';
    ctx.fillRect(0, 100, 640, 284);
    ctx.fillStyle = place === 'flux' ? '#a2eff7' : '#493923';
    if (item.type === 'count') {
      ctx.font = '100px Geist';
      ctx.fillText(item.quantity, 40, 270);
    } else {
      ctx.font = '35px Geist';
      let row = '',
        y = 150;
      for (const word of item.text.split(/\s+/)) {
        if (ctx.measureText(row + ' ' + word).width > 560 && row) {
          ctx.fillText(row, 38, y, 560);
          row = '';
          y += 49;
        }
        if (y >= 364) break;
        row += (row ? ' ' : '') + word;
      }
      if (row) ctx.fillText(row, 38, y, 560);
    }
    map.needsUpdate = true;
  }
  function number(key) {
    return key in preview ? preview[key] : (s.items[key]?.quantity ?? s[key]);
  }
  function change(key, val) {
    if (!Number.isFinite(val)) return;
    const n = Math.round(val);
    if (key === 'water') stockChange(n);
    if (key === 'amount') s.amount = clamp(n, 10, 500);
    if (key === 'threshold')
      commit(
        'Refill threshold set to ' + clamp(n, 10, 490) + ' L',
        () => (s.threshold = clamp(n, 10, 490))
      );
    if (key === 'day') {
      preview.playing = false;
      Records.step(n);
    }
    if (key === 'rain' || key === 'usage') preview[key] = clamp(n, 0, 120);
    if (s.items[key]) {
      commit('Changed ' + meta[key][0], () => (s.items[key].quantity = clamp(n, -9999, 9999)));
      updateSheet(key);
    }
  }
  function placement(key, n) {
    const node = active(chosen);
    if (axis.includes(key)) node.position[key] = n;
    if (key === 'size') node.scale.setScalar(n);
    if (key === 'yaw') node.rotation.y = (n * Math.PI) / 180;
  }
  function openLayout(id) {
    windows.splice(0);
    mode = 'drag';
    chosen = id || chosen || 'world';
    panel = 'edit';
    active(chosen).visible = true;
  }
  function tick() {
    if (!preview.playing || gesture || menu || document.activeElement?.matches('input,textarea,select'))
      return;
    Records.step(preview.day + 1);
    refresh();
  }
  function dispatch(value, element) {
    const [key, id] = value.split(':');
    const windowState = windows.find((w) => w.id === id);
    const oldMenu = menu;
    menu = '';
    switch (key) {
      case 'open':
        openWindow(id);
        break;
      case 'close':
        closeWindow(id);
        break;
      case 'compact':
        windowState.compact = !windowState.compact;
        break;
      case 'places':
      case 'search':
      case 'add':
      case 'help':
        menu = key;
        break;
      case 'cancel':
        break;
      case 'context': {
        chosen = id;
        menu = 'context';
        const b = element.getBoundingClientRect();
        menuXY = { x: b.left, y: b.bottom };
        break;
      }
      case 'history':
        panel = panel === 'history' ? '' : 'history';
        mode = 'orbit';
        break;
      case 'place':
        collapsed = true;
        break;
      case 'expandEdit':
        collapsed = false;
        break;
      case 'edit':
        if (panel === 'edit' && collapsed) collapsed = false;
        else if (panel === 'edit') {
          panel = '';
          mode = 'orbit';
          chosen = null;
        } else openLayout();
        break;
      case 'layout':
      case 'select':
        openLayout(id);
        break;
      case 'layoutUndo':
        undoPlacement();
        break;
      case 'dismiss':
        panel = '';
        mode = 'orbit';
        chosen = windows.at(-1)?.id || null;
        break;
      case 'resetObject': {
        savePlacement();
        const obj = active(chosen),
          [x, y, z, a] = obj.userData.home;
        obj.position.set(x, y, z);
        obj.scale.setScalar(1);
        obj.rotation.y = a;
        break;
      }
      case 'show': {
        savePlacement();
        const obj = active(id);
        obj.visible = !obj.visible;
        if (!obj.visible) {
          closeWindow(id);
          delete pinned[id];
        }
        message(obj.visible ? 'Object shown' : 'Hidden · restore in Edit', 'layoutUndo');
        break;
      }
      case 'pin': {
        if (pinned[id]) delete pinned[id];
        else {
          const rect = $('[data-tag="' + id + '"]')?.getBoundingClientRect();
          pinned[id] = { x: rect?.x || 22, y: rect?.y || 100 };
          message('Reading pinned · drag it anywhere');
        }
        break;
      }
      case 'hide':
        hidden = !hidden;
        $('#message').className = '';
        break;
      case 'labels':
        labels = !labels;
        break;
      case 'home':
        home();
        break;
      case 'frame':
        frameObject(id);
        break;
      case 'pan':
        mode = mode === 'pan' ? 'orbit' : 'pan';
        if (panel === 'edit') panel = '';
        break;
      case 'flat':
        view.flat = !view.flat;
        cameraUpdate();
        break;
      case 'zoomIn':
        zoom(1.25);
        break;
      case 'zoomOut':
        zoom(0.8);
        break;
      case 'dec':
      case 'inc':
        change(id, number(id) + (key === 'inc' ? 1 : -1) * (s.items[id] ? 1 : 10));
        break;
      case 'toggleRule':
        commit(
          s.enabled ? 'Paused the refill rule' : 'Enabled the refill rule',
          () => (s.enabled = !s.enabled)
        );
        message(s.enabled ? (s.alert ? 'Reminder added' : 'Rule running') : 'Rule paused', 'undo');
        break;
      case 'advance': {
        if (s.amount > s.water && s.stage !== 3) {
          message('There is not enough water in the tank');
          break;
        }
        const next = (s.stage + 1) % 4;
        const description = [
          'Opened a new transfer',
          'Proposed ' + s.amount + ' L to Lia',
          'Lia agreed to ' + s.amount + ' L',
          'Delivered ' + s.amount + ' L to Lia',
        ][next];
        commit(description, () => {
          s.stage = next;
          if (next === 3) s.water -= s.amount;
        });
        message(description, 'undo');
        break;
      }
      case 'cancelOffer':
        commit('Withdrew proposal', () => (s.stage = 0));
        break;
      case 'play':
        if (!preview.start || preview.day === 7) {
          Records.resetPreview();
          Records.step(0);
        }
        preview.playing = !preview.playing;
        break;
      case 'step':
        preview.playing = false;
        Records.step((preview.day + 1) % 8);
        break;
      case 'day':
        preview.playing = false;
        Records.step(Number(id));
        break;
      case 'exitSim':
        Records.resetPreview();
        break;
      case 'note':
      case 'newNote':
        noteIndex = key === 'note' ? Number(id) : -1;
        panel = 'journal';
        if (noteIndex >= 0) Garden.page = noteIndex;
        if (small()) windows.splice(0);
        break;
      case 'star':
        s.notes[id].star = !s.notes[id].star;
        break;
      case 'stars':
        onlyStars = !onlyStars;
        break;
      case 'undo':
        if (Records.undo()) {
          for (const k of Object.keys(s.items)) updateSheet(k);
          message('Change undone');
        }
        break;
    }
    if (key === 'layoutUndo') $('#message').className = '';
    refresh();
    if (oldMenu && menu === '') canvas.focus({ preventScroll: true });
  }

  // HTML controls use the same commands as direct hits in the 3D view.
  const root = $('#desktop');
  function limitPoint(value) {
    const tank = active('stock');
    const point = v(-1.14, 0, 0).applyQuaternion(camera.quaternion);
    point.y = 0.31 + (3.02 * value) / 500;
    point.multiplyScalar(tank.scale.x).add(tank.position);
    return project(point);
  }
  function wheel(id, x, y) {
    menuXY = { x, y };
    chosen = id;
    menu = 'wheel';
    refresh();
  }
  function wheelItems() {
    const choices = {
      stock: ['open:transfer', 'arrow-right-left', 'Transfer'],
      rule: ['toggleRule', s.enabled ? 'pause' : 'play', s.enabled ? 'Pause' : 'Enable'],
      world: ['step', 'move-right', 'Step a day'],
      collection: ['newNote', 'plus', 'New note'],
      transfer: ['open:stock', 'waves', 'Stock'],
    };
    const [name, kind, ic] = meta[chosen];
    return (
      [
        ['open:' + chosen, ic, 'Inspect'],
        choices[chosen] || ['home', 'focus', 'Home'],
        ['layout:' + chosen, 'move', 'Arrange'],
        ['pin:' + chosen, 'bookmark', pinned[chosen] ? 'Unpin' : 'Pin'],
        ['frame:' + chosen, 'focus', 'Frame'],
      ]
        .map(([cmd, icon, caption]) =>
          button(cmd, g(icon, 20) + '<span>' + caption + '</span>', '', 'satellite')
        )
        .join('') +
      button('cancel', g('x', 14) + '<span>' + esc(name) + '</span>', 'Close ' + kind, 'wheel-center')
    );
  }
  let gesture = null,
    skipClick = false;
  const touches = new Map();
  let startSpan = 0;
  function choose(id) {
    if (!id) {
      if (panel === 'edit') return;
      windows.length = 0;
      chosen = null;
      panel = '';
      refresh();
      return;
    }
    dispatch((panel === 'edit' ? 'layout:' : 'open:') + id);
  }
  root.addEventListener('click', (event) => {
    if (skipClick && event.detail) {
      skipClick = false;
      return;
    }
    if (event.target.hasAttribute('data-shade')) {
      dispatch('cancel');
      return;
    }
    const button = event.target.closest('[data-do]');
    if (!button) return;
    if (button.closest('.tag') && button.matches('.readout')) choose(button.closest('.tag').dataset.tag);
    else dispatch(button.dataset.do, button);
  });
  root.addEventListener('submit', (event) => {
    event.preventDefault();
    const form = event.target;
    if (!form.dataset.form) return;
    const [type, id] = form.dataset.form.split(':');
    const data = Object.fromEntries(new FormData(form));
    const name = data.name?.trim();
    if (data.name !== undefined && !name) {
      form.elements.namedItem('name').focus();
      return;
    }
    if (type === 'add') {
      menu = '';
      newObject(name, data.type, data.body);
    } else if (type === 'note') {
      const note = s.notes[noteIndex];
      drafts.delete(note || 'new');
      commit((note ? 'Edited ' : 'Added ') + name, () => {
        if (note) Object.assign(note, { name, body: data.body });
        else s.notes.unshift({ name, body: data.body, tag: 'Journal' });
      });
      Garden.page = noteIndex >= 0 ? noteIndex : 0;
      message('Note saved', 'undo');
      filter = '';
      onlyStars = false;
      openWindow('collection');
    } else {
      drafts.delete(id);
      commit('Updated ' + meta[id][0], () => (s.items[id].text = data.body));
      updateSheet(id);
      message('Text saved', 'undo');
    }
    refresh();
  });
  root.addEventListener('input', (event) => {
    const el = event.target;
    if (el.form && el.form.dataset.form !== 'add') {
      const id = el.form.dataset.form.split(':')[1] || s.notes[noteIndex] || 'new';
      drafts.set(id, Object.fromEntries(new FormData(el.form)));
    }
    if (el.hasAttribute('data-filter')) {
      filter = el.value;
      const tmp = document.createElement('div');
      tmp.innerHTML = contents('collection');
      $('.entries').replaceWith(tmp.querySelector('.entries'));
      position();
    }
    if (el.matches('.search input')) {
      const query = el.value.toLowerCase().trim();
      for (const cmd of $$('.results .entry-command'))
        cmd.hidden = !cmd.textContent.toLowerCase().includes(query);
    }
    if (el.type !== 'range') return;
    const key = el.dataset.change;
    if (el.closest('.coord')) {
      if (!el.dataset.moving) {
        savePlacement();
        el.dataset.moving = 1;
      }
      el.parentNode.querySelector('output').value = el.value;
      placement(key, el.valueAsNumber);
      updateScene();
    } else if (key === 'day') {
      change(key, el.valueAsNumber);
      updateScene();
      markers();
      $('.sim-name').textContent = 'Day ' + preview.day + ' / 7';
      $('.hint').textContent = 'Simulation copy · ' + projected().water + ' L on day ' + preview.day;
    } else {
      el.closest('.window').querySelector('input[type="number"]').value = el.value;
      if (!preview.start) {
        cancelAnimationFrame(transition);
        displayed = { ...actual(), [key]: el.valueAsNumber };
        Garden.update(displayed);
        invalidate();
      }
    }
  });
  root.addEventListener('change', (event) => {
    const el = event.target;
    if (el.name === 'type') {
      el.form.elements.namedItem('body').hidden = el.value === 'count';
      return;
    }
    if (!el.dataset.change) return;
    if (el.closest('.coord')) {
      delete el.dataset.moving;
      return;
    }
    change(el.dataset.change, el.valueAsNumber);
    // Allow blur to deliver its pending click before replacing the control.
    if (el.type === 'number') {
      setTimeout(() => {
        if (el.isConnected && !document.activeElement.matches('input,textarea,select')) refresh();
      }, 130);
      return;
    }
    refresh();
  });
  function cursor(id) {
    if (hover === id) return;
    hover = id;
    canvas.style.cursor = id ? (mode === 'drag' ? 'move' : 'pointer') : '';
    for (const tag of $$('.tag')) tag.classList.toggle('hover', tag.dataset.tag === id);
  }
  function distance() {
    const [a, b] = touches.values();
    return Math.max(1, Math.hypot(a.x - b.x, a.y - b.y));
  }
  root.addEventListener('pointerdown', (e) => {
    skipClick = false;
    const x = e.clientX,
      y = e.clientY;
    if (e.button === 2 || e.target.closest('a,.ic,input,textarea,select')) return;
    const tag = e.target.closest('.tag'),
      header = e.target.closest('[data-grab]');
    if (e.target.closest('.limit')) {
      gesture = { kind: 'limit', x, y };
      e.target.closest('.limit').setPointerCapture(e.pointerId);
      return;
    }
    if (tag || header) {
      const node = tag || header.parentNode;
      const rect = node.getBoundingClientRect();
      gesture = {
        kind: tag ? 'tag' : 'window',
        x,
        y,
        id: tag ? tag.dataset.tag : header.dataset.grab,
        left: rect.left,
        top: rect.top,
      };
      if (header) header.setPointerCapture(e.pointerId);
      else tag.querySelector('.readout').setPointerCapture(e.pointerId);
      return;
    }
    if (e.target !== canvas) return;
    canvas.setPointerCapture(e.pointerId);
    touches.set(e.pointerId, { x, y });
    if (touches.size >= 2) {
      startSpan = distance();
      gesture = { kind: 'pinch', size: view.size };
      return;
    }
    const id = hit(x, y);
    const move = panel === 'edit' && id && e.button === 0;
    let kind = move
      ? e.shiftKey
        ? 'lift'
        : 'drag'
      : e.shiftKey || mode === 'pan' || e.button === 1
        ? 'pan'
        : 'orbit';
    if (kind === 'orbit' && id && !hidden) {
      if (place === 'canopy' && id === 'stock' && active('transfer').visible) kind = 'handoff';
      if (
        place === 'flux' &&
        id === 'stock' &&
        !preview.start &&
        !view.flat &&
        hit(x, y, true)?.userData.limit
      )
        kind = 'limit';
      if (place === 'keepsake' && id === 'rule' && hit(x, y, true)?.userData.switch) kind = 'switch';
      if (place === 'keepsake' && id === 'collection') kind = 'book';
    }
    const origin = move ? active(id).position.clone() : view.aim.clone();
    gesture = { kind, id, x, y, origin, point: ground(x, y, origin.y), yaw: view.yaw, pitch: view.pitch };
  });
  root.addEventListener('pointermove', (e) => {
    const x = e.clientX,
      y = e.clientY;
    if (!gesture) {
      if (e.target === canvas && e.pointerType === 'mouse') cursor(hit(x, y));
      return;
    }
    const d = gesture;
    if (touches.has(e.pointerId)) touches.set(e.pointerId, { x, y });
    if (d.kind === 'pinch') {
      view.size = clamp((d.size * distance()) / startSpan, 0.4, 7);
      cameraUpdate();
      return;
    }
    const dx = x - d.x,
      dy = y - d.y;
    if (!d.moved && Math.hypot(dx, dy) < 5) return;
    const moving = d.kind === 'drag' || d.kind === 'lift';
    if (moving && !d.moved) {
      chosen = d.id;
      savePlacement();
      markers();
    }
    d.moved = true;
    if (d.kind === 'handoff') {
      const onTruck =
        hit(x, y) === 'transfer' || document.elementFromPoint(x, y)?.closest('[data-tag="transfer"]');
      const chip = $('[data-tag=transfer]');
      chip?.classList.toggle('selected', !!onTruck);
      d.ready = !!onTruck;
      $('#leaders').innerHTML =
        `<path class="handoff" d="M${d.x} ${d.y}Q${x} ${Math.min(y, d.y) - 72} ${x} ${y}"/><circle cx="${x}" cy="${y}" r="5"/>`;
      $('.hint').textContent = onTruck
        ? 'Release to review the transfer'
        : 'Drop on the cart to prepare a transfer';
    } else if (d.kind === 'limit') {
      const height = Math.max(100, limitPoint(0).y - limitPoint(500).y);
      d.threshold = clamp(5 * Math.round((s.threshold - (dy * 500) / height) / 5), 10, 490);
      const output = $('.limit b');
      if (output) output.textContent = d.threshold + ' L';
      Garden.update({ ...actual(), threshold: d.threshold });
      invalidate();
    } else if (d.kind === 'tag') {
      pinned[d.id] = { x: d.left + dx, y: d.top + dy };
      position();
    } else if (d.kind === 'window') {
      if (small()) return;
      const state = windows.find((s) => s.id === d.id);
      state.x = d.left + dx;
      state.y = d.top + dy;
      const el = $('[data-id="' + d.id + '"]');
      el.style.zIndex = 7;
      position();
    } else if (moving) {
      const obj = active(chosen);
      if (d.kind === 'drag') {
        const next = ground(x, y, d.origin.y);
        if (next && d.point) obj.position.copy(d.origin).add(next).sub(d.point);
      } else obj.position.y = clamp(d.origin.y - (dy * sizing()) / view.size / innerHeight, -2, 7);
      toolPanel();
      updateScene();
    } else if (d.kind === 'pan' || view.flat) {
      const prev = ground(d.x, d.y, d.origin.y),
        next = ground(x, y, d.origin.y);
      if (prev && next) view.aim.copy(d.origin).add(prev).sub(next);
      cameraUpdate();
    } else {
      view.yaw = d.yaw - dx * 0.007;
      view.pitch = clamp(d.pitch + dy * 0.006, 0.14, 1.55);
      cameraUpdate();
    }
  });
  function release(e) {
    touches.delete(e.pointerId);
    const d = gesture;
    if (!d) return;
    gesture = null;
    if (e.type === 'pointercancel') {
      refresh();
      return;
    }
    if (d.moved) {
      skipClick = true;
      if (d.kind === 'limit') {
        change('threshold', d.threshold);
        message('Refill below ' + s.threshold + ' L' + (s.enabled ? '' : ' · Rule paused'), 'undo');
        refresh();
      }
      if (d.kind === 'handoff') {
        if (d.ready) openWindow('transfer');
        refresh();
      }
      if (d.kind === 'tag') {
        markers();
        message('Pinned · drag to reposition');
      }
      if (d.kind === 'window') {
        const i = windows.findIndex((w) => w.id === d.id);
        if (i !== -1) {
          windows.push(windows.splice(i, 1)[0]);
          chosen = d.id;
          refresh();
        }
      }
    } else if (e.target === canvas && e.button === 0 && d.kind !== 'pinch' && !hidden) {
      if (d.kind === 'switch' && !preview.start) dispatch('toggleRule');
      else if (d.kind === 'book') {
        Garden.page = Math.max(0, Garden.page);
        dispatch('note:' + Garden.page);
      } else if (place === 'lumen' && d.id && panel !== 'edit') wheel(d.id, e.clientX, e.clientY);
      else choose(d.id);
    }
  }
  root.addEventListener('pointerup', release);
  root.addEventListener('pointercancel', release);
  canvas.addEventListener('pointerleave', () => cursor(''));
  canvas.addEventListener('dblclick', (e) => {
    const id = hit(e.clientX, e.clientY);
    if (id) frameObject(id);
    else home();
  });
  canvas.addEventListener(
    'wheel',
    (e) => {
      e.preventDefault();
      zoom(Math.exp(-clamp(e.deltaY * (e.deltaMode ? 18 : 1), -240, 240) * 0.0016));
    },
    { passive: false }
  );
  root.addEventListener('contextmenu', (e) => {
    const tag = e.target.closest('.tag');
    if (!tag && e.target !== canvas) return;
    e.preventDefault();
    const id = tag?.dataset.tag || hit(e.clientX, e.clientY);
    if (!id || hidden) return;
    chosen = id;
    menuXY = { x: e.clientX, y: e.clientY };
    menu = 'context';
    refresh();
  });
  window.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && e.target.matches('input[type=number]')) {
      e.preventDefault();
      e.target.blur();
      return;
    }
    if (e.key === 'Escape') {
      if (menu) dispatch('cancel');
      else if (hidden) dispatch('hide');
      else if (panel) dispatch('dismiss');
      else if (windows.length) dispatch('close:' + windows.at(-1).id);
      else {
        mode = 'orbit';
        chosen = null;
        refresh();
      }
      return;
    }
    if (menu === 'search' && e.key === 'Enter' && e.target.matches('input')) {
      e.preventDefault();
      $('.results .entry-command:not([hidden])')?.click();
      return;
    }
    if (e.target.matches('input,textarea,select') || menu) return;
    const key = e.key.toLowerCase();
    if (e.metaKey || e.ctrlKey) {
      if (key === 'k') {
        e.preventDefault();
        dispatch('search');
      }
      return;
    }
    if (panel === 'edit' && chosen && key.startsWith('arrow')) {
      e.preventDefault();
      savePlacement();
      const value = (e.shiftKey ? 0.5 : 0.1) * (key === 'arrowleft' || key === 'arrowup' ? -1 : 1);
      active(chosen).position[key === 'arrowleft' || key === 'arrowright' ? 'x' : 'z'] += value;
      toolPanel();
      updateScene();
      return;
    }
    const cmd = {
      '?': 'help',
      '/': 'search',
      f: 'hide',
      e: 'edit',
      a: 'add',
      l: 'labels',
      2: 'flat',
      home: 'home',
      '+': 'zoomIn',
      '=': 'zoomIn',
      '-': 'zoomOut',
    }[key];
    if (cmd && !e.repeat) {
      e.preventDefault();
      if (cmd !== 'hide') hidden = false;
      dispatch(cmd);
    }
  });
  let wasSmall = small();
  window.addEventListener('resize', () => {
    Spatial.size();
    if (small() !== wasSmall) {
      wasSmall = small();
      refresh();
    } else {
      cameraUpdate();
      position();
      if (menu === 'wheel' || menu === 'context') popup();
    }
  });
  cameraUpdate();
  const initial = location.hash.slice(1);
  if (initial === 'edit') openLayout('world');
  else if (Object.hasOwn(meta, initial)) openWindow(initial);
  refresh();
  document.fonts.ready.then(position);
})();
