const overlay = $('#overlay');
const fingerprint = () => JSON.stringify([page, settings(), sessions().toggles || {}]);
let toastTimer,
  returnTo = null,
  pattern = '',
  category = '',
  drag = null,
  stroke = null,
  camera = null;
function say(text, undo = null) {
  const node = $('#response');
  clearTimeout(toastTimer);
  undoAction = undo;
  node.innerHTML = E(text) + (undo ? button('undo', 'Undo', 'rotate-ccw') : '');
  toastTimer = setTimeout(
    () => {
      node.innerHTML = '';
    },
    undo ? 7500 : 3100
  );
}
function fail(msg) {
  const nodes = $$('.stage .warning[hidden], .stage .warning.error');
  if (!nodes.length) return say(msg);
  nodes.forEach((el) => {
    el.hidden = false;
    el.classList.add('error');
    $('span', el).textContent = msg;
  });
  nodes[0].scrollIntoView({ block: 'nearest' });
}
function dialog(title, inside, cls = '') {
  if (!overlay.open) returnTo = document.activeElement;
  overlay.className = 'dialog ' + cls;
  overlay.innerHTML = `<div class="dialog-header"><h2 id="heading">${E(title)}</h2>${bare('close', 'x', 'Close')}</div>${inside}`;
  if (!overlay.open) overlay.showModal();
  const focus = $('input[autofocus], button.primary', overlay);
  focus?.focus();
}
function close() {
  if (overlay.open) overlay.close();
  if (returnTo?.isConnected) returnTo.focus({ preventScroll: true });
}
function address(push = false) {
  const url = '#' + [nowEntry().id, style, page ? slugify(page) : 'base', side].filter(Boolean).join('/');
  if (location.hash !== url) history[push ? 'pushState' : 'replaceState'](null, '', url);
}
function readLocation() {
  document.activeElement?.blur();
  const [id, d, p, c] = location.hash.slice(1).split('/');
  current = catalogueData.find((e) => e.id === id || String(e.n) === id)?.n || 27;
  style = directions.includes(d) ? d : 'dusk';
  side = directions.includes(c) && c !== style ? c : '';
  page = p ? Object.keys(nowEntry().pages || {}).find((k) => slugify(k) === p) || '' : defaults(current);
  section = 0;
  panX = panY = 0;
  scale = 1;
  wide = false;
  close();
  paint();
  if (id === 'browse') browse();
}
function go(n, p = defaults(+n)) {
  document.activeElement?.blur();
  if (!item(n)) return;
  if (!isPanel() && +n !== current) previous = current;
  if (current !== +n) historyStack.push(current);
  current = +n;
  page = nowEntry().pages?.[p] ? p : '';
  section = 0;
  panX = panY = 0;
  scale = 1;
  wide = false;
  close();
  address(true);
  paint();
}
function nextPage(p) {
  if (p && !nowEntry().pages?.[p]) return inspectAction(p);
  page = p;
  section = 0;
  close();
  address(true);
  paint();
}
function setDesign(d) {
  if (side === d) side = style;
  style = d;
  address();
  paint();
}
// Resolve a field name to its page, including subpanels absent from the initial placement.
const searchable = catalogueData.flatMap((e) =>
  [['', e], ...Object.entries(e.pages || {})].map(([p, view]) => ({
    n: e.n,
    p,
    fields: view.rows.flatMap(([t, l], i) =>
      !l || ['group', 'window', 'label', 'row', 'tabs', 'list'].includes(t) ? [] : [{ l, i }]
    ),
  }))
);
function fieldMatches(q) {
  if (q.length < 2) return '';
  const seen = new Set(),
    hits = [];
  for (const { n, p, fields } of searchable) {
    if (category && item(n).group !== category) continue;
    for (const { l, i } of fields) {
      if (!queryText(l, q) || seen.has(n + '|' + l)) continue;
      seen.add(n + '|' + l);
      hits.push({ n, p, i, l });
    }
  }
  hits.sort(
    (a, b) => Number(b.l.toLowerCase() === q) - Number(a.l.toLowerCase() === q) || a.l.length - b.l.length
  );
  if (!hits.length) return '';
  return (
    sectionTitle('Matching controls') +
    hits
      .slice(0, 14)
      .map(
        ({ n, p, i, l }) =>
          `<button type="button" class="entry match" data-action="findField" ${attrs({ n, p, i, l })}>${I(item(n).icon, 17)}<span>${E(l)}<small>${E(item(n).name)}${p ? ' / ' + E(p) : ''}</small></span>${iconArrow()}</button>`
      )
      .join('')
  );
}
function revealField(d) {
  go(+d.n, d.p);
  const parts = makeParts();
  const index = parts.findIndex(
    (p) =>
      ['data-i', 'data-index', 'data-toggle'].some((a) => p.body.includes(a + '="' + d.i + '"')) ||
      p.body.includes('aria-label="' + E(d.l) + '"')
  );
  if (index >= 0) {
    section = index;
    (sessions().open ??= {})[index] = true;
    paint();
    const el = $$(
      '.stage:not(.original) .scroll input,.stage:not(.original) .scroll button,.stage:not(.original) .scroll textarea,.stage:not(.original) .scroll select'
    ).find(
      (el) =>
        el.getClientRects().length &&
        (el.getAttribute('aria-label') === d.l ||
          el.dataset.index === d.i ||
          el.dataset.toggle === d.i ||
          (el.dataset.action === 'native' && el.dataset.i === d.i))
    );
    if (el) {
      el.scrollIntoView({ block: 'center' });
      el.focus({ preventScroll: true });
      el.classList.add('located');
      el.addEventListener('blur', () => el.classList.remove('located'), { once: true });
      return;
    }
  }
  allControls();
  const box = $('.finder input', overlay);
  box.value = d.l;
  box.dispatchEvent(new Event('input', { bubbles: true }));
}
function entryMarkup(e) {
  return `<button class="entry ${current === e.n ? 'selected' : ''}" type="button" data-action="go" data-n="${e.n}">${I(e.icon, 18)}<span>${E(e.name)}${pattern && e.desc ? '<em>' + E(e.desc) + '</em>' : ''}</span><small>${E(e.group)}</small>${iconArrow()}</button>`;
}
function shelf() {
  const q = pattern.trim().toLowerCase();
  let visible = catalogueData.filter(
    (e) =>
      (!category || category === e.group) &&
      (!q || queryText(tokens(e), q) || queryText(e.rows.map((r) => r[1]).join(' '), q))
  );
  if (q)
    visible.sort(
      (a, b) =>
        Number(b.name.toLowerCase().startsWith(q)) - Number(a.name.toLowerCase().startsWith(q)) ||
        Number(queryText(tokens(b), q)) - Number(queryText(tokens(a), q))
    );
  const areas = [...new Set(visible.map((e) => e.area))];
  const matchedFields = fieldMatches(q);
  const named = visible.filter((e) => queryText(tokens(e), q));
  return (
    `<div class="found">${q ? 'Search across ' + entries.size + ' components' : visible.length + ' of ' + entries.size}</div>` +
    (!q && !category
      ? sectionTitle('Frequent tools') +
        `<div class="frequent">${nominal
          .slice(0, 8)
          .map((n) => jump(n))
          .join('')}</div>`
      : '') +
    (q
      ? named.map(entryMarkup).join('') +
        matchedFields +
        visible
          .filter((e) => !named.includes(e))
          .map(entryMarkup)
          .join('')
      : areas
          .map(
            (a) =>
              sectionTitle(a) +
              visible
                .filter((e) => e.area === a)
                .map(entryMarkup)
                .join('')
          )
          .join('')) +
    (!visible.length && !matchedFields
      ? note('Try a native control name or a shorter term.', 'search')
      : '')
  );
}
function browse() {
  dialog(
    'Find a component',
    `<div class="finder">${I('search', 18)}<input value="${E(pattern)}" aria-label="Search components and controls" autofocus placeholder="Name, action or field" type="search"><kbd>Esc</kbd></div>
 <div class="choices">${['', 'Sand', 'Castle', 'Built-in'].map((g) => button('category', g ? g + 's' : 'All', '', '' + (category === g ? 'active' : ''), { group: g })).join('')}</div>
 <div class="shelf">${shelf()}</div>`,
    'browser'
  );
  $('input', overlay).select();
}
function allControls() {
  const e = nowEntry(),
    native = [156, 159, 160, 161, 162, 163, 165, 168, 169, 170, 171, 172, 173].includes(e.n);
  const pages = ['', ...Object.keys(e.pages || {})];
  dialog(
    e.name,
    `<div class="meta">${e.desc ? '<p>' + E(e.desc) + '</p>' : ''}${E(e.group)} · ${e.w} × ${e.h} · ${native ? 'Source reconstruction' : 'Practice workspace'}<br>crates/${E(e.src)}</div>
 ${pages.length > 1 ? `<div class="choices">${pages.map((k) => button('page', k || baseName[current] || 'Initial', '', '' + (page === k ? 'active' : ''), { page: k })).join('')}</div>` : ''}
 <div class="finder">${I('search')}<input type="search" autofocus placeholder="Find a control by its original label" aria-label="Find a native control"></div>
 <div class="shelf">${actionPanel()}${note('Sizes are logical units from the sample placement or estimated for reconstructed controls.')}${rail(jump(151, 'Item controls'), jump(150, 'Item actions'))}</div>`,
    'controls'
  );
}
function guide() {
  dialog(
    'Exploring Lince',
    `<div class="sheet">
 ${note('Pick any Store entry or built-in surface. Compare a single draft across three designs. Select Native for the closest practice capture or a control list.')}
 ${directions
   .slice(0, 3)
   .map((d) => sectionTitle(options[d][0]) + note(options[d][2]))
   .join('')}
 ${sampleTable(
   ['Key', 'Action'],
   [
     ['/', 'Find a component'],
     ['[  ]', 'Previous or next component'],
     ['1 2 3 4', 'Change direction'],
     ['C', 'Compare'],
     ['F', 'Hide the study controls'],
     ['Esc', 'Close or return'],
     ['?', 'Show this guide'],
   ]
 )}
 ${note('Drag a title to move its window. In 3D, drag the canvas to orbit. Use the list icon to find every captured control, including those outside the first view.')}
 ${note('Local examples only. Hardware, remote connections, signing and computation stay in Lince. Native samples use recorded inputs. Reload to clear local changes.', 'lock-keyhole')}
 ${rail(button('reset', 'Reset samples', 'rotate-ccw'), button('picker', 'Browse all', 'search', 'primary'))}</div>`
  );
}
function inspectAction(l, explanation = '') {
  const native = rows()
    .map((r, i) => [r[1], valueAt(i), r[0]])
    .filter(
      ([k, v, t]) =>
        v && ['field', 'combo'].includes(t) && !/password|pairing code|secret|private key/i.test(k)
    );
  const context =
    explanation ||
    (/camera|audio|microphone|record wake|device/i.test(l)
      ? 'This action needs a device attached to Lince. This preview does not request device access.'
      : /upload|send|share|request|connect|invite/i.test(l)
        ? 'This action needs a connected Organ. Nothing leaves this local study.'
        : /open|browse|file|folder|save|export|import/i.test(l)
          ? 'Lince uses the local filesystem for this action. Your files are untouched.'
          : 'This action runs in the native application. The study keeps the current draft and shows the inputs in scope.');
  dialog(
    l,
    `<div class="sheet">${status(onPage() || nowEntry().name)}${note(context, 'lock-keyhole')}
 ${
   native.length
     ? sampleTable(
         ['Field', 'Draft'],
         native.map(([k, v]) => [k, String(v).slice(0, 120)])
       )
     : ''
 }
 ${rail(button('close', 'Back to draft', 'arrow-left', 'primary'), button('all', 'Inspect controls', 'list'))}</div>`
  );
}
function openCondition() {
  dialog(
    'Add a condition',
    `<div class="sheet menu-grid condition-choices">${item(167)
      .rows.slice(1)
      .map((r) => button('addCondition', r[1], '', 'option', { label: r[1] }))
      .join('')}</div>`
  );
  $('.condition-choices button').focus();
}
function addCondition(name) {
  if (current !== 27 || page) go(27, '');
  state().conditions.push([name, '', false]);
  state().live = false;
  section = 0;
  (sessions().open ??= {})[0] = true;
  close();
  paint();
  $('.stage:not(.original) [data-key="term-' + (state().conditions.length - 1) + '"]')?.focus();
}
function preserveResult() {
  const q = state();
  if (q.live) q.hits = matched();
}
function refreshLive() {
  const owner = current,
    p = page;
  if (local[27]?.live) {
    current = 27;
    page = '';
    preserveResult();
    current = owner;
    page = p;
  }
}
function saveRecord() {
  const s = state(),
    r = { ...s.edit };
  if (!r.title?.trim()) return fail('Enter a title for this Record.');
  if (!Number.isFinite(+r.qty)) return fail('Use a signed number for Quantity.');
  if (r.start && r.due && r.start > r.due) return fail('Due must be on or after Start.');
  r.qty = +r.qty;
  r.slug = r.slug?.trim() || slugify(r.title);
  if (records.some((a, i) => a.slug === r.slug && (s.isNew || i !== recordIndex)))
    return fail('This slug is already in use. Choose a different slug.');
  const before = [...records],
    i = recordIndex;
  if (s.isNew) {
    recordIndex = records.length;
    records.push(r);
  } else records[i] = r;
  s.isNew = false;
  s.edit = null;
  refreshLive();
  paint();
  say('Saved in the sample Cell.', () => {
    records = before;
    recordIndex = i;
    s.edit = null;
    refreshLive();
  });
}
function openRecord(i) {
  recordIndex = i;
  local[33] = {};
  go(33, '');
}
function newRecord(i = 0) {
  local[33] = {
    isNew: true,
    edit: {
      title: '',
      slug: '',
      qty: quantities[i],
      kind: 'plain',
      tag: columns[i].toLowerCase(),
      body: '',
      unit: '',
    },
  };
  go(33, '');
  $('[data-key="record-title"]')?.focus();
}
function moveCard(i, j) {
  const r = records[i],
    prior = { ...r };
  r.qty = quantities[j];
  r.tag = columns[j].toLowerCase();
  if (recordIndex === i && local[33]) local[33].edit = null;
  close();
  refreshLive();
  paint(true);
  say('Moved to ' + columns[j], () => {
    Object.assign(r, prior);
    refreshLive();
  });
}
function previewStudy() {
  const e = nowEntry();
  const [name, notes] = e.run;
  state().result = { name, notes, source: JSON.stringify(['', {}, {}]) };
  paint();
}
function sketchCommand(l) {
  const q = state(),
    palette = { Black: '#20242c', Red: '#ce412d', Blue: '#285feb' },
    widths = { Thin: 1.5, Medium: 3, Thick: 8 };
  q.ink ??= [];
  q.redo ??= [];
  if (palette[l]) q.color = palette[l];
  else if (widths[l]) q.size = widths[l];
  else if (l === 'Undo' && q.ink.length) q.redo.push(q.ink.pop());
  else if (l === 'Redo' && q.redo.length) q.ink.push(q.redo.pop());
  else if (l === 'Clear') {
    q.redo = [...q.ink].reverse();
    q.ink = [];
  } else return say('No stroke to ' + l.toLowerCase());
  paint(true);
}
function animatePatch() {
  const q = state(),
    next = new Set();
  q.last = q.cells;
  for (let i = 0; i < 240; i++) {
    let count = 0;
    for (let x = -1; x <= 1; x++)
      for (let y = -1; y <= 1; y++)
        if ((x || y) && (i % 24) + x >= 0 && (i % 24) + x < 24 && q.cells.has(i + 24 * y + x)) count++;
    if (count === 3 || (count === 2 && q.cells.has(i))) next.add(i);
  }
  q.cells = next;
  q.generation = (q.generation || 0) + 1;
  paint(true);
}

