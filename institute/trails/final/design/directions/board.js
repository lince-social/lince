function initialCards() {
  const data = [
    [
      0,
      'Scout a darker ridge',
      0,
      'ridge',
      'Serra Fina',
      'Look west from the saddle. The valley should hide the last glow from the city.',
    ],
    [
      0,
      'Try a red light on the tripod',
      2,
      '',
      '',
      'Keep our night vision while adjusting the camera.',
      ['Fit a red filter', 'Check the light outdoors', 'Pack spare cells'],
      0,
    ],
    [
      0,
      'Record the valley at night',
      1,
      'audio',
      '02:14',
      'Wind through the pines, just after midnight.',
    ],
    [1, 'Book the lookout shelter', 1, '', 'Aug 8', 'Ask about the key and the water tank.'],
    [
      1,
      'Photograph the lunar edge',
      0,
      'moon',
      'Aug 12',
      'Aim along the terminator while the crater shadows are long.',
    ],
    [
      1,
      'Pack the field kit',
      2,
      '',
      '',
      'Check everything before we leave.',
      ['Camera', 'Intervalometer', 'Lens cloth', 'Tripod', 'Headlamp'],
      2,
    ],
    [
      2,
      'Stack the star trails',
      0,
      'sky',
      'Aug 10',
      'Combine the long exposures from the north ridge. Keep the foreground dark so the stars carry the frame.',
      ['Sort the raw frames', 'Remove airplane trails', 'Blend the exposures', 'Export a print proof'],
      2,
    ],
    [2, 'Write a short foreword', 1, '', '', 'Open with the moment our eyes adjusted to the dark.'],
    [
      3,
      'Calibrate the intervalometer',
      2,
      '',
      'Aug 3',
      'Twenty seconds between frames, with a two-second delay.',
    ],
    [
      3,
      'Map the route to base camp',
      0,
      '',
      'Serra Fina',
      'The upper path takes forty minutes.',
      ['Mark the trailhead', 'Save an offline map', 'Share with the group'],
      3,
    ],
    [3, 'Choose a print size', 1, '', '', 'A small square edition, 18 × 18 cm.'],
  ];
  return data.map(([status, name, who, img, tag, note, items = [], done = 0], id) => ({
    id,
    status,
    name,
    who,
    img,
    tag,
    note,
    items: items.map((name, i) => ({ name, done: i < done })),
  }));
}
const pic = (c) => c.img && c.img !== 'audio';
const cover = (c) =>
  pic(c)
    ? `<img draggable="false" class="cover" src="assets/${c.img}.webp" alt="${{ ridge: 'Layers of mountains at sunset', moon: 'The lunar terminator', sky: 'Star trails over the ridge' }[c.img]}">`
    : '';
const doneCount = (c) => c.items.filter((it) => it.done).length;
const statusMark = (i) => `<span class="status s${i}">${icon(markers[i], 16)}</span>`;
function wave() {
  return `<div class="wave">${icon('audio-lines', 18)}<span>${Array.from({ length: 64 }, (_, i) => `<i style="height:${4 + Math.abs(Math.sin(i * 6.2) * Math.cos(i * 0.28) * Math.sin(i * 3.8)) * 26}px"></i>`).join('')}</span>02:14</div>`;
}
const tag = (c) =>
  c.tag && c.img !== 'audio'
    ? `<span class="meta">${icon(c.tag === 'Serra Fina' ? 'map-pin' : 'calendar', 14)}${c.tag}</span>`
    : '';
