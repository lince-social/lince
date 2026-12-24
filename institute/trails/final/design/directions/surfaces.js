/* Local sample data only. No network or device access. */
/* Shared task views for the four studies. */
const otherViews = {
  edit: editView,
  sync: syncView,
  fiote: fioteView,
  people: peopleView,
  library: libraryView,
  karma: karmaView,
  transfer: transferView,
  time: timeView,
  protein: proteinView,
};
const tabRow = (prefix, tabs, value) =>
  `<div class="tabs">${tabs.map(([key, label]) => btn(prefix + ':' + key, label, '', on(key === value))).join('')}</div>`;
function page(title, control, content, cls = '') {
  const [label, glyph] = surfaces[screenKey];
  return `<section class="work ${cls}"><div class="work-head">
    <div>${eyebrow(glyph, label)}<h1>${title}</h1></div>${control}</div>${content}</section>`;
}
const split = (left, right) =>
  `<div class="split"><section class="paper left">${left}</section><section class="paper right">${right}</section></div>`;
const line = (glyph, title, sub = '', control = '') =>
  `<div class="line">${glyph}<span><b>${esc(title)}</b>${sub ? '<small>' + esc(sub) + '</small>' : ''}</span>${control}</div>`;
const dot = () => '<i class="live-dot"></i>';
const minor = (iconName, text) => `<span class="meta quiet">${icon(iconName, 15)}${esc(text)}</span>`;
const components = {
  record: ['file-text', 'Record Sand', 'A photograph, note and checklist'],
  time: ['clock-3', 'Focus dial', 'A quiet countdown for one task'],
  kit: ['list-checks', 'Packing list', 'A checklist linked to the field kit'],
};
function editContent() {
  const c = current(),
    l = s.layout;
  if (l.item === 'time')
    return `<div class="placed-clock">${dial()}${btn('go:time', 'Focus timer', 'arrow-up-right')}</div>`;
  if (l.item === 'kit')
    return `<article class="placed kit">${eyebrow('list-checks', 'Field notes')}<h2>${esc(card(5).name)}</h2>
    <div class="checklist">${card(5)
      .items.map(
        (it, i) =>
          `<label><input type="checkbox" data-check="5:${i}" ${it.done ? 'checked' : ''}><span>${esc(it.name)}</span></label>`
      )
      .join('')}</div></article>`;
  return `<article class="placed">${l.cover ? cover(c) : ''}<div class="placed-inner">
      <div class="row">${statusMark(c.status)}${columns[c.status]}</div><h2>${esc(c.name)}</h2>${l.notes ? `<p>${esc(c.note)}</p>` : ''}
      <div class="row">${avatar(c.who)}${people[c.who]}${tag(c)}${progress(c)}</div>
    </div></article>`;
}
function editView() {
  const l = s.layout;
  const stepper = (
    key,
    label,
    val,
    unit,
    min,
    max
  ) => `<div class="option">${label}<span class="stepper">
    ${act('layout:' + key + '-', icon('minus', 14), 'ib', 'Reduce ' + label, val <= min ? 'disabled' : '')}
    <output data-measure="${key}">${val} ${unit}</output>${act('layout:' + key + '+', icon('plus', 14), 'ib', 'Increase ' + label, val >= max ? 'disabled' : '')}</span></div>`;
  return `<div class="canvas ${l.closed ? 'finished' : ''}">
    <div class="placement item-${l.item}" style="--size:${l.width}px;--scale:${l.scale / 100};text-align:${l.align}">
      ${editContent()}${l.closed ? '' : '<i></i><i></i><i></i><i></i>'}
    </div>
    ${
      !l.closed
        ? `<aside class="editor" data-scroll="editor">
      <div class="row between"><h2>Edit</h2>${primary('finish', 'Done', 'check')}</div>
      ${line(icon(components[l.item][0], 21), components[l.item][1], l.item === 'record' ? current().name : 'Night atlas', ib('go:library', 'chevrons-up-down', 'Choose a component'))}
      <section><h3>Layout</h3>
        ${stepper('width', 'Width', l.width, 'px', 280, 840)}
        ${
          l.item === 'time'
            ? ''
            : stepper('scale', 'Text size', l.scale, '%', 80, 140) +
              `<div class="option">Alignment${modes(
                [
                  ['align:left', 'align-left', 'Left'],
                  ['align:center', 'align-center', 'Center'],
                  ['align:right', 'align-right', 'Right'],
                ],
                ['left', 'center', 'right'].indexOf(l.align)
              )}</div>`
        }
      </section>
      ${
        l.item === 'record'
          ? `<section><h3>Content</h3>
        ${pic(current()) ? `<div class="option">Cover image${toggle('layout:cover', 'Show cover', l.cover)}</div>` : ''}
        <div class="option">Note${toggle('layout:notes', 'Show note', l.notes)}</div>
        ${btn('record:' + s.selected, 'Edit record', 'arrow-up-right', 'outline')}</section>`
          : ''
      }
      ${btn('layout-reset', 'Reset layout', 'rotate-ccw')}
      </aside>`
        : ''
    }
    <nav class="edit-dock">${ib('palette', 'search', 'Find a tool')}${btn('finish', l.closed ? 'Edit' : 'Preview', l.closed ? 'pencil' : 'eye', 'on')}
      ${ib('go:library', 'plus', 'Choose a Sand')}${ib('go:kanban', 'kanban', 'Back to board')}</nav>
  </div>`;
}
function syncView() {
  const state = s.paused ? 'Paused' : 'Connected';
  const history =
    line(
      icon('file-check-2'),
      s.conflict ? '8 photos received' : 'Field notes resolved',
      s.conflict
        ? 'Lia’s laptop · 8 min ago'
        : s.version
          ? 'Kept Lia’s version'
          : 'Kept this device’s version',
      s.conflict ? '' : ib('conflict', 'history', 'Review both versions')
    ) +
    line(icon('arrow-up-from-line'), 'Print proof shared', 'Night atlas · 42 min ago') +
    line(icon('smartphone'), 'Phone connected', 'This morning');
  const folders = `<div class="row between"><h3>Folders</h3>${minor(s.paused ? 'pause' : 'cloud-check', state)}</div>
    ${line(icon('folder-open', 21), 'Night atlas', 'Shared with Lia and Tom', s.conflict ? btn('conflict', 'Review 1', 'circle-alert', 'outline warm') : icon('check'))}
    ${line(icon('folder', 21), 'Personal notes', 'Only on your devices', icon(s.paused ? 'pause' : 'check'))}
    ${line(icon('folder', 21), 'Field recordings', 'Shared with Lia', icon(s.paused ? 'pause' : 'check'))}
    <div class="source-line">${line(icon('book-open', 21), 'Field journal.lingua', 'Local source · 1 picture', btn('source', 'Read', 'arrow-up-right', 'outline'))}</div>`;
  const reader = `<div class="row between">${btn('folders', 'Folders', 'arrow-left')}${minor('lock-keyhole', 'Local source')}</div><div class="source"><h2>Above the tree line</h2><p>By dusk we could pick out the saddle, the only break in a long blue ridge. We left our packs there and waited.</p>
    ${s.picture ? cover(card(0)) : btn('picture', 'Load 1 picture from this folder', 'image', 'outline')}</div>`;
  return page(
    'Sync',
    btn('pause-sync', s.paused ? 'Resume sync' : 'Pause sync', s.paused ? 'play' : 'pause', 'outline'),
    split(
      s.source ? reader : folders,
      `<h3>Activity</h3>${history}<p class="caption">${s.paused ? 'Changes will wait until you resume.' : 'Sample workspace · local preview only'}</p>`
    )
  );
}
const fiotes = [
  ['Vega', 'Trip planning', 'orbit'],
  ['Nilo', 'Writing partner', 'feather'],
];
function fioteView() {
  const a = fiotes[s.agent],
    kit = card(5),
    pending = kit.items.filter((i) => !i.done).map((i) => i.name);
  const profile = `<h3>Conversations</h3>${fiotes.map(([name, desc, glyph], i) => act('agent:' + i, line(icon(glyph, 20), name, desc), 'thread' + on(s.agent === i))).join('')}`;
  const proposal = s.agent
    ? `<p>Try starting with a small, concrete detail.</p><blockquote>We switched off our headlamps. The valley took a minute to come back.</blockquote>${btn('record:7', 'Open foreword', 'arrow-up-right', 'outline')}`
    : `<p>${pending.length ? esc('Still to pack · ' + pending.join(', ') + '.') : 'The field kit is packed.'}${s.applied ? '' : ' I’d also take a spare battery for the long exposures.'}</p>
      <div class="proposal">${line(icon(s.applied ? 'circle-check' : 'list-plus', 20), 'Spare battery', s.applied ? 'Added to the field kit' : 'Add to ' + kit.name, s.applied ? btn('record:5', 'View', 'arrow-up-right', 'outline') : primary('apply', 'Add item', 'plus'))}</div>`;
  const msgs = s.messages
    .filter((m) => m.agent === s.agent)
    .map(
      (m) =>
        `<p class="mine">${esc(m.question)}</p><div class="reply">${icon(a[2], 18)}<p>${esc(m.answer)}</p></div>`
    )
    .join('');
  const conversation = `<div class="row between"><div class="row">${icon(a[2], 21)}<h3>${a[0]}</h3></div>${ib('agent-config', 'settings-2', 'Conversation settings')}</div>
    <div class="chat" data-scroll="chat"><p class="mine">${s.agent ? 'How should I start the foreword?' : 'What’s left to pack?'}</p>
    <div class="reply">${icon(a[2], 19)}<div>${proposal}</div></div>${msgs}</div>
    <form data-form="ask" class="compose"><input name="question" required maxlength="400" placeholder="Ask ${a[0]}…" aria-label="Message">
      <button class="ib primary" aria-label="Send sample message">${icon('arrow-up')}</button></form>
      <div class="row between caption">${act('go:kanban', icon('kanban', 14) + 'Night atlas')}<span>Scripted replies · local only</span></div>`;
  return page('Fiote', '', split(profile, conversation), 'conversation');
}
function peopleView() {
  const descriptions = ['This device', 'Paired in person', 'Paired in person', 'Paired just now'];
  const ids = s.paired ? [1, 2, 3] : [1, 2];
  const list = s.devices
    ? line(icon('laptop', 21), 'Studio laptop', 'This device', dot()) +
      line(
        icon('smartphone', 21),
        'Phone',
        'Last here 12 min ago',
        ib('go:sync', 'folder-sync', 'Sync devices')
      )
    : ids
        .map((id) =>
          act(
            'contact:' + id,
            line(avatar(id), people[id], descriptions[id], icon('chevron-right', 16)),
            'thread' + on((s.contact || 1) === id)
          )
        )
        .join('');
  const id = s.contact || 1;
  const detail = s.devices
    ? `<div class="profile">${icon('monitor-smartphone', 36)}<h2>Your devices</h2><p>Review shared folders or pause syncing on this device.</p>${btn('go:sync', 'Manage sync', 'folder-sync', 'outline')}</div>`
    : `<div class="profile">${avatar(id)}<h2>${people[id]}</h2>${minor('shield-check', 'Verified contact')}<p>${id === 3 ? 'No workspaces shared' : 'One shared workspace · Night atlas'}</p>
    ${btn('send-to:' + id, 'New transfer', 'arrow-right-left', 'outline')}</div>`;
  return page(
    'Connections',
    primary('pair', 'Add contact', 'user-round-plus'),
    split(
      tabRow(
        'contacts',
        [
          ['contacts', 'People'],
          ['devices', 'Devices'],
        ],
        s.devices ? 'devices' : 'contacts'
      ) + list,
      detail
    )
  );
}
function libraryView() {
  return page(
    'My components',
    btn('go:edit', 'Workspace', 'arrow-right', 'outline'),
    `<div class="library">${Object.entries(components)
      .map(([key, [glyph, title, desc]]) => {
        const demo =
          key === 'record'
            ? cover(card(6))
            : key === 'time'
              ? dial()
              : card(5)
                  .items.slice(0, 4)
                  .map(
                    (it) =>
                      `<div class="row">${icon(it.done ? 'square-check' : 'square', 16)}${esc(it.name)}</div>`
                  )
                  .join('');
        return `<section class="paper"><div class="specimen ${key}">${demo}</div><h3>${title}</h3><p>${desc}</p>
        ${btn('place:' + key, 'Use in workspace', 'plus', 'outline')}</section>`;
      })
      .join('')}</div>`
  );
}
function karmaView() {
  const r = s.rule,
    count = remaining();
  const sentence = r.action ? 'Move the kit card to In progress' : 'Remind me to check the kit';
  return page(
    'Packing rule',
    `<div class="row">${r.active ? 'Active' : 'Paused'} ${toggle('activate', 'Activate rule', r.active)}</div>`,
    split(
      `<div class="rule"><div>${icon('list-checks', 20)}<small>When</small>${btn('record:5', 'Unpacked items in the field kit', 'arrow-up-right', 'outline')}</div>
    <div>${icon('sliders-horizontal', 19)}<small>Threshold</small><div class="row">Falls to${select('limit', 'Remaining items', [0, 1, 2, 3, 4, 5], r.limit)}or fewer</div></div>
    <div>${icon('zap', 20)}<small>Then</small>${select('consequence', 'Consequence', ['Show a reminder', 'Move to In progress'], r.action)}</div></div>
    ${primary('dry', 'Test rule', 'play')}`,
      `<div class="row between"><h3>Preview</h3>${minor('eye', 'Dry run')}</div>
    <div class="reading"><strong>${count}</strong> of ${card(5).items.length} left</div>
    <div class="meter">${card(5)
      .items.map((it) => `<i class="${it.done ? 'filled' : ''}"></i>`)
      .join('')}</div>
    <p>${esc(sentence)} when ${r.limit} or fewer items remain.</p>
    ${r.run ? `<div class="callout">${icon(count <= r.limit ? 'check' : 'circle-dashed')}${count <= r.limit ? 'Would run now.' : count - r.limit + ' more to pack before this runs.'} No changes made.</div>` : ''}
    <p class="caption">${r.triggered ? 'Last run · just now' : r.active ? 'Watching for checklist changes.' : 'Activate to run on checklist changes.'}</p>`
    ),
    'automation'
  );
}
function remaining() {
  return card(5).items.length - doneCount(card(5));
}
function checkRule() {
  const r = s.rule;
  if (remaining() > r.limit) r.triggered = false;
  if (!r.active || r.triggered || remaining() > r.limit) return;
  r.triggered = true;
  if (r.action) card(5).status = 2;
  notice(r.action ? 'Karma moved the kit to In progress' : 'Karma · Check the field kit');
}

