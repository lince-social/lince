/* Session only. The four studies share records, selection and preferences. */
const systems = {
  eclipse: [
    'Eclipse',
    'eclipse',
    'Quiet edges',
    'A floating toolbox and one focused surface at a time.',
  ],
  folio: [
    'Folio',
    'book-open',
    'A working notebook',
    'A margin index, paper surfaces and in-place editing.',
  ],
  relay: ['Relay', 'radio', 'Side by side', 'Dense lists with a live inspector beside the work.'],
  drift: ['Drift', 'waves', 'Within reach', 'Soft layers, bottom navigation and pull-up details.'],
};
const surfaces = {
  kanban: ['Kanban', 'kanban', 'Plan a project', 'board task cards'],
  record: ['Record Sand', 'file-text', 'Edit one record', 'notes checklist fields'],
  popover: ['Popover', 'mouse-pointer-2', 'Act on a card', 'context menu move'],
  edit: ['Edit panel', 'sliders-horizontal', 'Arrange a workspace', 'customize canvas layout'],
  sync: ['Sync Castle', 'folder-sync', 'Review folders and sources', 'read trail conflict'],
  fiote: ['Fiote Castle', 'orbit', 'Ask about your work', 'chat ai agent assistant'],
  people: ['Organ Castle', 'users-round', 'Connect people and devices', 'pair contact invite'],
  library: ['Organ', 'boxes', 'Find a reusable Sand', 'library store component'],
  karma: ['Karma Castle', 'workflow', 'Set a rule', 'automate condition threshold consequence'],
  transfer: ['Transfer Castle', 'arrow-right-left', 'Track an exchange', 'send agree receive'],
  time: ['Time Castle', 'clock-3', 'Start a focus session', 'timer clock'],
  protein: ['Protein', 'list-filter', 'Find matching records', 'area filter query'],
};
const keys = Object.keys(surfaces),
  directions = Object.keys(systems);
const people = ['You', 'Lia Costa', 'Tom Reis', 'Iara Dias'];
const columns = ['Ideas', 'Planned', 'In progress', 'Done'];
const markers = ['circle-dashed', 'circle', 'circle-dot', 'circle-check'];
const accents = {
  eclipse: ['#b4b5ff', '#91d8c3', '#f8b899', '#efb0d4'],
  folio: ['#993e28', '#436847', '#304fac', '#77365c'],
  relay: ['#164edd', '#067062', '#9c3c14', '#782ca0'],
  drift: ['#b1f2de', '#ffcf9c', '#c4caff', '#ffbcd9'],
};
function seed() {
  return {
    cards: initialCards(),
    title: 'Night atlas',
    selected: 6,
    detail: false,
    list: false,
    filter: 'all',
    favorite: false,
    creating: -1,
    layout: {
      width: 520,
      align: 'left',
      cover: true,
      notes: true,
      scale: 100,
      closed: false,
      item: 'record',
    },
    paused: false,
    conflict: true,
    source: false,
    messages: [],
    agent: 0,
    applied: false,
    contact: 0,
    paired: false,
    devices: false,
    rule: { limit: 2, active: false, run: false, action: 0, triggered: false },
    transfers: [
      { person: 1, qty: 3, item: 'Film rolls', step: 0, incoming: true },
      { person: 2, qty: 1, item: 'Tripod', step: 2, incoming: false },
    ],
    transfer: 0,
    timer: { duration: 25, left: 1500, end: 0 },
    filters: [],
    prefs: { compact: false, media: true, large: false, still: false, accent: {} },
  };
}
let s = seed(),
  system = document.body.dataset.start,
  screenKey = 'kanban',
  menu = '',
  layer = '',
  focusMode = false,
  target = 0,
  opener = '',
  lastPage = '',
  pendingFocus = '',
  pendingScroll = '',
  timerId;