function progress(c) {
  return c.items.length
    ? `<span class="meta">${icon('list-checks', 16)}${doneCount(c)}/${c.items.length}</span>`
    : '';
}
function showCard(c) {
  const selected = (system === 'relay' || s.detail) && s.selected === c.id;
  const inline = s.detail && system === 'folio' && selected;
  const text = [3, 7, 10].includes(c.id) || c.id > 10;
  const index = String(c.id + 1).padStart(2, '0');
  return `<article data-id="${c.id}" class="card${on(selected)} status${c.status}" draggable="${!inline}">
    <div class="card-content">
      ${cover(c)}
      <div class="copy">
        ${system === 'relay' ? `<small class="serial">NA–${index}</small>` : ''}
        <h3>${act('open:' + c.id, esc(c.name), 'card-title')}</h3>
        ${c.img === 'audio' ? wave() : text ? `<p>${esc(c.note)}</p>` : ''}
        <div class="facts">${tag(c)}${progress(c)}${!tag(c) && !progress(c) && c.img !== 'audio' ? '<span class="meta">' + icon('file-text', 14) + 'Note</span>' : ''}${avatar(c.who)}</div>
        ${c.items.length && doneCount(c) > 0 && c.status !== 3 ? `<div class="track"><i style="width:${(100 * doneCount(c)) / c.items.length}%"></i></div>` : ''}
      </div>
      ${ib('card:' + c.id, 'ellipsis', 'Options for ' + c.name, 'dots' + on(menu === 'card' && target === c.id), 16)}
    </div>${inline ? recordBody(c, 'inline') : ''}</article>`;
}
function boardView(preview = false) {
  const visible = s.cards.filter((c) => s.filter === 'all' || c.who === Number(s.filter));
  const inspector = system === 'relay' && !s.noInspector && (preview || !narrow());
  const controls = `<div class="row tools">${btn('filter', s.filter === 'all' ? 'Filter' : people[s.filter].split(' ')[0], 'list-filter', on(s.filter !== 'all'))}
    ${modes(
      [
        ['board', 'kanban', 'Board view'],
        ['list', 'list', 'List view'],
      ],
      Number(s.list)
    )}
    ${primary('create:0', 'Add card', 'plus')}</div>`;
  return `<div class="board-wrap ${inspector ? 'inspecting' : ''}">
    <section class="project ${s.list ? 'as-list' : ''}">
      <div class="project-head">
        <div class="title-block">${eyebrow('moon-star', 'Personal  /  Projects')}
          <div class="row"><h1>${esc(s.title)}</h1>${ib('favorite', 'star', s.favorite ? 'Unpin project' : 'Pin project', 'favorite' + on(s.favorite), 18)}</div>
        </div>${controls}
      </div>
      <div class="lane-index">${columns.map((n, i) => act('lane:' + i, n + ' <span>' + visible.filter((c) => c.status === i).length + '</span>', on((s.lane || 0) === i))).join('')}</div>
      <div class="board" data-scroll="lanes">${columns
        .map((name, i) => {
          const cards = visible.filter((c) => c.status === i);
          return `<section class="lane" data-drop="${i}"><div class="lane-head">${statusMark(i)}<h2>${name}</h2><span>${cards.length}</span>${ib('create:' + i, 'plus', 'Add to ' + name, 'lane-add', 16)}</div>
          <div class="stack">${s.creating === i ? `<form class="create" data-form="create"><input data-autofocus name="name" required maxlength="100" placeholder="Card title" aria-label="Card title"><div class="row"><button class="btn primary">Add card</button>${btn('cancel-create', 'Cancel')}</div></form>` : ''}
          ${cards.map(showCard).join('')}${!cards.length && s.creating !== i ? btn('create:' + i, 'Add a card', 'plus', 'empty') : ''}</div></section>`;
        })
        .join('')}</div>
    </section>
    ${inspector ? `<aside class="inspector" data-scroll="inspector">${recordBody(current(), 'inspector')}</aside>` : ''}
  </div>`;
}
function recordBody(c, mode) {
  const small = mode !== 'full',
    compact = mode === 'inline';
  const field = (k) => k + ':' + c.id;
  return `<div class="record ${mode}">
    ${small ? `<div class="row record-top">${icon('file-text', 16)}<span>Record Sand</span>${ib('record:' + c.id, 'arrow-up-right', 'Open full record')}${closeBtn('dismiss')}</div>` : ''}
    ${compact ? '' : cover(c)}
    <div class="record-content">
      <div class="row record-heading">${statusMark(c.status)}${select(field('status'), 'Status', columns, c.status)}
        ${ib('card-detail:' + c.id, 'ellipsis', 'Record actions', 'more-record')}</div>
      <h2 class="editable" data-field="${field('name')}" contenteditable="plaintext-only" role="textbox" aria-label="Record title">${esc(c.name)}</h2>
      <div class="row byline">${avatar(c.who)}${select(field('person'), 'Assigned to', people.slice(0, s.paired ? 4 : 3), c.who)}${tag(c)}</div>
      ${c.img === 'audio' ? wave() : ''}
      <div class="editable bodytext" data-field="${field('note')}" contenteditable="plaintext-only" role="textbox" aria-label="Note" data-placeholder="Write a note…">${esc(c.note)}</div>
      <div class="check-title row between"><b>Checklist</b>${progress(c)}</div>
      <div class="checklist">${c.items.map((item, i) => `<label><input type="checkbox" data-check="${c.id}:${i}" ${item.done ? 'checked' : ''}><span>${esc(item.name)}</span></label>`).join('')}
        <form data-form="item:${c.id}" class="row">${icon('plus', 16)}<input name="text" placeholder="Add an item" aria-label="Add checklist item" required maxlength="140"><button class="ib" title="Add item" aria-label="Add item">${icon('arrow-up', 15)}</button></form>
      </div>
      ${small ? '' : `<div class="row foot-actions">${btn('go:edit', 'Arrange in workspace', 'sliders-horizontal') + btn('go:time', 'Focus', 'clock-3')}</div>`}
    </div></div>`;
}
function recordView() {
  return `<div class="document"><div class="row between doc-top">${btn('go:kanban', s.title, 'arrow-left') + btn('choose', 'Switch record', 'chevrons-up-down')}</div>${recordBody(current(), 'full')}</div>`;
}
const narrow = () => window.innerWidth <= 980;
function boardOverlay(preview = false) {
  if (!s.detail || system === 'folio' || (system === 'relay' && (preview || !narrow()))) return '';
  return shade('dismiss', recordBody(current(), 'floating'), 'card-dialog');
}
const pop = (anchor, content, cls = '') =>
  `<div class="pop ${cls}" data-anchor="${anchor}" role="group">${content}</div>`;