function transferView() {
  const t = s.transfers[s.transfer],
    steps = ['Proposed', 'Agreed', 'Completed'];
  const left = `<div class="row between"><h3>Exchanges</h3>${minor('user-round', 'You')}</div>
    ${s.transfers.map((entry, i) => act('transfer:' + i, line(avatar(entry.person), entry.item, people[entry.person], `<small>${steps[entry.step]}</small>`), 'thread' + on(i === s.transfer))).join('')}`;
  const right = `<div class="row between">${minor(t.incoming ? 'arrow-down-to-line' : 'arrow-up-from-line', (t.incoming ? 'From ' : 'To ') + people[t.person])}${minor('handshake', steps[t.step])}</div>
    <div class="reading"><strong>${t.qty}</strong> ${esc(t.item)}</div>
    <div class="timeline">${steps.map((n, i) => `<div class="${i <= t.step ? 'passed' : ''}">${icon(i <= t.step ? 'circle-check' : 'circle', 17)}${n}</div>`).join('')}</div>
    <p>${t.step === 0 ? (t.incoming ? 'Agree to the proposed quantity. Record delivery separately when it arrives.' : 'Waiting for agreement. You can simulate the other person accepting.') : t.step === 1 ? 'The quantity is agreed. Confirm the handoff once the items change hands.' : 'Handoff recorded. Both steps are complete.'}</p>
    ${t.step < 2 ? primary('agree', t.step === 0 ? (t.incoming ? 'Agree to proposal' : 'Simulate acceptance') : t.incoming ? 'Confirm receipt' : 'Confirm handoff', 'check') : ''}<div class="caption">Sample exchange · visible only in this tab</div>`;
  return page(
    'Transfers',
    primary('new-transfer', 'New transfer', 'plus'),
    split(left, right),
    'transfers'
  );
}
function dial() {
  const left = s.timer.left;
  const ticks = Array.from(
    { length: 60 },
    (_, i) =>
      `<path d="M100 6v${i % 5 === 0 ? 10 : 4}" transform="rotate(${i * 6} 100 100)" opacity="${i % 5 === 0 ? 0.9 : 0.45}"/>`
  ).join('');
  return `<div class="dial"><svg viewBox="0 0 200 200" aria-hidden="true" fill="none" stroke="currentColor" stroke-width=".8">${ticks}
    <circle class="hand" cx="100" cy="11" r="3.4" stroke="none" fill="var(--warm)" transform="rotate(${angle()} 100 100)"/></svg>
    <div><strong data-time>${timeString(left)}</strong><small>${left ? 'Focus' : 'Complete'}</small></div></div>`;
}
function timeString(left) {
  return [Math.floor(left / 60), left % 60].map((n) => String(n).padStart(2, '0')).join(':');
}
function angle() {
  return 360 * (1 - s.timer.left / (60 * s.timer.duration));
}
function timeView() {
  const t = s.timer;
  return `<div class="timer">
    ${btn('choose', current().name, 'chevrons-up-down')}
    ${dial()}
    <div class="row">${[15, 25, 45].map((n) => btn('minutes:' + n, n + ' min', '', on(n === t.duration))).join('')}</div>
    <div class="timer-controls">${primary('timer', t.end ? 'Pause' : t.left === t.duration * 60 ? 'Start focus' : t.left ? 'Resume' : 'Start again', t.end ? 'pause' : 'play')}${ib('restart', 'rotate-ccw', 'Reset timer')}</div></div>`;
}
function clockTick() {
  const t = s.timer;
  if (!t.end) return;
  t.left = Math.max(0, Math.ceil((t.end - Date.now()) / 1000));
  document.querySelectorAll('[data-time]').forEach((el) => (el.textContent = timeString(t.left)));
  document
    .querySelectorAll('.hand')
    .forEach((el) => el.setAttribute('transform', 'rotate(' + angle() + ' 100 100)'));
  if (!t.left) {
    t.end = 0;
    draw();
    notice('Focus complete');
  }
}