const app = document.getElementById('app');
const esc = (v) =>
  String(v).replace(
    /[&<>"']/g,
    (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]
  );
const icon = (name, size = 17) => {
  if (!glyphs[name]) console.warn('Missing icon', name);
  return `<svg aria-hidden="true" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round">${glyphs[name] || ''}</svg>`;
};
const logo = () =>
  `<svg aria-hidden="true" width="28" height="28" viewBox="0 0 1105 1105" fill="none" stroke="currentColor" stroke-width="34" stroke-linecap="round" stroke-linejoin="round">${lynx}</svg>`;
const act = (action, body, cls = '', label = '', attrs = '') =>
  `<button type="button" data-do="${esc(action)}" class="${cls}" ${label ? 'data-hint="' + esc(label) + '" aria-label="' + esc(label) + '"' : ''} ${attrs}>${body}</button>`;
const ib = (action, name, label, cls = '', size = 17) =>
  act(action, icon(name, size), 'ib ' + cls, label);
const btn = (action, label, name = '', cls = '') =>
  act(action, (name ? icon(name, 16) : '') + esc(label), 'btn ' + cls);
const primary = (action, label, name = '') => btn(action, label, name, 'primary');
const on = (b) => (b ? ' on' : '');
const avatar = (id = 0) => `<span title="${people[id]}" class="avatar a${id}">${people[id][0]}</span>`;
const opt = (a, b) => (a === b ? ' selected' : '');
const select = (key, label, items, selected) =>
  `<select data-field="${key}" aria-label="${label}">${items.map((v, i) => `<option value="${i}"${opt(i, selected)}>${esc(v)}</option>`).join('')}</select>`;
const card = (id) => s.cards.find((c) => c.id === Number(id));
const current = () => card(s.selected);
const eyebrow = (name, text) => `<p class="eyebrow">${icon(name, 15)}${esc(text)}</p>`;
const closeBtn = (action = 'close') => ib(action, 'x', 'Close');
const shade = (action, body, cls = '') =>
  `<div class="shade ${cls}" data-out="${action}"><section class="dialog" role="dialog" aria-label="${esc(layer || 'Record details')}">${body}</section></div>`;
const modes = (choices, active) =>
  `<div class="segments">${choices.map(([a, n, t], i) => ib(a, n, t, on(active === i))).join('')}</div>`;
const toggle = (action, label, checked) =>
  act(action, `<span></span>`, 'switch' + on(checked), label, `role="switch" aria-checked="${checked}"`);
function notice(message) {
  const box = document.getElementById('notice');
  box.textContent = message;
  box.className = 'visible';
  clearTimeout(timerId);
  timerId = setTimeout(() => (box.className = ''), 2400);
}
function theme() {
  return `${system} ${s.prefs.compact ? 'compact' : ''} ${s.prefs.large ? 'large' : ''} ${s.prefs.media ? '' : 'no-media'} ${s.prefs.still ? 'still' : ''}`;
}
const accent = () => accents[system][s.prefs.accent[system] || 0];
function bar() {
  const label = surfaces[screenKey][0];
  if (focusMode) return ib('focus', 'minimize', 'Show navigation · F', 'restore');
  return `<header class="study">
    <div class="brand"><a class="to-index" href="index.html#view=${['kanban','record','popover','time'].includes(screenKey)?screenKey:'kanban'}" title="All design directions">${logo()}<strong>Lince</strong></a><span class="divider"></span>
      ${act('palette', `<span>${label}</span>${icon('chevron-down', 15)}`, 'screen-title', 'Explore all examples · Ctrl K')}
    </div>
    <nav class="systems" aria-label="Design directions">${directions
      .map((id, i) => {
        const [name, glyph] = systems[id];
        return act(
          'system:' + id,
          icon(glyph, 16) + '<span>' + name + '</span>',
          on(system === id),
          name + ' · ' + (i + 1),
          `aria-pressed="${system === id}"`
        );
      })
      .join('')}</nav>
    <div class="row actions">${act('compare', icon('columns-2', 16) + '<span>Compare</span>', 'compare-link', 'Compare directions')}
      ${ib('prefs', 'sliders-horizontal', 'Customize') + ib('focus', 'maximize', 'Hide navigation · F')}
    </div></header>`;
}
function nav() {
  const link = (id, withLabel = false) => {
    const [name, glyph, desc] = surfaces[id];
    const short = name.replace(' Castle', '').replace(' Sand', '').replace('Edit panel', 'Edit');
    return act(
      'go:' + id,
      icon(glyph, 18) +
        (withLabel
          ? '<span>' + (id === 'people' ? 'Contacts' : id === 'library' ? 'Library' : short) + '</span>'
          : ''),
      on(id === screenKey),
      name + ' · ' + desc
    );
  };
  if (screenKey === 'edit' || focusMode) return '';
  const launcher = ib('palette', 'search', 'Find a tool or record · /');
  const folio = system === 'folio',
    relay = system === 'relay';
  if (folio || relay)
    return `<nav class="rail" aria-label="Workspace">${folio ? act('palette', icon('search', 16) + 'Find<kbd>/</kbd>', 'find') : launcher}
    ${keys.map((id, i) => ([0, 4, 8].includes(i) ? (folio ? `<small>${['Workspace', 'Connections', 'Tools'][i / 4]}</small>` : '<hr>') : '') + link(id, folio)).join('')}</nav>`;
  if (system === 'drift')
    return `<nav class="drift-nav">${launcher}${act('palette', icon(surfaces[screenKey][1]) + surfaces[screenKey][0] + icon('chevron-up', 15), 'lift')}${ib('go:edit', 'pencil', 'Edit workspace')}</nav>`;
  return `<nav class="dock" aria-label="Workspace">${launcher}<i></i>${keys.map((id, i) => ([4, 8].includes(i) ? '<i></i>' : '') + link(id, id === screenKey)).join('')}</nav>`;
}
function shell(preview = false) {
  const board = screenKey === 'kanban' || screenKey === 'popover';
  const content = board
    ? boardView(preview)
    : screenKey === 'record'
      ? recordView()
      : otherViews[screenKey]();
  return `<div class="stage page-${screenKey} ${preview ? 'preview' : ''}">${nav()}
    <main class="scroller" data-scroll="main">${content}</main>
    ${board ? boardOverlay(preview) : ''}
    ${menu === 'card' && board ? cardMenu() : ''}
    ${!preview && menu && menu !== 'card' ? popView() : ''}
  </div>`;
}
function comparison() {
  const original = system;
  const tiles = directions
    .map((id) => {
      system = id;
      const [name, glyph, heading, desc] = systems[id];
      return `<div class="choice" role="button" tabindex="0" data-do="system:${id}"><div class="mini"><div inert class="sample ${theme()}" style="--accent:${accent()}">${shell(true)}</div></div>
      <div class="choice-caption">${icon(glyph, 20)}<span><b>${name}</b> · ${heading}<small>${desc}</small></span>${icon(id === original ? 'check' : 'arrow-up-right')}</div></div>`;
    })
    .join('');
  system = original;
  return `<section class="comparison" role="dialog" tabindex="-1" aria-label="Compare directions"><div class="row between"><h2>${logo()} Lince <em>/</em> Compare</h2>
    <div class="row browse">
      ${ib('browse:prev', 'chevron-left', 'Previous example · [')}
      ${select(
        'example',
        'Example to compare',
        keys.map((k) => surfaces[k][0]),
        keys.indexOf(screenKey)
      )}
      ${ib('browse:next', 'chevron-right', 'Next example · ]')}
    </div>${closeBtn()}</div>
    <div class="choices">${tiles}</div></section>`;
}
function searchItems(q = '') {
  const entries = keys
    .map((id) => [surfaces[id][1], surfaces[id][0], surfaces[id][2], 'go:' + id, surfaces[id][3]])
    .concat(s.cards.map((c) => ['file-text', c.name, columns[c.status], 'record:' + c.id, 'record']))
    .concat([
      ['plus', 'Add a card', 'Ideas', 'create:0', 'new task'],
      ['sliders-horizontal', 'Customize', 'Appearance', 'prefs', 'settings'],
      ['columns-2', 'Compare', 'Four directions', 'compare', 'systems'],
    ]);
  if (s.favorite) entries.unshift(['star', s.title, 'Pinned project', 'go:kanban', 'favorite']);
  const matches = entries.filter((e) =>
    q
      .toLowerCase()
      .trim()
      .split(/\s+/)
      .every((word) => e.slice(1).join(' ').toLowerCase().includes(word))
  );
  return (
    matches
      .map(([glyph, n, d, a]) =>
        act(a, icon(glyph) + `<span>${esc(n)}</span><small>${d}</small>`, on(a === 'go:' + screenKey))
      )
      .join('') || '<p class="quiet">No matches. Try “pair” or “note”.</p>'
  );
}
function prefs() {
  return `<div class="row between"><h2>Customize</h2>${closeBtn()}</div>
    <div class="option">${systems[system][0]} accent <div class="row">${accents[system].map((color, i) => act('accent:' + i, color === accent() ? icon('check', 15) : '', 'swatch', 'Accent ' + (i + 1), 'style="background:' + color + '"')).join('')}</div></div>
    ${[
      ['compact', 'Compact spacing'],
      ['media', 'Card artwork'],
      ['large', 'Larger type'],
      ['still', 'Reduce motion'],
    ]
      .map(([k, label]) => `<div class="option">${label}${toggle('pref:' + k, label, s.prefs[k])}</div>`)
      .join('')}
    <div class="shortcuts"><span><kbd>1 – 4</kbd> Direction</span><span><kbd>[ ]</kbd> Example</span><span><kbd>F</kbd> Focus</span><span><kbd>/</kbd> Find</span></div>
    <p class="quiet">Everything runs locally with sample data. Reloading resets your session.</p>
    ${btn('reset', 'Reset demo', 'rotate-ccw', 'outline')}`;
}
function overlays() {
  if (!layer) return '';
  if (layer === 'compare') return comparison();
  if (layer === 'palette')
    return shade(
      'close',
      `<div class="row find-line">${icon('search', 19)}<input data-autofocus type="search" placeholder="Find a tool, action or record…" aria-label="Search" data-live="search">${closeBtn()}</div><div class="results">${searchItems()}</div>`,
      'palette'
    );
  if (layer === 'prefs') return shade('close', prefs(), 'preferences');
  if (layer === 'reset')
    return shade(
      'close',
      `<h2>Reset this demo?</h2><p>Discard edits and restore the sample project and preferences.</p><div class="row end">${btn('close', 'Keep editing') + primary('reset-now', 'Reset demo')}</div>`
    );
  return shade('close', extraDialog(), 'extra');
}

function go(key) {
  if (!keys.includes(key)) return;
  layer = menu = '';
  s.detail = false;
  s.noInspector = false;
  s.creating = -1;
  screenKey = key;
  s.lane = 0;
  if (key === 'popover') {
    target = s.cards[0].id;
    menu = 'card';
    s.list = false;
    s.filter = 'all';
    pendingScroll = 'card:' + target;
  }
}
function browse(step) {
  go(keys[(keys.indexOf(screenKey) + step + keys.length) % keys.length]);
  layer = 'compare';
}
function route() {
  const [id, key, mode] = location.hash.slice(1).split('/');
  if (directions.includes(id)) system = id;
  go(keys.includes(key) ? key : 'kanban');
  if (mode === 'compare' || (!location.hash && document.body.hasAttribute('data-gallery')))
    layer = 'compare';
  draw();
}
function positionMenus() {
  for (const p of app.querySelectorAll('.pop')) {
    const stage = p.closest('.stage'),
      button = stage.querySelector('[data-do="' + p.dataset.anchor + '"]');
    if (!button) continue;
    const raw = stage.getBoundingClientRect(),
      box = button.getBoundingClientRect();
    const ratio = raw.width / stage.offsetWidth;
    const right = (box.right - raw.left) / ratio,
      bottom = (box.bottom - raw.top) / ratio;
    const x = Math.max(
      10,
      Math.min(
        right - p.offsetWidth + (p.classList.contains('task-menu') ? 40 : 0),
        stage.clientWidth - p.offsetWidth - 10
      )
    );
    const y =
      bottom + p.offsetHeight + 14 > stage.clientHeight
        ? Math.max(8, (box.top - raw.top) / ratio - p.offsetHeight - 5)
        : bottom + 5;
    p.style.left = x + 'px';
    p.style.top = y + 'px';
  }
}
function resize() {
  for (const mini of app.querySelectorAll('.mini')) {
    mini.firstElementChild.style.transform = 'scale(' + mini.clientWidth / 1280 + ')';
  }
  positionMenus();
}
function findAction(key) {
  return key && app.querySelector('[data-do="' + CSS.escape(key) + '"]');
}
let previousOverlay = '';
function draw() {
  const overlay = layer || menu || (s.detail ? 'detail' : '');
  const reuse = overlay && overlay === previousOverlay;
  previousOverlay = overlay;
  const old = document.activeElement,
    key = old?.dataset.do,
    field = old?.dataset.field;
  const scrolls = new Map();
  const drafts = [];
  if (screenKey === lastPage) {
    for (const el of app.querySelectorAll('[data-scroll],.dialog,.comparison,.rail,.results,.pop')) {
      if (!el.closest('.preview'))
        scrolls.set(el.dataset.scroll || el.className, [el.scrollLeft, el.scrollTop]);
    }
    for (const input of app.querySelectorAll('form input:not([type=checkbox]),form textarea')) {
      if (!input.closest('.preview')) drafts.push([input.form.dataset.form, input.name, input.value]);
    }
  }
  lastPage = screenKey;
  document.title = systems[system][0] + ' · ' + surfaces[screenKey][0] + ' · Lince';
  const hash = '#' + system + '/' + screenKey + (layer === 'compare' ? '/compare' : '');
  if (location.hash !== hash) history.replaceState(null, '', hash);
  app.className = (layer === 'compare' ? 'comparison-open' : theme()) + (focusMode ? ' focused' : '');
  app.classList.toggle('reuse', !!reuse);
  app.style.setProperty('--accent', accent());
  app.innerHTML = bar() + shell() + overlays();
  if (layer) {
    app.querySelector('.stage').inert = true;
    (app.querySelector('.study') || app.querySelector('.restore')).inert = true;
  } else if (app.querySelector('.card-dialog')) {
    app.querySelector('main').inert = true;
    const nav = app.querySelector('.stage nav');
    if (nav) nav.inert = true;
  }
  for (const el of app.querySelectorAll('[data-scroll],.dialog,.comparison,.rail,.results,.pop')) {
    if (el.closest('.preview')) continue;
    const offset = scrolls.get(el.dataset.scroll || el.className);
    if (offset) el.scrollTo(...offset);
  }
  for (const [form, name, value] of drafts) {
    const input = app.querySelector('[data-form="' + form + '"] [name="' + name + '"]');
    if (input) input.value = value;
  }
  if (pendingScroll) findAction(pendingScroll)?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  if (system === 'folio' && s.detail && !reuse)
    app.querySelector('.inline .record-top')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  pendingScroll = '';
  const focusTarget =
    (pendingFocus ? findAction(pendingFocus) : null) ||
    (layer === 'compare' &&
      ((field === 'example' && app.querySelector('.browse select')) ||
        (key?.startsWith('browse:') && findAction(key)))) ||
    (layer &&
      app.querySelector('#app > .shade [data-autofocus], .comparison, #app > .shade button')) ||
    (menu && app.querySelector('.pop button')) ||
    app.querySelector('[data-autofocus]') ||
    (field && app.querySelector('[data-field="' + field + '"]')) ||
    findAction(key) ||
    app.querySelector('.card-dialog button');
  if (focusTarget && !focusTarget.closest('[inert]')) focusTarget.focus({ preventScroll: true });
  pendingFocus = '';
  resize();
}
function dispatch(action) {
  const [cmd, v] = action.split(':'),
    id = Number(v);
  const previous = menu;
  if (cmd !== 'system') menu = '';
  if (cmd !== 'system' && cmd !== 'close') layer = '';
  switch (cmd) {
    case 'close':
      layer = '';
      pendingFocus = opener;
      break;
    case 'browse':
      browse(v === 'prev' ? -1 : 1);
      break;
    case 'palette':
    case 'prefs':
    case 'compare':
    case 'reset':
      layer = cmd;
      opener = cmd;
      if (cmd === 'compare' && (screenKey === 'popover' || previous === 'card')) menu = 'card';
      break;
    case 'reset-now':
      s = seed();
      focusMode = false;
      go('kanban');
      break;
    case 'pref':
      s.prefs[v] = !s.prefs[v];
      layer = 'prefs';
      break;
    case 'accent':
      s.prefs.accent[system] = id;
      layer = 'prefs';
      break;
    case 'focus':
      focusMode = !focusMode;
      break;
    case 'go':
      go(v);
      break;
    case 'system':
      layer = '';
      system = v;
      if (s.detail) {
        s.noInspector = false;
        pendingScroll = 'open:' + s.selected;
      }
      if (screenKey === 'popover' && !menu && !s.detail) menu = 'card';
      if (menu === 'card') pendingScroll = 'card:' + target;
      break;
    case 'lane': {
      const el = app.querySelector('.board');
      const row = el.querySelector('[data-drop="' + v + '"]');
      el.scrollBy({
        left: row.getBoundingClientRect().left - el.getBoundingClientRect().left,
        behavior: s.prefs.still ? 'instant' : 'smooth',
      });
      return;
    }
    case 'board':
    case 'list':
      s.list = cmd === 'list';
      break;
    case 'favorite':
      s.favorite = !s.favorite;
      notice(s.favorite ? 'Pinned Night atlas' : 'Unpinned Night atlas');
      break;
    case 'filter':
    case 'choose':
      menu = cmd;
      opener = cmd;
      break;
    case 'filter-by':
      s.filter = v;
      s.detail = false;
      break;
    case 'create':
      if (!['kanban', 'popover'].includes(screenKey)) go('kanban');
      s.creating = id;
      s.detail = false;
      pendingScroll = 'create:' + id;
      break;
    case 'cancel-create':
      s.creating = -1;
      break;
    case 'open':
      s.selected = id;
      s.noInspector = false;
      s.detail = system !== 'folio' || s.lastOpen !== id || !s.detail;
      s.lastOpen = id;
      break;
    case 'dismiss':
      s.detail = false;
      s.noInspector = system === 'relay';
      pendingFocus = 'open:' + s.selected;
      break;
    case 'record':
      s.selected = id;
      if (screenKey !== 'time' || previous !== 'choose') go('record');
      break;
    case 'card':
    case 'card-detail':
      menu = cmd;
      target = id;
      opener = action;
      break;
    case 'assign':
      menu = 'assign';
      break;
    case 'assign-to':
      card(target).who = id;
      notice('Assigned to ' + people[id]);
      break;
    case 'move':
      card(target).status = id;
      pendingScroll = 'open:' + target;
      notice('Moved to ' + columns[id]);
      break;
    case 'duplicate': {
      const c = structuredClone(card(target));
      c.id = s.cards.length;
      c.name += ' · copy';
      s.cards.push(c);
      go('kanban');
      pendingScroll = 'open:' + c.id;
      notice('Card duplicated');
      break;
    }
    default:
      surfaceAction(cmd, v);
  }
  if (previous && !menu && !pendingFocus) pendingFocus = opener;
  draw();
}
app.addEventListener('click', (e) => {
  const b = e.target.closest('[data-do]');
  if (b) {
    dispatch(b.dataset.do);
    return;
  }
  if (e.target.dataset.out) dispatch(e.target.dataset.out);
});
document.addEventListener('pointerdown', (e) => {
  if (menu && !layer && !e.target.closest('.pop,.study,.restore')) {
    app.querySelector('.pop')?.remove();
    menu = '';
    for (const b of app.querySelectorAll('.dots.on')) b.classList.remove('on');
  }
});
document.addEventListener('keydown', (e) => {
  const editing = e.target.matches('input,select,textarea,[contenteditable]');
  const search = (e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k';
  const group = e.target.closest('.pop,.results');
  if (e.key === 'Escape') {
    if (layer || menu) dispatch('close');
    else if (s.creating !== -1) dispatch('cancel-create');
    else if (s.detail) dispatch('dismiss');
    else if (focusMode) dispatch('focus');
    else e.target.blur();
    return;
  } else if (e.key === 'Enter' && e.target.dataset.field?.startsWith('name:')) {
    e.preventDefault();
    e.target.blur();
    return;
  } else if ((group || e.target.dataset.live === 'search') && ['ArrowUp', 'ArrowDown'].includes(e.key)) {
    const items = [
      ...app.querySelectorAll(group ? '.' + group.classList[0] + ' button' : '.results button'),
    ];
    const index = items.indexOf(e.target);
    e.preventDefault();
    items[(index + (e.key === 'ArrowUp' ? -1 : 1) + items.length) % items.length]?.focus();
    return;
  } else if (e.target.dataset.live === 'search' && e.key === 'Enter') {
    app.querySelector('.results button')?.click();
    return;
  } else if (e.target.classList.contains('choice') && ['Enter', ' '].includes(e.key)) {
    e.preventDefault();
    e.target.click();
    return;
  }
  if (search || (!editing && e.key === '/')) {
    e.preventDefault();
    dispatch('palette');
    return;
  }
  if (editing || e.ctrlKey || e.metaKey || e.altKey || (layer && layer !== 'compare')) return;
  if ('1234'.includes(e.key)) dispatch('system:' + directions[Number(e.key) - 1]);
  if (layer) {
    if (layer === 'compare' && ['[', ']'].includes(e.key))
      dispatch(e.key === '[' ? 'browse:prev' : 'browse:next');
    return;
  }
  if (e.key.toLowerCase() === 'f') dispatch('focus');
  if (['[', ']'].includes(e.key))
    dispatch(
      'go:' + keys[(keys.indexOf(screenKey) + (e.key === '[' ? -1 : 1) + keys.length) % keys.length]
    );
});
app.addEventListener('input', (e) => {
  const el = e.target,
    key = el.dataset.live;
  if (key === 'search') {
    const results = app.querySelector('.results');
    results.innerHTML = searchItems(el.value);
    results.scrollTop = 0;
  }
  if (el.isContentEditable) {
    const [prop, id] = el.dataset.field.split(':');
    const text = el.innerText.trim();
    if (text || prop === 'note') card(id)[prop] = text;
  }
});
app.addEventListener('focusout', (e) => {
  const el = e.target;
  if (!el.isContentEditable || !el.isConnected) return;
  const [prop, id] = el.dataset.field.split(':');
  if (!el.innerText.trim()) el.textContent = card(id)[prop];
  const title = findAction('open:' + id);
  if (title && prop === 'name') title.textContent = card(id).name;
  const text = title?.closest('.copy').querySelector('p');
  if (text && prop === 'note') text.textContent = card(id).note;
});
app.addEventListener('change', (e) => {
  const el = e.target,
    [key, id] = (el.dataset.field || '').split(':');
  if (el.dataset.check) {
    const [n, i] = el.dataset.check.split(':');
    card(n).items[i].done = el.checked;
    checkRule();
  } else if (key === 'status') card(id).status = Number(el.value);
  else if (key === 'person') card(id).who = Number(el.value);
  else if (key === 'example') {
    go(keys[Number(el.value)]);
    layer = 'compare';
  } else if (key) changeSurface(key, el.value);
  else return;
  draw();
  if (el.dataset.check)
    app.querySelector('[data-check="' + el.dataset.check + '"]')?.focus({ preventScroll: true });
});
app.addEventListener('submit', (e) => {
  e.preventDefault();
  const f = e.target,
    data = Object.fromEntries(new FormData(f)),
    [key, id] = f.dataset.form.split(':');
  for (const k in data) data[k] = data[k].trim();
  if (key === 'create' && data.name) {
    const c = {
      id: s.cards.length,
      status: s.creating,
      name: data.name,
      who: Number(s.filter) || 0,
      items: [],
      tag: '',
      img: '',
      note: '',
    };
    s.cards.unshift(c);
    s.creating = -1;
    pendingScroll = 'open:' + c.id;
  } else if (key === 'item' && data.text) {
    card(id).items.push({ name: data.text, done: false });
    f.reset();
    checkRule();
  } else if (!['item', 'create'].includes(key)) submitSurface(key, data, f);
  draw();
  if (key === 'item')
    app.querySelector('[data-form="item:' + id + '"] input')?.focus({ preventScroll: true });
});
app.addEventListener('dragstart', (e) => {
  const c = e.target.closest('[draggable=true]');
  if (!c) return;
  e.dataTransfer.setData('application/lince', c.dataset.id);
  c.classList.add('moving');
});
app.addEventListener('dragover', (e) => {
  if (!e.dataTransfer.types.includes('application/lince')) return;
  const col = e.target.closest('.lane');
  if (col) {
    e.preventDefault();
    col.classList.add('over');
  }
});
app.addEventListener('dragleave', (e) => {
  const col = e.target.closest('.lane');
  if (col && !col.contains(e.relatedTarget)) col.classList.remove('over');
});
app.addEventListener('dragend', () =>
  app.querySelectorAll('.over,.moving').forEach((el) => el.classList.remove('over', 'moving'))
);
app.addEventListener('drop', (e) => {
  const col = e.target.closest('.lane'),
    payload = e.dataTransfer.getData('application/lince');
  if (col && payload && card(payload)) {
    e.preventDefault();
    target = Number(payload);
    dispatch('move:' + col.dataset.drop);
  }
});
let smallScreen = narrow();
window.addEventListener('resize', () => {
  if (smallScreen !== narrow()) {
    smallScreen = narrow();
    draw();
  } else resize();
});
window.addEventListener('hashchange', route);
setInterval(clockTick, 500);
document.addEventListener(
  'scroll',
  (e) => {
    if (e.target.classList?.contains('board') && !e.target.closest('.preview')) {
      const lanes = e.target.querySelectorAll('.lane');
      const left = e.target.getBoundingClientRect().left;
      const index = [...lanes].findIndex((col) => col.getBoundingClientRect().left >= left - 10);
      s.lane = Math.max(0, index);
      app
        .querySelectorAll('.lane-index button')
        .forEach((button, i) => button.classList.toggle('on', i === s.lane));
    }
    if (menu && e.target !== app.querySelector('.pop')) positionMenus();
  },
  true
);

// The same commands work from a card menu, its keyboard equivalent or right-click.
app.addEventListener('contextmenu', (e) => {
  const cardEl = e.target.closest('.card-content');
  if (!cardEl || cardEl.closest('[inert]')) return;
  e.preventDefault();
  dispatch('card:' + cardEl.parentElement.dataset.id);
});

// Preview width follows the pointer. The stepper is the keyboard alternative.
app.addEventListener('pointerdown', (e) => {
  if (!e.target.matches('.placement > i')) return;
  const grip = e.target,
    box = grip.parentElement;
  const direction = grip.matches(':nth-of-type(1),:nth-of-type(3)') ? -1 : 1;
  const initial = box.offsetWidth;
  const measure = app.querySelector('[data-measure="width"]');
  grip.setPointerCapture(e.pointerId);
  grip.onpointermove = (move) => {
    const w = initial + direction * 2 * (move.clientX - e.clientX);
    s.layout.width = Math.max(280, Math.min(840, Math.round(w / 40) * 40));
    measure.textContent = s.layout.width + ' px';
    box.style.setProperty('--size', s.layout.width + 'px');
  };
  grip.onlostpointercapture = () => {
    grip.onpointermove = null;
    draw();
  };
});

// Explain compact controls without adding permanent labels to the workspace.
let hintTimer;
function clearHint() {
  clearTimeout(hintTimer);
  app.querySelector('.hint')?.remove();
}
function explain(e) {
  if (e.pointerType === 'touch') return;
  const button = e.target.closest('[data-hint]');
  if (!button || button.closest('[inert]') || button.contains(e.relatedTarget)) return;
  clearHint();
  hintTimer = setTimeout(() => {
    if (!button.isConnected || !button.matches(':hover,:focus-visible')) return;
    const tip = document.createElement('div');
    tip.className = 'hint';
    tip.setAttribute('aria-hidden', 'true');
    tip.textContent = button.dataset.hint;
    app.append(tip);
    const rect = button.getBoundingClientRect();
    const left = Math.max(
      8,
      Math.min(rect.x + (rect.width - tip.offsetWidth) / 2, innerWidth - tip.offsetWidth - 8)
    );
    tip.style.left = left + 'px';
    tip.style.top =
      (rect.y < tip.offsetHeight + 20 ? rect.bottom + 8 : rect.y - tip.offsetHeight - 8) + 'px';
  }, 380);
}
app.addEventListener('pointerover', explain);
app.addEventListener('focusin', (e) => {
  if (e.target.matches(':focus-visible')) explain(e);
});
app.addEventListener('pointerout', (e) => {
  if (!e.target.closest('[data-hint]')?.contains(e.relatedTarget)) clearHint();
});
for (const event of ['pointerdown', 'focusout', 'keydown', 'scroll'])
  app.addEventListener(event, clearHint, true);

route();
