// Work on the same sample Records from the query, the board and the individual editor.
function matched() {
  const q = state(),
    ops = {
      '=': (x, y) => x === y,
      '<': (x, y) => x < y,
      '>': (x, y) => x > y,
      '≤': (x, y) => x <= y,
      '≥': (x, y) => x >= y,
    };
  const limit = Number(valueAt(53)) || records.length;
  return records
    .filter((r) => {
      const tests = q.conditions.map(([name, term, not]) => {
        const search = term.toLowerCase().trim();
        const hit = name.startsWith('Quantity')
          ? ops[name.split(' ')[1]](r.qty, Number(search))
          : name === 'Text contains'
            ? queryText(r.title + ' ' + r.body, search)
            : name === 'Kind'
              ? r.kind === search
              : name === 'Slug'
                ? r.slug === search.replace('@', '')
                : name === 'Identity'
                  ? r.kind === search
                  : name === 'Assertion'
                    ? r.tag === search.replace('#', '')
                    : name === 'Work date'
                      ? [r.start, r.due].includes(search)
                      : name === 'Organ' || name === 'Organ in'
                        ? ['local-organ', 'local lince'].includes(search)
                        : false;
        return not ? !hit : hit;
      });
      return !tests.length || (q.match === 'Any' ? tests.some(Boolean) : tests.every(Boolean));
    })
    .sort((a, b) =>
      q.sort === 'Title' ? a.title.localeCompare(b.title) : q.sort === 'Quantity' ? a.qty - b.qty : 0
    )
    .slice(0, limit);
}
const recordButton = (
  r,
  show = true
) => `<button class="record-row" data-action="record" data-i="${records.indexOf(r)}">${I(r.kind === 'rule' ? 'workflow' : 'file-text', 17)}
 <span class="title"><b>${E(r.title)}</b><small>@${E(r.slug)} · #${E(r.tag)}</small></span>
 ${show ? `<span class="amount ${r.qty < 0 ? 'need' : ''}">${r.qty > 0 ? '+' : ''}${E(r.qty)} ${E(r.unit)}</span>` : ''}${iconArrow()}</button>`;