const conditions = [
  ['Assigned to me', 'user-round', (c) => c.who === 0],
  ['Has a cover', 'image', (c) => pic(c)],
  ['Open checklist', 'list-checks', (c) => c.items.some((i) => !i.done)],
  ['In progress', 'circle-dot', (c) => c.status === 2],
  ['Completed', 'circle-check', (c) => c.status === 3],
];
function proteinView() {
  const results = s.cards.filter((c) => s.filters.every((index) => conditions[index][2](c)));
  const filters = `<div class="filters">${s.filters.map((i) => act('condition:' + i, conditions[i][0] + icon('x', 14), 'btn on', 'Remove ' + conditions[i][0])).join('')}
    ${btn('conditions', 'Add filter', 'plus', 'outline')}</div>`;
  return page(
    'Find records',
    s.filters.length ? btn('clear-filters', 'Clear all', 'rotate-ccw') : '',
    `${filters}
    <div class="row between caption"><span>${results.length} ${results.length === 1 ? 'record' : 'records'}</span><span>Night atlas · Match all</span></div>
    <section class="paper matches">${results.map((c) => act('record:' + c.id, line(statusMark(c.status), c.name, columns[c.status], avatar(c.who) + icon('arrow-up-right', 15)), 'thread')).join('') || `<p>No records match every filter.</p>${btn('clear-filters', 'Clear filters', 'rotate-ccw')}`}</section>`,
    'query'
  );
}
function surfacePop() {
  if (menu === 'conditions')
    return pop(
      'conditions',
      '<small>Match records with</small>' +
        conditions
          .map(([title, glyph], i) =>
            act(
              'condition:' + i,
              icon(glyph, 16) + title + (s.filters.includes(i) ? icon('check', 16) : ''),
              'btn' + on(s.filters.includes(i))
            )
          )
          .join('')
    );
  return '';
}
function extraDialog() {
  const title = (text) => `<div class="row between"><h2>${text}</h2>${closeBtn()}</div>`;
  if (layer === 'conflict')
    return (
      title('Two edits to Field notes') +
      `<p>Pick the copy to keep in Night atlas. The other stays in local history for this session.</p>
    <div class="diff">${[
      ['This device', 'Meet at the lower gate at six.'],
      ['Lia’s laptop', 'Meet at the upper gate at seven.'],
    ]
      .map(([dev, note], i) =>
        act(
          'resolve:' + i,
          `<small>${dev}</small><p>${note}</p><b>Use this version ${icon('arrow-right', 15)}</b>`
        )
      )
      .join('')}</div>`
    );
  if (layer === 'pair')
    return (
      title('Add a contact') +
      `<p>This sample invite is from Iara Dias. Match these words with the person before pairing.</p>
    <div class="code">lunar &nbsp; · &nbsp; pine &nbsp; · &nbsp; lake</div><p class="quiet">Only a demo identity will be added.</p>
    ${primary('pair-now', 'Words match · pair', 'shield-check')}`
    );
  if (layer === 'agent-config')
    return (
      title(fiotes[s.agent][0]) +
      `<p>Demo conversation · select a Fiote to change the task and its available context.</p>
    ${fiotes.map(([name, desc, glyph], i) => act('agent:' + i, line(icon(glyph, 20), name, desc), 'thread' + on(i === s.agent))).join('')}`
    );
  if (layer === 'new-transfer')
    return (
      title('New transfer') +
      `<form data-form="transfer" class="fields">
    <label>To ${select('recipient', 'Recipient', people.slice(1, s.paired ? 4 : 3), (s.sendTo || 1) - 1).replace('data-field="recipient"', 'name="recipient"')}</label>
    <label>Item <input name="item" data-autofocus placeholder="Film rolls" maxlength="48" required></label>
    <label>Quantity <input name="qty" value="1" type="number" min="1" max="999" required></label>
    <p class="quiet">This creates a sample proposal in this tab.</p><button class="btn primary">Create proposal</button></form>`
    );
  return '';
}

