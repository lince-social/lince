// Native control roles and captions survive all three layouts. Groups change where an action lives.
const units = {
  9: {
    0: 'Identity',
    7: 'Disclose a contact',
    17: 'Signed evidence',
    22: 'Contact paths',
    40: 'Transfer evidence',
    60: 'Activity',
    69: 'Requests',
    79: 'Sharing',
    95: 'Profile claims',
    111: 'Local summaries',
  },
  10: { 0: 'Source', 4: 'Playback', 8: 'Signal storage' },
  13: { 0: 'Packages', 7: 'My components' },
  19: { 0: 'Test devices', 9: 'Stop & volume' },
  20: { 0: 'Tools', 9: 'Clipboard & export' },
  23: {
    0: 'Personal folder',
    5: 'Folder syncs',
    8: 'Sources',
    21: 'Send a copy',
    33: 'Move data',
    43: 'Plugins',
    49: 'Workspaces',
    69: 'Permissions',
    97: 'People & roles',
    116: 'Remote access',
    123: 'Activity',
  },
  24: { 0: 'Local Organ', 15: 'Switch Organ', 25: 'Identity & pairing', 29: 'File sync' },
  27: { 0: 'Query', 22: 'Order & aggregate', 29: 'Properties', 52: 'Limit & results' },
  32: { 0: 'Request', 25: 'Voice input', 43: 'Speech & replies', 56: 'Routing' },
  35: { 0: 'Capture', 6: 'Recordings' },
  37: { 0: 'Meal plan', 16: 'Targets', 32: 'Personal overrides', 51: 'Save & solve' },
  39: { 0: 'Editor', 12: 'Language tools', 20: 'Files' },
  43: { 0: 'Position', 10: 'Measurements', 17: 'Directions' },
  44: {
    0: 'Case & seed',
    26: 'Checks',
    46: 'Quantity check',
    72: 'Limits',
    79: 'Playback',
    87: 'Assumptions',
    108: 'Evidence',
  },
  48: { 0: 'Objects', 14: 'Rooms', 26: 'Lights', 45: 'Floor editor' },
  49: { 0: 'Calibration', 9: 'Connection', 14: 'Projector', 19: 'Hardware', 27: 'Fiote' },
  64: { 0: 'Dimensions', 16: 'STEP review', 28: 'Approval', 38: 'IFC exchange', 50: 'Properties' },
  100: {
    0: 'Suites',
    17: 'Conversation',
    20: 'Workspaces',
    38: 'Signals',
    59: 'Models',
    79: 'Scene',
    95: 'Placement',
    108: 'Mechanisms',
    119: 'Electronics',
    138: 'UI & scripts',
    150: 'Places',
  },
  101: {
    0: 'Electrical',
    39: 'Thermal',
    54: 'Rotation',
    59: 'Translation',
    68: 'Hydraulic',
    77: 'Stock and flow',
    86: 'Signal',
  },
  124: { 0: 'Trigger & hold', 9: 'Hatch', 16: 'Pulse' },
  125: { 0: 'Lamp A', 7: 'Lamp B', 13: 'Comparison' },
  132: { 0: 'Specimen', 11: 'Copies', 15: 'Observers', 22: 'Study', 32: 'Result' },
  139: { 0: 'General', 28: 'Appearance', 39: 'Selection', 42: 'Rules', 54: 'Deletion' },
  141: {
    0: 'Theme',
    26: 'Overrides',
    35: 'Interface',
    65: 'Canvas',
    83: 'Sands',
    101: 'Clock',
    131: 'Connections',
    149: 'More settings',
  },
  142: { 0: 'Workspaces', 27: 'Trash & documents' },
  144: { 0: 'Bindings', 22: 'Commands' },
  151: {
    0: 'Transform',
    27: 'Material & light',
    60: 'Texture',
    67: 'Placement',
    77: 'Grouping',
    87: 'Sand settings',
    95: 'Text',
  },
  152: { 0: 'Component', 13: 'Parts', 19: 'Part properties' },
  174: { 0: 'Desktop', 22: 'Displays & input', 30: 'Windows', 47: 'Applications' },
};
const instructions = {
  9: 'Read only the disclosures permitted to the acting Person.',
  23: 'A folder mirror, a one-time copy and a complete Record move have different effects.',
  28: 'Choose a field for each part or reuse an existing definition.',
  44: 'Run a private case against a seed. The example keeps your source Cell separate.',
  49: 'Calibration binds physical surfaces to workspace placements.',
  64: 'Review a proposed solid before accepting geometry or exporting a file.',
  125: 'Preview a single draft before adopting its exact values.',
  151: 'Placement changes how the Sand appears. The underlying Record stays intact.',
};
function splitRows() {
  const all = rows();
  let cuts =
    page && !([44, 141].includes(current) || (current === 32 && page === 'Assistant'))
      ? {}
      : units[current] || {};
  if (current === 30 && page === 'Trust and contact paths')
    cuts = Object.fromEntries(Object.entries(units[9]).map(([i, v]) => [+i + 33, v]));
  if (current === 24 && page === 'Mail')
    cuts = { 12: 'Outgoing mail', 19: 'Carry sealed mail', 30: 'Offers & requests', 50: 'Answer & accept' };
  if (current === 24 && page === 'Discovery')
    cuts = {
      12: 'My posts',
      19: 'Announcement',
      46: 'Availability & service',
      61: 'Directory',
      66: 'From a Record',
      70: 'Local search',
    };
  if (current === 44 && page && all[46]?.[1] !== 'Name') {
    const start = all.findIndex((a) => a[1] === 'Name');
    if (start > 35)
      cuts = Object.fromEntries(
        Object.entries(cuts).map(([i, v]) => [+i >= 46 ? +i + (start - 46) : +i, v])
      );
  }
  let group,
    groups = [],
    count = 0;
  function next(title) {
    group = { title, inline: [], controls: [] };
    groups.push(group);
    count = 0;
  }
  const subject = nowEntry(),
    nav = initialGroups[current] || [];
  const nativeText = all.filter((r) => r[0] === 'field' || r[0] === 'combo').map((r) => r[1]);
  next(cuts[0] || page || baseName[current] || (current >= 51 && current <= 136 ? 'Inputs' : 'Controls'));
  for (let i = 0; i < all.length; i++) {
    const [role, l, v, , h] = all[i];
    if (page && current === 166) {
      const before = Object.keys(subject.pages),
        j = before.indexOf(page),
        floor = j ? subject.pages[before[j - 1]].rows.length : 33;
      if (i < floor) continue;
    }
    if (page && current === 23 && i < 137) continue;
    if (!page && current === 166 && i >= 22 && i <= 31) continue;
    if (current === 6 && page && i <= 13) continue;
    if (current === 32 && page && i < 5) continue;
    if (current === 30 && page === 'Trust and contact paths' && i < 33) continue;
    if (current === 24 && page && i < 12) continue;
    if (current === 141 && page && i <= 15) continue;
    if (i > 0 && all[i - 1][0] === 'slider' && role === 'label' && all[i - 1][2] === v) continue;
    if (
      role === 'button' &&
      (/Remove this Castle from the workspace/.test(l) || (l === 'Remove' && i === 0))
    )
      continue;
    if ((isEdit() || current === 166 || current === 174) && i < 14) continue;
    if (cuts[i] && i) next(cuts[i]);
    if (role === 'group' || role === 'tabs' || role === 'row' || role === 'window') continue;
    if ((role === 'list' || role === 'image') && !v) continue;
    if (
      role === 'label' &&
      (!l ||
        nativeText.includes(l) ||
        (!v &&
          (l === subject.name ||
            l === subject.name.replace(' Castle', '') ||
            l === group.title ||
            l === page)) ||
        v === '')
    )
      continue;
    if (role === 'label' && i > 0 && all[i - 1][0] === 'combo' && all[i - 1][2] === l) continue;
    if (role === 'button' && nav.includes(l) && !(current === 32 && v)) continue;
    if (role === 'tab' && current === 6) continue;
    if (
      role === 'label' &&
      v === null &&
      !/^[-.\d]/.test(l) &&
      h >= 20 &&
      l.length < 54 &&
      count >= 4 &&
      all.length >= 16 &&
      !Object.keys(cuts).length
    ) {
      next(l);
      continue;
    }
    if (!Object.keys(cuts).length && count > 14 && role !== 'label' && i < all.length - 3) {
      const text = l.replace(/…$/, '');
      next(text.length > 38 ? 'More controls' : text);
    }
    if (
      role === 'label' &&
      v == null &&
      l.length > 62 &&
      count === 0 &&
      !group.inline.length &&
      l.length < 600
    ) {
      group.inline.push(l);
      continue;
    }
    group.controls.push(i);
    count++;
  }
  return groups.filter((g) => g.controls.length || g.inline.length);
}
const selectOptions = {
  'Match conditions': ['All', 'Any'],
  Aggregation: ['None', 'Count', 'Sum'],
  'Changing source resets query options': ['Record', 'Fact'],
  Sort: ['Sort: attention', 'Newest', 'Oldest'],
  'Assigned Roles': ['Choose Role…', 'Viewer', 'Editor'],
  Condition: [],
  Token: ['FontSize', 'Ink', 'CanvasBackground', 'Accent', 'SandBorder'],
  Theme: ['Lince Dark', 'Lince Light', 'Moss', 'Comfy Pink'],
  'Width mode': ['Fixed', 'Fit contents', 'Fill parent'],
  'Height mode': ['Fixed', 'Fit contents', 'Fill parent'],
  'Drawing tool': ['Square', 'Circle', 'Polygon'],
  'Selected Area': ['Square area 1', 'Circle area 1'],
  'Use preset': ['Use preset…', 'Transfer', 'Loan'],
  Shape: ['Square', 'Circle', 'Polygon'],
  Force: ['Attract', 'Repel', 'Off'],
  'Choose room': ['Room'],
  Recipient: ['Local Lince', 'Development Fiote'],
  'Time zone': ['UTC', 'America/Sao_Paulo'],
};
const shortActions = {
  'Run this query and keep results live': 'Run live',
  'Stop receiving results': 'Stop',
  'Save this query as a named Protein. An existing slug updates that Protein.': 'Save Protein',
  'Remove this Castle from the workspace': 'Remove Castle',
  'Open saved Proteins': 'Saved Proteins',
  'Send assistant request': 'Send request',
  'Add a property sort. Earlier rules have higher priority.': 'Add property sort',
  'Add a numeric assertion priority': 'Assertion priority',
  'Add a nested group': 'Nested group',
  'Licenses and credits': 'Credits',
  'Edit floor topology: hills, valleys, slopes and other ground-height effects.': 'Floor topology',
};
const verbIcon = (l) => {
  if (/^Add |^New |^Create |^\+ /.test(l)) return 'plus';
  if (/^Run\b|^Play|^Start /.test(l)) return 'play';
  if (/^Stop|^Pause/.test(l)) return 'pause';
  if (/^Save|^Apply|^Accept|^Adopt/.test(l)) return 'check';
  if (/^Open |^Browse/.test(l)) return 'folder-open';
  if (/^Search|^Find /.test(l)) return 'search';
  if (/^Undo|^Reset|^Restore/.test(l)) return 'rotate-ccw';
  if (/^Remove|^Delete|^Discard/.test(l)) return 'trash-2';
  if (/^Refresh|^Reload/.test(l)) return 'refresh-cw';
  if (/^Copy /.test(l)) return 'copy';
  if (/^Previous/.test(l)) return 'chevron-left';
  if (/^Next /.test(l)) return 'chevron-right';
  if (/^Send/.test(l)) return 'send';
  return '';
};
function caption(i) {
  let [t, l, v] = rows()[i];
  if (l === 'Include this data') return rows()[i - 1][1];
  if (l === 'Reload workspace settings') return l;
  if (/^(Save runs in|Seed and case folder|Saved run)$/.test(l)) return v || 'Choose';
  return shortActions[l] || (v && v.length < 65 && t === 'button' && !/^\W$/.test(v) ? v : l);
}
function rowHtml(i, primary = false, force = false) {
  const [t, l, v, w, h, attr = ''] = rows()[i];
  const val = valueAt(i),
    key = 'native-' + i;
  if (t === 'group' || t === 'tabs' || t === 'window') return '';
  if (t === 'label' || t === 'list' || t === 'row' || t === 'image') {
    if (!force && (v === '' || l === '')) return '';
    if (v != null) return `<div class="readout"><span>${E(l)}</span><output>${E(v)}</output></div>`;
    if (l.length < 45 && h >= 20) return sectionTitle(l);
    return `<p class="line-note ${/^\s*[-.\d]+\s+/.test(l) ? 'matrix' : ''}">${E(l)}</p>`;
  }
  if (t === 'field') {
    const secret = /password|private key|api key|passphrase|pairing code/i.test(l);
    const big =
      !secret &&
      (v?.includes('\n') ||
        v?.length > 58 ||
        h >= 64 ||
        /\b(description|script|assistant request|json|assertions|body|notes|license text)\b/i.test(l));
    const short =
      !secret &&
      !big &&
      (numeric(val) || /number|year|\(seconds\)|\(minutes\)|^amount$|^quantity$/i.test(l));
    const code = /(JSON|script|WGSL|schema|fragment|code)/i.test(l);
    const f = field(
      key,
      l,
      secret ? '' : val,
      secret ? 'password' : big ? 'textarea' : 'text',
      `data-index="${i}" autocomplete="off" ${short ? 'inputmode="decimal"' : ''} ${secret ? 'placeholder="Demo values only"' : ''}`
    );
    return f.replace('class="field ', `class="field ${short ? 'short' : ''} ${code ? 'code' : ''} `);
  }
  if (t === 'combo') {
    const choices = [...new Set([val, ...(selectOptions[l] || [])])].filter(Boolean);
    return choices.length > 1
      ? pick(key, l, choices, val, `data-index="${i}"`)
      : `<div class="field"><span>${E(l)}</span>${button('native', val || l, 'chevrons-up-down', 'single', { i }, l)}</div>`;
  }
  if (t === 'slider') {
    const max = ['Red', 'Green', 'Blue'].includes(l) ? 255 : l === 'Area force strength' ? 1000 : 100;
    return `<label class="ranger"><span>${E(l)}</span><input aria-label="${E(l)}" type="range" data-key="${key}" data-index="${i}" min="0" max="${max}" value="${parseFloat(val) || 0}"><output>${E(val)}</output></label>`;
  }
  const pressed =
    sessions().toggles?.[i] ??
    (attr.includes('checked') || attr.includes('selected') || /^[●✓]|: On$/.test(l));
  if (t === 'check' || l === 'Include this data' || /^[✓○]/.test(l)) {
    return `<label class="tick"><input data-key="${key}" data-toggle="${i}" type="checkbox" ${pressed ? 'checked' : ''}>${E(caption(i).replace(/^[✓○] /, ''))}</label>`;
  }
  const text = sessions().renamed?.[i] || caption(i);
  if (current === 44 && [7, 9, 11].includes(i))
    return button('native', text, 'chevrons-up-down', 'single', { i }, l);
  if (/: (off|on)$/i.test(text))
    return `<button class="toggle-control" type="button" data-action="native" data-i="${i}" role="switch" aria-checked="${/: on$/i.test(text)}"><span>${E(text.slice(0, text.lastIndexOf(':')))}</span><i></i></button>`;
  return button(
    'native',
    text,
    verbIcon(l),
    (primary ? 'primary ' : '') +
      (pressed ? 'active ' : '') +
      (/^(Remove|Delete)\b/.test(l) ? 'danger' : ''),
    { i },
    l
  );
}
function controls(indices, main = false) {
  let html = '',
    buttons = [];
  const flush = () => {
    if (buttons.length) {
      html += rail(...buttons);
      buttons = [];
    }
  };
  const first = indices.find(
    (i) =>
      /^Run |^Preview |^Check |^Open |^Accept |^Add |^Apply |^Save |^Start |^Create |^Compare |^Load |^Search$|^Solve|^Regenerate/.test(
        rows()[i][1]
      ) && rows()[i][0] === 'button'
  );
  for (const i of indices) {
    const row = rows()[i];
    if (!row) continue;
    const node = rowHtml(i, main && i === first);
    if (!node) continue;
    if (row[0] === 'button' || row[0] === 'check' || row[0] === 'tab') buttons.push(node);
    else {
      flush();
      html += node;
    }
  }
  flush();
  return html;
}
function rangeRows(a, b = rows().length) {
  return rows()
    .map((r, i) => i)
    .slice(a, b);
}
function genericParts() {
  const e = nowEntry(),
    sections = splitRows();
  const pieces = sections.map(({ title, inline, controls: ids }, i) => {
    const all = inline.map((txt) => note(txt)).join('') + controls(ids, true);
    return part(title, all);
  });
  return pieces.length ? pieces : [part(e.name, note('No controls are exposed in this placement.'))];
}
const part = (title, body, icon = '') => ({ title, body, icon });
function intro(title, desc = '', side = '') {
  return `<div class="intro"><div><h2>${E(title)}</h2>${desc ? note(desc) : ''}</div>${side}</div>`;
}
function navigation(mode) {
  const n = current,
    s = initialGroups[n];
  const more = Object.keys(nowEntry().pages || {});
  const tabs =
    s || (more.length && ![27, 28, 29, 30, 33].includes(n) ? [baseName[n] || 'Overview', ...more] : null);
  if (!tabs) return '';
  if (mode === 'leaf' && tabs.length > 4) {
    const here = page || baseName[n] || 'Overview',
      i = tabs.indexOf(here);
    return `<div class="chapter-nav">${bare('page', 'arrow-left', 'Previous page', { page: i > 1 ? tabs[i - 1] : i === 0 ? tabs.at(-1) : '' })}
    <label>${pad(i + 1)} / ${pad(tabs.length)}
    <select data-choose="page" aria-label="Choose page">${tabs.map((k, j) => `<option ${here === k ? 'selected' : ''} value="${E(j ? k : '')}">${E(k)}</option>`).join('')}</select></label>
    ${bare('page', 'arrow-right', 'Next page', { page: tabs[i + 1] || '' })}</div>`;
  }
  return `<div class="destinations" aria-label="${E(nowEntry().name)} sections">${tabs.map((k) => button('page', k === 'Memento mori. Clock controls' ? 'Clock' : k, '', (page || baseName[n] || 'Overview') === k ? 'active' : '', { page: k === (baseName[n] || 'Overview') ? '' : k })).join('')}${bare('destinations', 'chevrons-up-down', 'All pages', {}, 'page-menu')}</div>`;
}
function status(text, cls = '') {
  return `<div class="statusline ${cls}"><i></i>${E(text)}</div>`;
}
function reportHtml() {
  const snap = state().result;
  if (!snap) return '';
  const stale = snap.source !== fingerprint();
  return `<section class="report">${intro(stale ? 'Previous sample' : 'Native sample', snap.name, bare('dismissResult', 'x', 'Close result'))}
  ${stale ? issue('The draft has changed. This reading is from the original inputs.') : ''}
  ${snap.notes.map(([k, v]) => (v ? `<div class="readout"><span>${E(k)}</span><output>${E(v)}</output></div>` : note(k))).join('')}</section>`;
}
function actionPanel() {
  return `<div class="native-list">${rows()
    .map((r, i) =>
      ['group', 'tabs', 'window'].includes(r[0])
        ? ''
        : `<div class="source-row" data-match="${E(r[1].toLowerCase())}"><small>${E(r[0])} · ${r[3]}×${r[4]}</small>${rowHtml(i, false, true)}</div>`
    )
    .join('')}</div>`;
}