function resultList() {
  const q = state(),
    hits = q.hits || [],
    sum = hits.reduce((acc, r) => acc + r.qty, 0);
  return (
    `<div class="results-head">${status(q.live ? 'Live' : q.hits ? 'Previous result' : 'Draft', q.live ? 'ok' : '')}<span>${hits.length} ${hits.length === 1 ? 'row' : 'rows'}</span></div>` +
    (q.agg && q.agg !== 'None'
      ? `<div class="big-number">${q.agg === 'Count' ? hits.length : sum} <small>${E(q.agg)}</small></div>`
      : '') +
    (hits.length
      ? hits.map((r) => recordButton(r, q.qty !== false)).join('')
      : note(
          q.hits ? 'No matching Records in this Cell.' : 'Run the query to see matching Records.',
          'search'
        )) +
    rail(
      button('presentation', 'Change presentation', 'sliders-horizontal'),
      jump(34, 'Relation view', 'network')
    )
  );
}
function queryParts() {
  const q = state();
  if (!q.conditions) {
    q.conditions = [['Quantity <', '0', false]];
    q.live = true;
    q.hits = matched();
  }
  const labels = item(167)
    .rows.filter((r) => r[0] === 'button')
    .map((r) => r[1]);
  const condition = (c, i) => `<div class="predicate">
   ${button('negate', c[2] ? 'Is not' : 'Is', '', 'quiet', { i })}
   <select aria-label="Condition" data-key="condition-${i}">${labels.map((l) => `<option ${l === c[0] ? 'selected' : ''}>${E(l)}</option>`).join('')}</select>
   <input data-key="term-${i}" aria-label="${c[0] === 'Kind' ? 'Record kind' : 'Property value'}" value="${E(c[1])}" placeholder="${c[0] === 'Kind' ? 'plain' : 'Value'}">
   ${bare('removeCondition', 'x', 'Remove condition ' + (i + 1), { i })}</div>`;
  const block =
    intro('Filters', '', switcher('match', ['All', 'Any'], q.match || 'All')) +
    q.conditions.map(condition).join('') +
    rail(
      button('condition', 'Add a condition', 'plus', 'subtle'),
      button('nest', 'Nested group', 'combine', 'quiet')
    ) +
    (q.nested
      ? note(
          'Nested groups are available in the native editor. This sample evaluates the top-level filters.'
        )
      : '') +
    issue() +
    rail(
      button(
        'runQuery',
        q.live ? 'Run again' : 'Run live',
        'play',
        'primary',
        {},
        'Run this query and keep results live'
      ),
      q.live ? button('stopQuery', 'Stop', 'pause') : '',
      button('saveQuery', 'Save', 'bookmark')
    );
  const name =
    field('name', 'Name', q.name ?? 'Open work') +
    field('slug', 'Slug', q.slug ?? 'open-work') +
    controls([14, 15, 53]) +
    button('saved', 'Open saved Proteins', 'folder-open');
  const fields =
    pick('sort', 'Sort by', ['Native order', 'Title', 'Quantity'], q.sort) +
    pick('agg', 'Aggregation', ['None', 'Count', 'Sum'], q.agg) +
    rail(button('presentation', 'Choose properties', 'columns-2')) +
    sectionTitle('Include') +
    '<div class="ticks">' +
    rangeRows(32, 52)
      .filter((i) => i % 2 === 1)
      .map((i) => rowHtml(i))
      .join('') +
    '</div>';
  return [
    part('Query', block, 'filter'),
    part('Source & limit', name, 'database'),
    part('Sort & fields', fields, 'list-filter'),
    { ...part('Results', resultList(), 'rows-3'), result: true },
  ];
}
function editorParts() {
  const q = state(),
    r = (q.edit ??= { ...selected() });
  const val = (key, l, t) => field('record-' + key, l, r[key] ?? '', t);
  const base =
    `<div class="editor-title">${val('title', 'Title')}</div>` +
    `<div class="row2">${val('slug', 'Slug')}${val('qty', 'Quantity')}</div>` +
    `<div class="meaning">${meaning(r.qty)}</div>` +
    val('tag', 'Assertions') +
    val('body', 'Description', 'textarea') +
    issue() +
    rail(
      button('saveRecord', q.isNew ? 'Create Record' : 'Save changes', 'check', 'primary'),
      button('discardRecord', 'Cancel', 'rotate-ccw'),
      button('blankRecord', 'New', 'plus')
    );
  const work =
    val('start', 'Start', 'date') +
    val('due', 'Due', 'date') +
    val('estimate', 'Estimate (minutes)', 'number') +
    (q.assigned ? val('assignee', 'Assignee') : '') +
    (q.log ? val('log', 'Work log', 'textarea') : '') +
    rail(button('assign', 'Add assignee', 'user-round-plus'), button('log', 'Add work log', 'clock-3')) +
    button('saveRecord', 'Save changes', 'check', 'primary');
  const find =
    field('searchRecords', 'Find a Record', q.searchRecords || '', 'search') +
    `<div class="lookup">${filteredRecords(q.searchRecords)}</div>` +
    rail(jump(31, 'Find or create a Command', 'terminal'), jump(41, 'Assertions'), jump(34, 'Relations'));
  return [
    part('Record', base, 'file-text'),
    part('Work', work, 'calendar'),
    { ...part('Find or create', find, 'search'), result: true },
  ];
}
function meaning(v) {
  return !v || +v === 0
    ? 'Zero · neither a need nor a contribution'
    : Number.isFinite(+v)
      ? +v < 0
        ? 'Negative · Need'
        : 'Positive · Contribution'
      : 'Enter a signed number.';
}
function filteredRecords(search = '') {
  return (
    records
      .filter((r) => queryText([r.title, r.body, r.slug, r.tag].join(' '), search))
      .map((r) => recordButton(r))
      .join('') || note('No matching Records.')
  );
}
function contacts() {
  const s = state();
  if (page === 'Add contact') {
    return [
      part(
        'Pairing code',
        intro('Pair with an Organ', 'Only use a code from someone you trust.') +
          field(
            'pair',
            'Pairing code',
            s.pair || '',
            'textarea',
            'placeholder="lince1|…" autocomplete="off"'
          ) +
          field('nickname', 'Local contact name', s.nickname ?? 'Luna') +
          issue() +
          rail(
            button('pair', 'Add known contact', 'user-round-plus', 'primary'),
            button('demoCode', 'Try sample code', 'scan', 'quiet')
          ),
        'contact'
      ),
      part(
        'Image or camera',
        field('camera', 'Camera number', s.camera || '0', 'number', 'min="0"') +
          rail(action('Scan with camera', 'camera'), action('Read QR image', 'image')) +
          note('Camera access is off in this study.', 'lock-keyhole'),
        'scan'
      ),
      ...(s.contacts?.length
        ? [part('Local contacts', s.contacts.map((n) => note(n, 'contact')).join(''))]
        : []),
    ];
  }
  if (!page) {
    return [
      part(
        'This Cell',
        intro('Local Lince', 'Default Organ in this practice Cell', status('Connected', 'ok')) +
          (s.contacts || []).map((n) => note(n, 'contact')).join('') +
          rail(
            action('Reload selected Organ', 'refresh-cw'),
            button('page', 'Add contact', 'plus', 'primary', { page: 'Add contact' })
          ) +
          note('Personal pairing codes stay hidden in the study.', 'lock-keyhole') +
          rail(action('Copy code', 'copy'), action('Compare or recover Organ owner identity'))
      ),
      part('Switch Organ', controls(rangeRows(15, 25), true)),
      part('File sync', controls(rangeRows(29), true)),
      part('Connection', controls([9, 10, 11])),
    ];
  }
  const parts = genericParts();
  if (page === 'Nearby')
    parts[0].body += rail(
      button('nearby', 'Discovery settings', 'settings', 'primary'),
      button('page', 'Add contact', 'plus', '', { page: 'Add contact' })
    );
  return parts;
}
function transfer() {
  if (page === 'Transport') {
    const s = state(),
      journey = s.journey || 'Summary';
    const tools = ['Summary', 'Journeys', 'Journey details', 'Journey options', 'Route map'];
    const body =
      intro('Transport workspace', '', button('page', 'Back', 'arrow-left', '', { page: '' })) +
      pick('journey', 'View', tools, journey) +
      (journey === 'Journeys'
        ? button('history', s.history ? 'Active journeys' : 'Show journey history', 'history')
        : '') +
      note(
        journey === 'Summary'
          ? '0 journeys in this view'
          : journey === 'Journeys'
            ? 'No journeys in this view'
            : 'Select a journey to see its ' + journey.replace('Journey ', '').toLowerCase() + '.',
        'map'
      ) +
      note('Reconstructed from the native Transport workspace. The sample has no journeys.');
    return [part('Transport', body)];
  }
  if (page)
    return [
      part('Trust', button('page', 'Back to transfers', 'arrow-left', '', { page: '' })),
      ...genericParts(),
    ];
  const s = state(),
    segment = s.scope || 'Any status';
  const filters = [
    'Any status',
    'Awaiting me',
    'Awaiting others',
    'Active',
    'Completed',
    'Cancelled / broken',
    'Discoverable OPEN',
  ];
  return [
    part(
      'Commitments',
      intro('Transfers', '', button('newTransfer', 'New transfer', 'plus', 'primary')) +
        field('transferSearch', 'Search transfers', s.transferSearch || '', 'search') +
        `<div class="row2">${pick('scope', 'Status', filters, segment)}${pick('owner', 'View', ['All', 'Mine'], s.owner)}</div>` +
        rail(switcher('list', ['List', 'Tree'], s.list || 'List'), action('Refresh', 'refresh-cw')) +
        `<div class="empty">${I('arrow-right-left', 26)}<strong>${segment === 'Any status' ? 'No transfers yet' : E(segment) + ' · 0 transfers'}</strong>
   ${note('Connect a Person signer to create a commitment.', 'key-round')}${jump(24, 'Organs', 'contact')}</div>` +
        rail(
          button('page', 'Transport', 'network', '', { page: 'Transport' }),
          button('page', 'Trust and contact paths', 'shield-check', '', { page: 'Trust and contact paths' })
        ),
      'arrow-right-left'
    ),
    part(
      'Presets & attention',
      controls([3, 19, 33].filter((i) => rows()[i]?.[0] === 'combo')) +
        pick('acting', 'Acting Person', ['Choose'], s.acting) +
        note('The native detail view shows terms, people, progress and proof.') +
        action('Choose signer', 'user-round'),
      'settings'
    ),
  ];
}
function karma() {
  if (!page) {
    return [
      part(
        'Rules',
        intro(
          'Karma',
          state().rule ? '1 local draft' : 'Karma is running on this Cell.',
          button('page', 'Create a rule', 'plus', 'primary', { page: 'Create a rule' })
        ) +
          rowHtml(7) +
          (state().rule
            ? sampleTable(['Name', 'Condition', 'Threshold', 'Consequence'], [state().rule])
            : note('No rules in the sample Cell.')) +
          controls([3, 4, 5, 6])
      ),
    ];
  }
  const s = state();
  const box = (i, title, sub, icon) =>
    `<div class="rule-step">${I(icon, 18)}<div>${sectionTitle(title)}${note(sub)}${rowHtml(i)}</div></div>`;
  return [
    part(
      'Rule',
      `<div class="row2">${controls([19, 20])}</div>` +
        box(21, 'When', 'Watch a field or expression.', 'activity') +
        box(22, 'Threshold', 'Compare the reading to this value.', 'sliders-horizontal') +
        box(23, 'Consequence', 'Specify the change to request.', 'workflow') +
        issue() +
        rail(
          button('keepRule', 'Create draft', 'check', 'primary'),
          button('page', 'Cancel', '', '', { page: '' })
        ),
      'workflow'
    ),
    part(
      'Related tools',
      controls([3, 4, 5, 8]) + note('Draft rules remain local and do not execute.'),
      'command'
    ),
  ];
}
function fiote() {
  if (!page)
    return [
      part(
        'Conversations',
        intro('Fiotes', '', button('page', 'Manage Fiote', 'settings', '', { page: 'Manage Fiote' })) +
          ['Development Fiote', 'Lince Fiote']
            .map((label) => button('thread', label, 'audio-lines', 'agent', { label }))
            .join('') +
          button('page', 'Assistant request', 'send', 'primary', { page: 'Assistant' })
      ),
    ];
  if (page === 'Thread') {
    const q = state();
    return [
      part(
        'Thread',
        intro(
          q.route || 'Development Fiote',
          'Thread ' + (q.thread || 1),
          button('newThread', 'New thread', 'plus')
        ) +
          (q.messages || []).map((m) => note(m, 'message-circle')).join('') +
          field('message', 'Message', q.message || '', 'textarea') +
          issue() +
          rail(
            button('message', 'Keep draft', 'check', 'primary'),
            jump(160, 'Call'),
            button('page', 'Conversation settings', 'settings', '', { page: 'Manage Fiote' })
          ) +
          note('Private sample · messages stay in this tab.')
      ),
      part('Thread actions', controls([9, 13, 14, 17, 18, 19, 20, 21, 23, 24, 28, 30])),
    ];
  }
  if (page === 'Manage Fiote') {
    const names = [...rangeRows(11, 21), ...rangeRows(28, 45)].map((i) => rows()[i][1]);
    return [
      part('Profile', controls([6, 8]) + controls([58, 59, 61, 62])),
      part(
        'Provider and model',
        pick('provider', 'Provider', names, state().provider) +
          controls([46, 48, 50, 52, 54, 56, 57], true) +
          note('Use sample values only. Credentials are discarded.')
      ),
      part('Connections', controls([63, 64, 66, 67, 68, 69, 70, 71])),
    ];
  }
  if (page === 'Agent')
    return [
      part('Launch', controls([6, 34, 36, 38, 8, 10, 12, 14, 15])),
      part('Agent options', controls([16, 17, 18, 19, 20, 13, 28, 29, 30, 31, 32, 33], true)),
    ];
  if (page === 'Connections') {
    const providers = [...rangeRows(7, 21), ...rangeRows(28, 63), 71, 72, 73].map((i) => rows()[i][1]);
    return [
      part(
        'Connections',
        controls([5, 6]) +
          pick('endpoint', 'Connection', providers, state().endpoint) +
          controls(rangeRows(63, 71), true)
      ),
    ];
  }
  if (page === 'Questions')
    return [
      part(
        'Questions',
        intro('Questions', 'No pending questions in this practice Cell.') +
          rail(rowHtml(10), jump(170, 'View a question', 'circle-help'))
      ),
    ];
  if (page !== 'Assistant') return genericParts();
  const s = state();
  return [
    part(
      'Assistant',
      intro(
        s.route || 'Lince Fiote',
        'Assistant request · local draft',
        button('route', 'Change', 'chevrons-up-down', 'quiet')
      ) +
        field(
          'request',
          'Assistant request',
          s.request || '',
          'textarea',
          'placeholder="Write a request…"'
        ) +
        rail(button('attach', 'Attach files', 'plus'), button('reference', 'Reference', 'link')) +
        (s.reference
          ? field('refName', 'Reference name', s.refName || '') +
            field('refUri', 'Reference URI', s.refUri || '')
          : '') +
        (s.file ? note(s.file, 'file-text') : '') +
        issue() +
        rail(
          button('send', 'Send request', 'send', 'primary'),
          button('lastRequest', 'Inspect last request', 'history')
        ) +
        note(
          s.lastRequest
            ? 'Draft reviewed locally. No model connection.'
            : 'No previous request. This preview has no connection.',
          'lock-keyhole'
        ),
      'audio-lines'
    ),
    part('Microphone', controls(rangeRows(25, 43), true), 'mic'),
    part('Voice', controls(rangeRows(43, 53), true), 'volume-2'),
    part('Routing', controls([22, 23, ...rangeRows(53)], true), 'workflow'),
  ];
}
function sampleTable(labels, lines) {
  return `<div class="table-wrap"><table><thead><tr>${labels.map((t) => '<th>' + E(t) + '</th>').join('')}</tr></thead><tbody>${lines.map((r) => '<tr>' + r.map((c) => '<td>' + E(c) + '</td>').join('') + '</tr>').join('')}</tbody></table></div>`;
}
function sceneDiagram() {
  const center = selected();
  const all = records.filter((r) => r !== center).slice(0, 4);
  return `<div class="graph"><svg viewBox="0 0 620 350" preserveAspectRatio="none" aria-hidden="true">
 <path d="M115 60L310 175 505 60M115 290L310 175 505 290M115 60V290" fill="none" stroke="currentColor" opacity=".38" stroke-dasharray="4 3"/></svg>
 ${[center, ...all].map((r, i) => `<button class="node spot-${i}" data-action="node" data-i="${records.indexOf(r)}"><small>${E(r.qty)} · #${E(r.tag)}</small><strong>${E(r.title)}</strong></button>`).join('')}</div>`;
}
function board() {
  return (
    `<div class="board">${columns
      .map((name, i) => {
        const matches = records.filter((r) => r.tag === name.toLowerCase());
        return `<section class="column" data-drop="${i}"><div class="column-head"><span>${name}</span><b>${quantities[i]}</b>${bare('addCard', 'plus', 'Create a blank Record in the ' + name + ' column', { i })}${bare('column', 'settings-2', 'Configure the ' + name + ' column and all its behaviors', { i })}</div>
 <small>${matches.length} ${matches.length === 1 ? 'Record' : 'Records'}</small>${matches.map((r) => `<button data-action="card" class="task" draggable="true" data-i="${records.indexOf(r)}"><span>${E(r.title)}</span><small>@${E(r.slug)}</small>${r.due ? '<small>' + I('calendar', 12) + ' ' + E(r.due) + '</small>' : ''}</button>`).join('')}</section>`;
      })
      .join('')}</div>` +
    note(
      'Drop a card or select it to move. Each column sets its quantity and replaces its status assertion.',
      'move'
    )
  );
}
function smallSubjects() {
  const s = state();
  if (current === 1) return `<div class="square-sand" aria-label="Decorative Square"></div>`;
  if (current === 2) return `<div class="plain-text">${E(s.text ?? 'Plain text')}</div>`;
  if (current === 3)
    return `<textarea class="sand-text" aria-label="Editable text in Sand" data-key="text" spellcheck="true">${E(s.text ?? 'Editable text')}</textarea>`;
  if (current === 4 || current === 148)
    return `<div class="searchbox">${I('terminal')}<input aria-label="Operation" data-key="operation" value="${E(s.operation ?? '')}" placeholder="@slug or /command" autocomplete="off"></div><div class="suggestions">${operations(s.operation)}</div>`;
  if (current === 5 || current === 149) {
    const tiles = [33, 28, 27, 44, 24, 23];
    return (
      `<div class="map-tiles">${tiles.map((n) => jump(n)).join('')}</div>` +
      note('Choose a placement to bring it into view.')
    );
  }
}
function operations(value = '') {
  const commands = item(148)
    .rows.filter(([t]) => t === 'button')
    .map((r) => r[1]);
  const v = value.trim().toLowerCase();
  if (v.startsWith('@'))
    return (
      records
        .filter((r) => r.slug.includes(v.slice(1)))
        .map((r) =>
          button('zero', '@' + r.slug + ' · ' + r.qty, 'file-text', 'option', { i: records.indexOf(r) })
        )
        .join('') || note('No matching slug.')
    );
  const list = commands.filter((c) => queryText(c, v));
  return (
    list
      .slice(0, v ? 220 : 8)
      .map((c) => button('command', c, 'corner-down-right', 'option', { cmd: c.split(' ')[0] }))
      .join('') || note('Use / to find a command or @ to set a quantity to zero.')
  );
}
function clockFace() {
  const t = new Date(),
    p = t.getMinutes() + t.getSeconds() / 60,
    num = (k) => String(k).padStart(2, '0');
  return `<button class="clock" data-action="page" data-page="Memento mori. Clock controls" aria-label="Memento mori. Clock controls">
 <svg viewBox="0 0 320 320" aria-hidden="true">${Array.from({ length: 60 }, (_, i) => `<path d="M160 16V${i % 5 ? 22 : 29}" transform="rotate(${6 * i} 160 160)" stroke="currentColor" stroke-width="${i % 5 ? 1 : 1.5}" opacity=".55"/>`).join('')}
 <circle cx="160" cy="160" r="117" stroke="currentColor" stroke-opacity=".22" fill="none"/><circle cx="160" cy="43" r="6" fill="var(--accent)" transform="rotate(${p * 6} 160 160)"/></svg>
 <span>${num(t.getHours())}:${num(t.getMinutes())}<small>Clock controls</small></span></button>`;
}
function calendar() {
  const s = state();
  s.date ??= '2026-12-01';
  const date = new Date(s.date + 'T12:00:00'),
    year = date.getFullYear(),
    month = date.getMonth();
  const len = new Date(year, month + 1, 0).getDate(),
    offset = (date.getDay() + 6) % 7;
  return (
    intro(
      date.toLocaleDateString('en', { month: 'long', year: 'numeric' }),
      '',
      rail(
        bare('month', 'chevron-left', 'Previous month', { d: -1 }),
        bare('month', 'chevron-right', 'Next month', { d: 1 })
      )
    ) +
    `<div class="calendar">${['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'].map((n) => '<small>' + n + '</small>').join('')}${'<i></i>'.repeat(offset)}${Array.from(
      { length: len },
      (_, i) => {
        let dt = s.date.slice(0, 8) + String(i + 1).padStart(2, '0');
        return `<button aria-label="Select ${dt}" data-action="day" data-date="${dt}" class="${s.start === dt || s.due === dt ? 'active' : ''} ${records.some((r) => r.due === dt) ? 'due' : ''}">${i + 1}</button>`;
      }
    ).join('')}</div>` +
    `<div class="row2">${field('start', 'Start', s.start || '', 'date')}${field('due', 'End', s.due || '', 'date')}</div>` +
    rail(
      button('clearDates', 'Clear selected period', 'x'),
      current === 42 ? jump(27, 'Protein source', 'filter') : button('done', 'Apply', 'check', 'primary')
    ) +
    records
      .filter((r) => r.due && (r.due === s.start || r.due === s.due))
      .map((r) => recordButton(r))
      .join('')
  );
}