function surfaceAction(cmd, v) {
  const l = s.layout,
    r = s.rule,
    t = s.timer;
  switch (cmd) {
    case 'layout': {
      if (['cover', 'notes'].includes(v)) l[v] = !l[v];
      else {
        const key = v.slice(0, -1);
        l[key] += (key === 'width' ? 40 : 5) * (v.endsWith('+') ? 1 : -1);
      }
      break;
    }
    case 'align':
      l.align = v;
      break;
    case 'layout-reset':
      s.layout = { ...seed().layout, item: l.item };
      break;
    case 'finish':
      l.closed = !l.closed;
      break;
    case 'place':
      l.item = v;
      l.closed = false;
      go('edit');
      break;
    case 'pause-sync':
      s.paused = !s.paused;
      break;
    case 'folders':
    case 'source':
      s.source = cmd === 'source';
      break;
    case 'picture':
      s.picture = true;
      break;
    case 'conflict':
    case 'agent-config':
    case 'new-transfer':
      layer = cmd;
      s.sendTo = 1;
      break;
    case 'resolve':
      s.conflict = false;
      s.version = Number(v);
      notice(v === '0' ? 'Kept the local notes' : 'Kept Lia’s notes');
      break;
    case 'agent':
      s.agent = Number(v);
      break;
    case 'apply':
      s.applied = true;
      card(5).items.push({ name: 'Spare battery', done: false });
      checkRule();
      notice('Added to Pack the field kit');
      break;
    case 'contact':
      s.contact = Number(v);
      break;
    case 'contacts':
      s.devices = v === 'devices';
      break;
    case 'pair':
      if (s.paired) {
        notice('Iara is already paired');
        s.devices = false;
        s.contact = 3;
      } else layer = cmd;
      break;
    case 'pair-now':
      s.paired = true;
      s.contact = 3;
      s.devices = false;
      notice('Iara Dias added');
      break;
    case 'send-to':
      s.sendTo = Number(v);
      layer = 'new-transfer';
      break;
    case 'activate':
      r.active = !r.active;
      break;
    case 'dry':
      r.run = true;
      break;
    case 'transfer':
      s.transfer = Number(v);
      break;
    case 'agree':
      s.transfers[s.transfer].step++;
      break;
    case 'minutes':
    case 'restart':
      if (v) t.duration = Number(v);
      t.end = 0;
      t.left = t.duration * 60;
      break;
    case 'timer':
      if (!t.left) t.left = t.duration * 60;
      if (t.end) {
        t.left = Math.max(0, Math.ceil((t.end - Date.now()) / 1000));
        t.end = 0;
      } else t.end = Date.now() + 1000 * t.left;
      break;
    case 'conditions':
      menu = 'conditions';
      opener = cmd;
      break;
    case 'condition':
      s.filters = s.filters.includes(Number(v))
        ? s.filters.filter((i) => i !== Number(v))
        : [...s.filters, Number(v)];
      break;
    case 'clear-filters':
      s.filters = [];
      break;
  }
}
function changeSurface(key, value) {
  if (key === 'limit' || key === 'consequence') {
    s.rule[key === 'limit' ? 'limit' : 'action'] = Number(value);
    s.rule.run = false;
    s.rule.triggered = false;
  }
}
function submitSurface(key, data, form) {
  if (key === 'ask' && data.question) {
    const kit = card(5),
      left = kit.items.filter((i) => !i.done).map((i) => i.name);
    const answer = s.agent
      ? 'One idea for the next line · “Then the first stars appeared above the saddle.”'
      : /pack|kit|bring|left/i.test(data.question)
        ? left.length
          ? 'Your remaining items are ' + left.join(', ') + '.'
          : 'The kit is ready.'
        : 'The next planned card is “' +
          (s.cards.find((c) => c.status === 1)?.name || 'none') +
          '”. I can also list what’s left to pack.';
    s.messages.push({ agent: s.agent, question: data.question, answer });
    form.reset();
    requestAnimationFrame(() => {
      const el = app.querySelector('.chat');
      if (el) el.scrollTop = el.scrollHeight;
      app.querySelector('.compose input')?.focus();
    });
  }
  if (key === 'transfer' && data.item) {
    s.transfers.unshift({
      person: Number(data.recipient) + 1,
      qty: Number(data.qty),
      item: data.item,
      step: 0,
      incoming: false,
    });
    s.transfer = 0;
    go('transfer');
  }
}