function cardMenu() {
  const c = card(target);
  return pop(
    (menu === 'card' ? 'card:' : 'card-detail:') + c.id,
    `<div class="menu-title">${esc(c.name)}</div>
    ${menu === 'card-detail' ? btn('go:kanban', 'Go to board', 'kanban') : btn('record:' + c.id, 'Open record', 'arrow-up-right')}
    <hr><small>Move to</small>${columns.map((n, i) => act('move:' + i, statusMark(i) + n + (c.status === i ? icon('check', 15) : ''), 'btn' + on(i === c.status))).join('')}
    <hr>${btn('assign', 'Assign to…', 'user-round') + btn('duplicate', 'Duplicate', 'copy')}`,
    'task-menu'
  );
}
function popView() {
  if (menu === 'card-detail') return cardMenu();
  if (menu === 'assign')
    return pop(
      opener,
      `<small>Assign to</small>${people
        .slice(0, s.paired ? 4 : 3)
        .map((p, i) => act('assign-to:' + i, avatar(i) + p, 'btn' + on(card(target).who === i)))
        .join('')}`
    );
  if (menu === 'filter')
    return pop(
      'filter',
      '<small>Assigned to</small>' +
        ['Everyone', ...people.slice(0, s.paired ? 4 : 3)]
          .map((p, i) => {
            const id = i ? String(i - 1) : 'all';
            return act(
              'filter-by:' + id,
              (i ? avatar(i - 1) : icon('users-round')) + p + (id === s.filter ? icon('check', 15) : ''),
              'btn' + on(id === s.filter)
            );
          })
          .join('')
    );
  if (menu === 'choose')
    return pop(
      'choose',
      '<small>Night atlas</small>' +
        s.cards.map((c) => btn('record:' + c.id, c.name, 'file-text', on(c.id === s.selected))).join(''),
      'wide-pop'
    );
  return surfacePop();
}