// Native actions with an observable sample transition. Everything else opens a scoped review.
const targets = {
  'Find or create a Command instead': 31,
  'Configure Protein': 27,
  Protein: 27,
  'Use Protein': 27,
  'Area settings…': 166,
  'Open Record Castle': 33,
  'Record properties': 164,
  'Park desktop': 174,
  'Licenses and credits': 147,
  'Scheduled changes': 29,
  Commands: 31,
  Simulation: 44,
  'Edit mode': 139,
  'Customize this Sand': 151,
  'Create Area': 166,
  Notifications: 158,
  'Close toast': 158,
  'Find or create a Record': 33,
  General: 139,
};
const commandTargets = {
  '/help': 144,
  '/store': 140,
  '/workspaces': 142,
  '/park': 145,
  '/view/overview': 149,
  '/selection/delete': 155,
  '/edit/toggle': 139,
  '/item/pin-toggle': 150,
  '/effect/edit': 33,
  '/operation/open-native': 148,
};
function command(c) {
  if (commandTargets[c]) return go(commandTargets[c]);
  const found = catalogueData.find((e) => c === '/' + e.id || c.endsWith('/' + e.id));
  if (found) return go(found.n);
  inspectAction(
    c,
    'This command is listed in the practice palette. It requires the native workspace to run.'
  );
}
function native(i) {
  const row = rows()[i];
  if (!row) return;
  const [role, l, v] = row,
    n = current,
    q = state(),
    e = nowEntry(),
    s = sessions();
  if (n === 167) return addCondition(l);
  if (n === 148 && l.startsWith('/')) return command(l.split(' ')[0]);
  if (n === 20 && i < 10) return sketchCommand(l);
  if (n === 165 && l === 'Dismiss') return perform('done');
  if (n === 165 && l === 'Show') return go(151);
  if (n === 162 && l === 'More tabs') return go(161);
  if (n === 163 && l === 'Apply size') {
    const w = Number(valueAt(0)),
      h = Number(valueAt(1));
    if (!(w >= 48 && w <= 100000 && h >= 24 && h <= 100000))
      return say('Use width 48–100000 and height 24–100000.');
    q.applied = 'Applied · ' + w + ' × ' + h;
    paint();
    return say('Size applied to this sample.');
  }
  if (n === 171) {
    if (l === 'Clear') {
      setVal(1, '');
      setVal(2, '');
      q.chosen = '';
      return paint(true);
    }
    if (l === 'All day') setVal(2, '');
    if ([4, 5, 6].includes(i)) {
      try {
        new Intl.DateTimeFormat('en', { timeZone: valueAt(3) });
      } catch {
        return fail('Unknown IANA timezone.');
      }
      const date = valueAt(1),
        time = valueAt(2);
      if (
        !/^\d{4}-\d{2}-\d{2}$/.test(date) ||
        Number.isNaN(Date.parse(date)) ||
        new Date(date).toISOString().slice(0, 10) !== date ||
        (time && !/^([01]\d|2[0-3]):[0-5]\d(:[0-5]\d)?$/.test(time))
      )
        return fail('Enter a valid date and HH:MM or HH:MM:SS time.');
      if (i === 4) {
        try {
          q.chosen =
            new Intl.DateTimeFormat('en', {
              timeZone: valueAt(3),
              dateStyle: 'medium',
              timeStyle: 'short',
            }).format(new Date('2026-12-14T21:30:00Z')) +
            ' · ' +
            valueAt(3);
        } catch {
          return fail('Check the saved date.');
        }
      } else q.chosen = date + ' · ' + (time || 'All day') + ' · ' + valueAt(3);
      return paint(true);
    }
  }
  if (n === 168 && l === 'Apply')
    return say('Sample colour · ' + valueAt(0) + ' at ' + valueAt(4) + '% opacity');
  if (n === 170 && l === 'Decline') return perform('done');
  if (n === 156 && l === 'Perform this sample action') return go(151);
  if (n === 156 && l === 'Skip') return go(149);
  if (n === 44 && initialGroups[44].includes(l)) return nextPage(l === 'Daily Karma' ? '' : l);
  if (n === 138)
    return perform(
      [
        '',
        'edit',
        'focus',
        'toggle',
        'dimension',
        'topology',
        'resetZoom',
        'resetZoom',
        'zoom',
        'resetZoom',
        'zoom',
      ][i],
      { i, d: i === 8 ? -1 : 1 }
    );
  if (n === 6 && ['Hide clock controls', 'Time Castle'].includes(l)) return nextPage('');
  if (n === 6 && l === 'Clock') return nextPage(Object.keys(e.pages)[0]);
  if (n === 6 && page === 'Stopwatch' && l === 'Start') {
    if (q.since) {
      q.elapsed = (q.elapsed || 0) + Date.now() - q.since;
      q.since = 0;
    } else q.since = Date.now();
    (s.renamed ??= {})[i] = q.since ? 'Pause' : 'Start';
    return paint(true);
  }
  if (n === 174) {
    const target = [24, 28, 34, 38, 42, 46, 49, 53, 57, 61].indexOf(i);
    if (target >= 0) return go(175 + target);
    if (i === 14) return go(141, 'Workspace, canvas and interface');
  }
  if (n === 166 && l === 'General') return nextPage('');
  if (n === 151 && l.startsWith('Depth ')) {
    setVal(8, String(Math.max(0, (Number(valueAt(8)) || 0) + (l.endsWith('+') ? 1 : -1))));
    return paint(true);
  }
  if (n === 151 && l === 'Reset depth') {
    delete settings()[8];
    return paint(true);
  }
  if (n === 23 && i === 2) {
    q.sync = !q.sync;
    return perform('toggle', { i });
  }
  if (n === 23 && i === 150) {
    if (!valueAt(138).trim()) return say('Enter a name for the folder sync.');
    (q.folders ??= []).push(valueAt(138));
    nextPage('');
    return say('Folder draft saved. Sync remains offline.');
  }
  if (n === 32 && l === 'AI connections') return nextPage('Connections');
  if (n === 30 && l.includes('New transfer')) return perform('newTransfer');
  if (n === 28 && l === 'Create') return nextPage('Create a rule');
  if (n === 29 && l === 'Create') return nextPage('New frequency');
  if (n === 14 && l === 'Add task') {
    const title = valueAt(11).trim();
    if (!title) return say('Enter a task title first.');
    records.push({ title, qty: -1, tag: 'todo', slug: slugify(title), kind: 'plain', body: '', unit: '' });
    setVal(11, '');
    refreshLive();
    paint();
    return say('Added to Todo.');
  }
  if (n === 125 && [4, 6, 10, 12].includes(i)) {
    const name = i < 7 ? 'Lamp A' : 'Lamp B',
      k = i < 7 ? 2 : 8;
    if (!(Number(valueAt(k)) > 0) || !valueAt(k + 1))
      return say('Enter a positive hold time and appearance.');
    if (i === 4 || i === 10) {
      q.preview = name;
      q.stamp = fingerprint();
      q.adopted = false;
    } else if (q.preview !== name || q.stamp !== fingerprint())
      return say('Preview this exact variant before adopting it.');
    else q.adopted = true;
    return paint();
  }
  if (n === 110) {
    if (l === 'Pause' || l === 'Run') {
      q.running = l === 'Run';
      return say(q.running ? 'Running the local patch.' : 'Paused.');
    }
    if (l === 'Step') return animatePatch();
    if (l === 'Reset') {
      q.cells = null;
      q.generation = 0;
      q.running = false;
      return paint();
    }
    if (l === 'Clear') {
      q.last = q.cells;
      q.cells = new Set();
      return paint(true);
    }
    if (l === 'Undo' && q.last) {
      q.cells = q.last;
      return paint(true);
    }
  }
  if (n === 135 && [5, 6, 7].includes(i)) {
    q.angle = i === 7 ? 0 : bound((q.angle || 0) + (i === 5 ? 15 : -15), 0, 135);
    if (q.angle !== 15 || i !== 5) {
      q.result = null;
      return paint(true);
    }
  }
  if (!page && e.run?.[0] === l) return previewStudy();
  if (e.pages?.[l]) return nextPage(l);
  if (l === baseName[n]) return nextPage('');
  if (l.startsWith('Layout:')) return go(163);
  if (l === 'Back to conversations') return nextPage('');
  if (l.startsWith('Close') || l === 'Cancel' || l === 'Back to conversations')
    return page ? nextPage('') : perform('done');
  if ((l === 'Delete' && n !== 155) || l.startsWith('Remove this Castle')) return go(155);
  if (l === 'Delete' && n === 155) {
    go(149);
    return say('Preview only. Nothing was deleted.');
  }
  if (targets[l] || (links[l] && links[l] !== n)) return go(targets[l] || links[l]);
  if (role === 'combo')
    return inspectAction(l, 'The practice Cell has no additional choices for this selector.');
  if (
    /: (on|off|yes|no)$/i.test(v || l) ||
    /^(Toggle |Enable |Disable |Show |Hide |Pin to screen|Mon$|Tue$|Wed$|Thu$|Fri$|Sat$|Sun$|Allow up to )/.test(
      l
    )
  )
    return perform('toggle', { i });
  if (/^Delete |^Discard |^Remove /.test(l))
    return dialog(
      l,
      `<div class="sheet">${note('Only this sample draft will be cleared. You can undo the change.')}${rail(button('close', 'Keep draft'), button('discard', 'Clear draft', 'trash-2', 'danger'))}</div>`
    );
  if (l === 'Reset' || l === 'Undo' || l === 'Reload settings') return perform('discard');
  inspectAction(l);
}
function perform(a, d = {}) {
  const q = state(),
    i = +d.i,
    j = +d.d,
    k = d.key,
    s = sessions();
  switch (a) {
    case 'picker':
      return browse();
    case 'sections':
      return dialog(
        'Choose a section',
        '<div class="sheet menu-grid">' +
          rail(...makeParts().map((p, i) => button('selectSection', p.title, p.icon, '', { i }))) +
          '</div>'
      );
    case 'selectSection':
      close();
      section = i;
      return paint();
    case 'destinations':
      return dialog(
        'Choose a page',
        '<div class="sheet menu-grid">' +
          rail(
            ...$$('.destinations button[data-page]', $('.destinations')?.parentNode || document).map(
              (b) => b.outerHTML
            )
          ) +
          '</div>'
      );
    case 'category':
      category = d.group;
      return browse();
    case 'go':
      return go(+d.n);
    case 'findField':
      return revealField(d);
    case 'page':
      return nextPage(d.page);
    case 'section':
      section = i;
      return paint();
    case 'style':
      return setDesign(d.d);
    case 'step':
      return go(((current - 1 + j + entries.size) % entries.size) + 1);
    case 'compare':
      side = side ? '' : style === 'dusk' ? 'leaf' : 'dusk';
      address();
      return paint();
    case 'image':
      return dialog(
        nowEntry().name,
        `<img class="full-ref" src="${activePage().ref || nowEntry().ref}" alt="Native placement">`,
        'media'
      );
    case 'all':
      return allControls();
    case 'help':
      return guide();
    case 'act':
      return inspectAction(d.label);
    case 'quiet':
      quiet = !quiet;
      return paint(true);
    case 'close':
      return close();
    case 'reset':
      return location.reload();
    case 'edit':
      return isPanel() ? go(previous) : go(139);
    case 'done':
      return go(isPanel() ? previous : historyStack.pop() || 27);
    case 'notices':
      return go(158);
    case 'operate':
      return go(148);
    case 'topology':
      return go(48);
    case 'wide':
    case 'focus':
      wide = !wide;
      panX = panY = 0;
      scale = 1;
      return paint(true);
    case 'pin':
      q.pin = !q.pin;
      return paint(true);
    case 'zoom':
      scale = bound(Math.round((scale + j * 0.1) * 10) / 10, 0.5, 1.6);
      return paint(true);
    case 'dimension':
      q.space = !q.space;
      paint(true);
      if (q.space) say('Drag the canvas to orbit. Pin an item to keep it facing you.');
      return;
    case 'orbit':
      return orbit((q.yaw ?? -16) + Number(d.x || 0), (q.pitch ?? 7) + Number(d.y || 0));
    case 'homeOrbit':
      return orbit(0, 0);
    case 'resetZoom':
      scale = 1;
      panX = panY = 0;
      return paint(true);
    case 'native':
      close();
      return native(i);
    case 'toggle': {
      const opts = (s.toggles ??= {}),
        text = caption(i);
      const on = opts[i] ?? /: (on|yes)$/i.test(text);
      opts[i] = !on;
      (s.renamed ??= {})[i] = text.replace(
        /: (on|off|yes|no)$/i,
        (m, v) => ': ' + (/yes|no/i.test(v) ? (on ? 'No' : 'Yes') : on ? 'Off' : 'On')
      );
      return paint(true);
    }
    case 'discard': {
      const copy = s.values;
      s.values = {};
      close();
      paint();
      return say('Cleared input values.', () => (s.values = copy));
    }
    case 'undo':
      undoAction?.();
      undoAction = null;
      paint(true);
      return say('Undone.');
    case 'frame':
      try {
        s.frame = bound((s.frame || 0) + j, 0, JSON.parse(valueAt(25)).inputs.length);
      } catch {
        return say('Fix the case JSON before stepping.');
      }
      return paint(true);
    case 'evidence':
      previewStudy();
      return;
    case 'dismissResult':
      q.result = null;
      return paint(true);
    case 'cell':
      if (q.cells.has(i)) q.cells.delete(i);
      else q.cells.add(i);
      return paint(true);
    case 'command':
      return command(d.cmd);
    case 'zero': {
      const r = records[i],
        before = r.qty;
      r.qty = 0;
      refreshLive();
      paint();
      return say('Set @' + r.slug + ' to zero in this sample.', () => {
        r.qty = before;
        refreshLive();
      });
    }
    case 'choice':
      q[k] = d.val;
      if (k === 'match') q.live = false;
      return paint(true);
    case 'condition':
      return openCondition();
    case 'addCondition':
      return addCondition(d.label);
    case 'removeCondition':
      q.conditions.splice(i, 1);
      q.live = false;
      return paint(true);
    case 'negate':
      q.conditions[i][2] = !q.conditions[i][2];
      q.live = false;
      return paint(true);
    case 'nest':
      q.nested = !q.nested;
      return paint(true);
    case 'runQuery':
      if (
        q.conditions.some(([name, term]) => !term.trim() || (name.startsWith('Quantity') && !numeric(term)))
      )
        return fail('Supply a value for every condition. Quantities use signed numbers.');
      if (
        q.conditions.some(([n]) => ['Within', 'Near', 'Relation', 'File origin'].includes(n)) ||
        valueAt(15) !== 'Record'
      )
        return inspectAction(
          'Run live',
          'Location, relation, file and alternate-source queries need a native Cell. This sample uses local Records.'
        );
      if (valueAt(53) && (!Number.isInteger(Number(valueAt(53))) || Number(valueAt(53)) < 1))
        return fail('Limit must be a positive whole number or blank.');
      q.live = true;
      preserveResult();
      if (style === 'leaf') section = 3;
      return paint(true);
    case 'stopQuery':
      q.live = false;
      return paint(true);
    case 'saveQuery':
      q.saved = {
        conditions: structuredClone(q.conditions),
        match: q.match,
        name: q.name || 'Open work',
        slug: q.slug || 'open-work',
      };
      return say('Saved @' + q.saved.slug + ' for this visit.');
    case 'saved':
      return dialog(
        'Saved Proteins',
        `<div class="sheet">${q.saved ? button('loadQuery', q.saved.name + ' · @' + q.saved.slug, 'filter') : note('Save a query to reopen it during this visit.')}</div>`
      );
    case 'loadQuery':
      Object.assign(q, structuredClone(q.saved));
      q.live = false;
      section = 0;
      close();
      return paint();
    case 'presentation':
      return dialog(
        'Result properties',
        `<div class="sheet">${note('Title, slug and assertion are always shown.')}${button('qty', q.qty === false ? 'Show quantity' : 'Hide quantity', 'eye', 'primary')}</div>`
      );
    case 'qty':
      q.qty = q.qty === false;
      close();
      return paint(true);
    case 'record':
      return openRecord(i);
    case 'saveRecord':
      return saveRecord();
    case 'blankRecord':
      return newRecord();
    case 'discardRecord':
      q.edit = null;
      q.isNew = false;
      return paint();
    case 'assign':
      q.assigned = !q.assigned;
      return paint(true);
    case 'log':
      q.log = !q.log;
      return paint(true);
    case 'node':
      recordIndex = i;
      local[33] = {};
      return paint(true);
    case 'column':
      return dialog(
        columns[i],
        `<div class="sheet">${note('Dropping a Record here sets the quantity to ' + quantities[i] + ' and applies #' + columns[i].toLowerCase() + '. Other column assertions are removed.')}${rail(button('addCard', 'Create a blank Record', 'plus', 'primary', { i }), jump(27, 'Protein', 'filter'))}</div>`
      );
    case 'addCard':
      return newRecord(i);
    case 'card':
      return dialog(
        records[i].title,
        `<div class="sheet">${button('record', 'Edit Record', 'pencil', 'primary', { i })}${sectionTitle('Move to')}${rail(...columns.map((l, m) => button('move', l + ' · ' + quantities[m], '', l.toLowerCase() === records[i].tag ? 'active' : '', { i, m })))}</div>`
      );
    case 'move':
      return moveCard(i, +d.m);
    case 'newTransfer':
      return dialog(
        'Connect a Person signer',
        `<div class="sheet">${note('No Person signer is connected to this Cell. A signer is needed to create a transfer.', 'key-round')}${rail(jump(24, 'Open Organs', 'contact', 'primary'), button('close', 'Go back'))}</div>`
      );
    case 'keepRule':
      if (![19, 21, 22, 23].every((x) => valueAt(x).trim()))
        return fail('Enter a name, condition, threshold and consequence.');
      q.rule = [19, 21, 22, 23].map(valueAt);
      return nextPage('');
    case 'frequency':
      if (!valueAt(7).trim() || !valueAt(9).trim())
        return fail('Give the frequency a name and an interval.');
      q.frequency = valueAt(7) + ' · ' + valueAt(9);
      return nextPage('');
    case 'demoCode':
      q.pair = 'lince1|practice-only|luna';
      return paint(true);
    case 'pair':
      if (q.pair !== 'lince1|practice-only|luna')
        return fail('Use the sample pairing code here. Keep real codes in Lince.');
      q.contacts = [...new Set([...(q.contacts || []), q.nickname?.trim() || 'Luna'])];
      q.pair = '';
      return nextPage('');
    case 'nearby':
      return nextPage('Discovery');
    case 'history':
      q.history = !q.history;
      return paint(true);
    case 'thread':
      q.route = d.label;
      return nextPage('Thread');
    case 'newThread':
      q.thread = (q.thread || 1) + 1;
      q.message = '';
      q.messages = [];
      return paint();
    case 'message':
      if (!q.message?.trim()) return fail('Write a message first.');
      (q.messages ??= []).push(q.message);
      q.message = '';
      return paint();
    case 'fiote':
      q.route = d.label;
      return nextPage('Assistant');
    case 'route':
      return dialog(
        'Route request',
        `<div class="sheet">${rail(...['Automatic assistant', 'Development Fiote', 'Lince Fiote'].map((label) => button('fiote', label, 'audio-lines', '', { label })))}</div>`
      );
    case 'attach':
      q.file = q.file ? '' : 'Sample · south-station.lingua';
      return paint(true);
    case 'reference':
      q.reference = !q.reference;
      return paint(true);
    case 'send':
      if (!q.request?.trim()) return fail('Enter a request before reviewing it.');
      q.lastRequest = [q.route || 'Lince Fiote', q.request, q.file, q.reference ? q.refUri : ''].filter(
        Boolean
      );
      paint(true);
      return perform('lastRequest');
    case 'lastRequest':
      return dialog(
        'Assistant request',
        `<div class="sheet">${q.lastRequest ? q.lastRequest.map((t) => note(t)).join('') : note('No previous request.')}${note('Local preview · no request sent.', 'lock-keyhole')}</div>`
      );
    case 'month': {
      const t = new Date(q.date + 'T12:00:00');
      t.setMonth(t.getMonth() + j);
      q.date = t.getFullYear() + '-' + pad(t.getMonth() + 1) + '-01';
      return paint(true);
    }
    case 'day':
      if (!q.start || q.due) {
        q.start = d.date;
        q.due = '';
      } else [q.start, q.due] = [q.start, d.date].sort();
      return paint(true);
    case 'clearDates':
      q.due = '';
      q.start = '';
      return paint(true);
  }
}

function updateField(el) {
  const { key, index, toggle } = el.dataset,
    q = state(),
    v = el.value;
  if (!key) return;
  if (toggle !== undefined) (sessions().toggles ??= {})[toggle] = el.checked;
  else if (index !== undefined) {
    if (el.type === 'password') return;
    setVal(index, v);
    if (current === 27) q.live = false;
    if (current === 168) {
      if (index === '0' && /^#[0-9a-f]{6}$/i.test(v))
        for (let j = 1; j <= 3; j++) setVal(j, String(parseInt(v.slice(j * 2 - 1, j * 2 + 1), 16)));
      if (['1', '2', '3'].includes(index))
        setVal(0, '#' + [1, 2, 3].map((k) => Number(valueAt(k)).toString(16).padStart(2, '0')).join(''));
      $$('[data-index]').forEach((x) => {
        if (x !== el) {
          x.value = valueAt(x.dataset.index);
          if (x.type === 'range') x.nextElementSibling.textContent = x.value;
        }
      });
      $$('input[type=color]').forEach((x) => (x.style.opacity = Number(valueAt(4)) / 100));
    }
    if (current === 172) {
      const val = String(bound(Number(v) || 0, 0, 1000));
      setVal(0, val);
      setVal(1, val);
      $$('[data-index]').forEach((x) => {
        if (x !== el) x.value = val;
        if (x.type === 'range') x.nextElementSibling.textContent = val;
      });
    }
    if (current === 125) {
      q.preview = '';
      q.adopted = false;
      $$('.variant-state').forEach((el) => el.remove());
    }
    if (el.type === 'range') el.nextElementSibling.textContent = v;
  } else if (key.startsWith('record-')) {
    q.edit[key.slice(7)] = v;
    if (key === 'record-qty') $$('.meaning').forEach((x) => (x.textContent = meaning(v)));
  } else if (key.startsWith('term-') || key.startsWith('condition-')) {
    const [t, j] = key.split('-');
    q.conditions[j][t === 'term' ? 1 : 0] = v;
    q.live = false;
    if (t === 'condition') q.conditions[j][1] = '';
  } else q[key] = v;
  if (current === 27 && !q.live)
    $$('.results-head .statusline').forEach((x) => {
      x.classList.remove('ok');
      x.textContent = 'Previous result';
    });
  if (key === 'operation') $$('.suggestions').forEach((x) => (x.innerHTML = operations(v)));
  if (key === 'searchRecords') $$('.lookup').forEach((x) => (x.innerHTML = filteredRecords(v)));
  if (key === 'store') $$('.store-list').forEach((x) => (x.innerHTML = storeContents(v)));
  if (side || overlay.open)
    $$('[data-key="' + key + '"]').forEach((x) => {
      if (x === el || x.tagName === 'BUTTON') return;
      if (el.type === 'checkbox') x.checked = el.checked;
      else x.value = v;
    });
  if (index !== undefined) {
    $$('.report').forEach((x) => (x.outerHTML = reportHtml()));
    if ([64, 75, 125, 135, 151, 163].includes(current))
      $$('.plot').forEach((x) => (x.outerHTML = drawing()));
  }
}
document.addEventListener('input', (e) => {
  const el = e.target;
  if (el.matches('.browser .finder input')) {
    pattern = el.value;
    $('.shelf', overlay).innerHTML = shelf();
    $('.shelf', overlay).scrollTop = 0;
  } else if (el.matches('.controls .finder input')) {
    $$('.source-row', overlay).forEach((x) => (x.hidden = !queryText(x.dataset.match, el.value.trim())));
  } else updateField(el);
});
document.addEventListener('change', (e) => {
  const el = e.target;
  if (el.dataset.choose === 'page') return nextPage(el.value);
  if (el.dataset.choose === 'entry') return go(+el.value);
  if (el.dataset.choose === 'style') {
    side = el.value;
    address();
    return paint();
  }
  if (!el.dataset.key || !el.isConnected) return;
  if (el.tagName !== 'SELECT' && !['checkbox', 'color'].includes(el.type)) return;
  updateField(el);
  if (el.tagName === 'SELECT' || el.type === 'checkbox' || el.type === 'color') {
    const stage = el.closest('.stage')?.classList[1],
      key = el.dataset.key;
    paint(true);
    if (stage) $(`.${stage} [data-key="${key}"]`)?.focus({ preventScroll: true });
  }
});
document.addEventListener('click', (e) => {
  const b = e.target.closest('[data-action]');
  if (b) return perform(b.dataset.action, b.dataset);
  if (e.target === overlay) {
    const r = overlay.getBoundingClientRect();
    if (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom) close();
  }
});
document.addEventListener(
  'toggle',
  (e) => {
    const el = e.target;
    if (!el.isConnected || el.dataset.section === undefined) return;
    (sessions().open ??= {})[el.dataset.section] = el.open;
  },
  true
);
document.addEventListener('keydown', (e) => {
  const k = e.key,
    el = e.target;
  if (e.altKey || e.metaKey || e.ctrlKey || e.isComposing) return;
  if (overlay.open) {
    if (k === 'Escape') {
      e.preventDefault();
      return close();
    }
    if (k === 'Enter' && el.matches('.finder input'))
      $('.shelf .entry,.source-row:not([hidden]) button', overlay)?.click();
    if (k === 'ArrowDown' || k === 'ArrowUp') {
      const list = $$('.entry,.condition-choices button', overlay);
      if (!list.length) return;
      const p = list.indexOf(el);
      list[bound(p + (k === 'ArrowDown' ? 1 : -1), 0, list.length - 1)].focus();
      e.preventDefault();
    }
    return;
  }
  if (el.matches('select,input,textarea,[contenteditable]')) {
    if (k === 'Escape') el.blur();
    if (k === 'Enter' && el.dataset.key === 'operation') $('.suggestions button')?.click();
    return;
  }
  if (k === 'Escape') {
    if (quiet) return perform('quiet');
    if (wide) return perform('wide');
    if (isPanel()) return perform('done');
    if (side) return perform('compare');
    if (page) return nextPage('');
    return;
  }
  if (['[', ']'].includes(k)) return perform('step', { d: k === ']' ? 1 : -1 });
  if (/^[1-4]$/.test(k)) return setDesign(directions[Number(k) - 1]);
  const names = { '/': 'picker', '?': 'help', c: 'compare', f: 'quiet' };
  if (names[k]) {
    e.preventDefault();
    perform(names[k]);
  }
});
function orbit(x, y) {
  const q = state();
  q.yaw = bound(x, -56, 56);
  q.pitch = bound(y, -27, 32);
  $$('.spatial .canvas').forEach((el) => {
    el.style.setProperty('--yaw', q.yaw + 'deg');
    el.style.setProperty('--pitch', q.pitch + 'deg');
  });
}
const point = (svg, e) => {
  const pos = new DOMPoint(e.clientX, e.clientY).matrixTransform(svg.getScreenCTM().inverse());
  return Math.round(pos.x) + ',' + Math.round(pos.y);
};
document.addEventListener('pointerdown', (e) => {
  if (e.button !== 0 || e.target.closest('button,select,input')) return;
  const h = e.target.closest('[data-drag]'),
    svg = e.target.closest('.sketch');
  if (e.target.matches('.spatial .canvas')) {
    camera = { x: e.clientX, y: e.clientY, yaw: state().yaw ?? -16, pitch: state().pitch ?? 7 };
    e.target.setPointerCapture(e.pointerId);
    return;
  }
  if (svg) {
    stroke = { color: state().color || '#20242c', size: state().size || 3, points: point(svg, e) };
    (state().ink ??= []).push(stroke);
    state().redo = [];
    svg.insertAdjacentHTML('beforeend', strokeHtml(stroke));
    svg.setPointerCapture(e.pointerId);
  } else if (h && !state().pin && !isPanel() && !wide) {
    drag = { x: e.clientX - panX, y: e.clientY - panY };
    h.setPointerCapture(e.pointerId);
  }
});
document.addEventListener('pointermove', (e) => {
  if (camera)
    return orbit(camera.yaw + (e.clientX - camera.x) * 0.18, camera.pitch - (e.clientY - camera.y) * 0.14);
  if (drag) {
    const canvas = $('.canvas'),
      win = $('.window');
    panX = bound(e.clientX - drag.x, -canvas.clientWidth * 0.38, canvas.clientWidth * 0.38);
    panY = bound(
      e.clientY - drag.y,
      -Math.max(0, (canvas.clientHeight - win.offsetHeight) / 2 - 20),
      canvas.clientHeight * 0.34
    );
    $$('.window').forEach((el) => {
      el.style.setProperty('--x', panX + 'px');
      el.style.setProperty('--y', panY + 'px');
    });
  }
  if (stroke && e.target.matches('.sketch')) {
    stroke.points += ' ' + point(e.target, e);
    e.target.lastChild.setAttribute('points', stroke.points);
  }
});
function endPointer() {
  drag = null;
  camera = null;
  if (stroke) {
    stroke = null;
    paint(true);
  }
}
document.addEventListener('pointerup', endPointer);
document.addEventListener('pointercancel', endPointer);
let card = null;
document.addEventListener('dragstart', (e) => {
  if (e.target.matches('.task')) {
    card = +e.target.dataset.i;
    e.dataTransfer.setData('text/plain', String(card));
  }
});
document.addEventListener('dragover', (e) => {
  if (card !== null && e.target.closest('.column')) e.preventDefault();
});
document.addEventListener('drop', (e) => {
  const dest = e.target.closest('.column');
  if (card === null || !dest) return;
  e.preventDefault();
  moveCard(card, +dest.dataset.drop);
  card = null;
});
document.addEventListener('dragend', () => {
  card = null;
});
window.addEventListener('hashchange', readLocation);
setInterval(() => {
  if (document.hidden || overlay.open) return;
  if (current === 110 && state().running) animatePatch();
  if (current === 6 && !page)
    $$('.stage .clock').forEach(
      (el) => (el.innerHTML = clockFace().split('Clock controls">').at(-1).replace('</button>', ''))
    );
  if (current === 6 && page === 'Stopwatch') {
    const q = state(),
      m = (q.elapsed || 0) + (q.since ? Date.now() - q.since : 0);
    $$('.readout output').forEach((el) => {
      if (el.textContent.startsWith('Total'))
        el.textContent = 'Total ' + new Date(m).toISOString().slice(11, 19);
    });
  }
}, 1000);
readLocation();
