/* Twelve small experiments share the same local Night atlas records.
   Navigation, arrangement and interaction change with the direction. */
(() => {
  const root = document.querySelector('#study'),
    feedback = document.querySelector('#feedback');
  const ids = Object.keys(studies),
    lanes = ['Ideas', 'Planned', 'In progress', 'Done'];
  const marks = ['circle-dashed', 'circle', 'circle-dot', 'circle-check'];
  const names = ['You', 'Lia Costa', 'Tom Reis'];

  const G = glyph,
    esc = htmlSafe,
    two = (v) => String(v).padStart(2, '0');
  const classOn = (v) => (v ? ' is-on' : '');
  const wrap = (n, k) => ((n % k) + k) % k;
  const choice = (a, b) => (a === b ? ' selected' : '');
  const titleOf = (id) => studies[id][0];
  const B = (action, content, cls = '', label = '') =>
    `<button type="button" data-action="${action}" class="${cls}" ${label ? 'aria-label="' + esc(label) + '" title="' + esc(label) + '"' : ''}>${content}</button>`;
  const I = (action, g, label, cls = '', size = 17) => B(action, G(g, size), 'icon ' + cls, label);
  const select = (key, label, values, active) =>
    `<select data-select="${key}" aria-label="${label}">${values.map((item, i) => `<option value="${i}"${choice(active, i)}>${esc(item)}</option>`).join('')}</select>`;
  const data = initialCards();
  const task = (id) => data.find((c) => c.id === Number(id));
  const laneCards = (i) => data.filter((c) => c.status === i && (!mine || c.who === 0));
  const checkCount = (c) => c.items.filter((it) => it.done).length;
  const shortcut = ['Kanban', 'Record', 'Popover', 'Time'];
  let design = document.body.dataset.study,
    view = 'kanban',
    selected = 6,
    lane = 2,
    overlay = '',
    anchor = '',
    focusMode = false,
    mine = false,
    scale = 1,
    reverse = false,
    large = false,
    media = true,
    queued = '',
    noticeTimeout,
    undo = null,
    typed = '',
    activeRow = 6;
  let logs = [],
    timer = null,
    elapsed = 0,
    bound = true,
    clockGoal = 25,
    clockId = 6;
  const tracking = () => timer !== null || elapsed > 0;
  const now = () => elapsed + (timer === null ? 0 : Date.now() - timer);
  const clockText = (ms) => [Math.floor(ms / 60000), Math.floor(ms / 1000) % 60].map(two).join(':');
  const current = () => task(selected);
  function tell(text, restore = null) {
    clearTimeout(noticeTimeout);
    undo = restore;
    feedback.innerHTML = esc(text) + (restore ? B('undo', 'Undo') : '');
    feedback.className = 'up';
    noticeTimeout = setTimeout(() => (feedback.className = ''), 4000);
  }
  function flowers(size = 100, n = 9) {
    return `<svg class="bloom" aria-hidden="true" viewBox="0 0 100 100" width="${size}" height="${size}">${Array.from({ length: n }, (_, i) => `<ellipse cx="50" cy="28" rx="12" ry="25" transform="rotate(${(i * 360) / n} 50 50)" fill="currentColor"/>`).join('')}<circle cx="50" cy="50" r="12" fill="var(--heart,#edb842)"/></svg>`;
  }
  function symbol(i) {
    if (design === 'forma') return `<span class="big-index">${two(i + 1)}</span>`;
    if (design === 'meadow') return flowers(24, 5 + i);
    if (design === 'carbon') return `<span class="ascii">[${[' ', '·', '~', 'x'][i]}]</span>`;
    if (design === 'moss') return `<span class="quadrant">${['NW', 'NE', 'SW', 'SE'][i]}</span>`;
    if (design === 'kite') return G(['sun', 'shapes', 'zap', 'heart'][i], 23);
    return G(marks[i], 17);
  }
  function mainNav() {
    if (focusMode) return I('focus', 'minimize', 'Show navigation · F', 'restore');
    const id = ids.indexOf(design);
    const name = titleOf(design);
    const links = examplesList
      .map((k, i) =>
        B(
          'view:' + k,
          (design === 'carbon' ? '<kbd>' + (i + 1) + '</kbd>' : G(examples[k][1], 16)) +
            `<span>${shortcut[i]}</span>`,
          'tab' + classOn(k === view),
          examples[k][0] + ' · ' + (i + 1)
        )
      )
      .join('');
    return `<nav class="tools" aria-label="Design study">
    <div class="identity"><a class="home icon" title="All directions" aria-label="All directions" href="index.html#view=${view}">${mark}</a>
      <div class="switcher">${I('prev', 'chevron-left', 'Previous direction · [', '', 14)}
      ${B('switch', `${name}${G('chevron-down', 13)}`, 'switch-title', 'Choose direction · ' + two(id + 1) + ' / 12')}
      ${I('next', 'chevron-right', 'Next direction · ]', '', 14)}</div></div>
    <div class="options">${I('search', 'search', 'Find a record · /') + I('options', 'sliders-horizontal', 'Display settings') + I('focus', 'maximize', 'Hide navigation · F')}</div>
  </nav><nav class="tabs" aria-label="Examples">${links}</nav>`;
  }
  function stageTabs() {
    return `<nav class="stages" aria-label="Stages">${lanes.map((name, i) => B('stage:' + i, `${symbol(i)}<span>${name}</span><b>${laneCards(i).length}</b>`, 'stage-label l' + i + classOn(i === lane))).join('')}</nav>`;
  }
  function art(c, force = false) {
    if (!media) return '';
    let file = pic(c)
      ? c.img
      : force
        ? ['ridge', 'dusk', 'tide', 'embers', 'moon', 'relief', 'sky', 'space', 'moon', 'dusk', 'ridge'][
            c.id % 11
          ]
        : '';
    return file ? `<img class="art" draggable="false" alt="" src="assets/${file}.webp">` : '';
  }
  const user = (c) => `<span class="who u${c.who}" title="${names[c.who]}">${names[c.who][0]}</span>`;
  function meta(c) {
    const progress = c.items.length
      ? `<span>${G('list-checks', 14)}${checkCount(c)}/${c.items.length}</span>`
      : '';
    const info = c.tag
      ? `<span>${G(c.img === 'audio' ? 'audio-lines' : c.tag === 'Serra Fina' ? 'map-pin' : 'calendar', 13)}${c.tag}</span>`
      : '';
    return `<div class="info">${info + progress || '<span>' + G('file-text', 14) + 'Note</span>'}${user(c)}</div>`;
  }
  const optBtn = (c) => I('menu:' + c.id, 'ellipsis', 'Actions for ' + c.name, 'more', 16);
  function tile(c) {
    const n = two(c.id + 1);
    const txt = B('record:' + c.id, esc(c.name), 'open-record');
    const img = art(c, design === 'still' || design === 'tide');
    const more = optBtn(c);
    let inside;
    switch (design) {
      case 'carbon':
        inside = `<span class="num">${n}</span>${txt}<small>${c.tag || '—'}</small><span>${['me', 'lia', 'tom'][c.who]}</span>${more}`;
        break;
      case 'ledger':
        inside = `<span class="num">${n}.</span>${txt}<small>${c.tag || '—'}</small>
      ${select('person:' + c.id, 'Owner of ' + c.name, names, c.who)}
      ${select('move:' + c.id, 'Stage of ' + c.name, lanes, c.status)}${more}`;
        break;
      case 'tide':
        inside = `${img}<div class="water-note">${meta(c)}${txt}<p>${esc(c.note)}</p>${more}</div>`;
        break;
      case 'still':
        inside = `<div class="film">${img}<small>${n}</small></div><div class="caption">${txt}${more}</div>`;
        break;
      case 'ember':
        inside = `${img}<div>${txt}${meta(c)}</div>${more}`;
        break;
      case 'moss':
        inside = `${img || '<div class="field-icon">' + G(c.img === 'audio' ? 'audio-lines' : c.items.length ? 'list-checks' : 'notebook-pen', 21) + '</div>'}<div>${txt}${meta(c)}</div>${more}`;
        break;
      case 'veil':
        inside = `${B('complete:' + c.id, G(c.status === 3 ? 'circle-check' : 'circle', 21), 'complete', c.status === 3 ? 'Reopen' : 'Mark done')}
      <div>${txt}${meta(c)}</div>${img}${more}`;
        break;
      case 'halo':
        inside = `${img}<div class="paper">${txt}${meta(c)}</div>${more}`;
        break;
      case 'forma':
        inside = `${img}<div class="line">${txt}${more}</div>${meta(c)}`;
        break;
      case 'thread':
        inside = `<i class="port"></i>${img}${txt}${meta(c)}${more}`;
        break;
      default:
        inside = `${img}<div class="line">${txt}${more}</div>${meta(c)}
      ${c.items.length ? `<div class="progress"><i style="width:${(100 * checkCount(c)) / c.items.length}%"></i></div>` : ''}`;
    }
    return `<article class="tile t${c.id}${classOn(activeRow === c.id)}" data-task="${c.id}" draggable="true">${inside}</article>`;
  }
  const newCard = (i, cls = '') => I('create:' + i, 'plus', 'Add to ' + lanes[i], cls, 17);
  const empty = (i) => B('create:' + i, G('plus', 15) + 'Add a card', 'empty');
  function group(i, children = '') {
    const list = laneCards(i),
      open = lane === i;
    const folds = ['veil', 'ember'].includes(design);
    const head = `${symbol(i)}<h2>${lanes[i]}</h2><b>${list.length}</b>`;
    const label = folds
      ? B('stage:' + i, head + G(open ? 'chevron-up' : 'chevron-down', 16), 'fold')
      : head;
    return `<section class="group l${i} ${open ? 'active' : ''}" data-lane="${i}">
    <header>${label}${newCard(i)}</header>
    ${folds && !open ? '' : `<div class="cards">${children || list.map(tile).join('') || empty(i)}</div>`}</section>`;
  }
  function pathOrbit() {
    const track = `<svg aria-hidden="true" viewBox="0 0 450 450"><circle cx="225" cy="225" r="189" fill="none" stroke="currentColor" stroke-opacity=".25"/><circle cx="225" cy="225" r="156" fill="none" stroke="currentColor" stroke-opacity=".4" stroke-dasharray="1 7"/></svg>`;
    return `<div class="orbital">${track}<div class="planet"></div><div class="center-label"><small>Phase ${two(lane + 1)}</small><strong>${lanes[lane]}</strong></div>
    ${lanes.map((n, i) => B('stage:' + i, `<i></i>${n} <span>${laneCards(i).length}</span>`, 'satellite l' + i + classOn(lane === i))).join('')}</div>`;
  }
  const leftRight = (action, title) =>
    `<div class="step">${I(action + ':-1', 'chevron-left', 'Previous ' + title)}${I(action + ':1', 'chevron-right', 'Next ' + title)}</div>`;
  function board() {
    const project = `<div class="project"><div><small class="context">${
      {
        still: 'Contact sheet  /  01',
        ledger: 'Project register',
        carbon: '~/projects / 01',
        moss: 'FIELD NOTES   /   22°25′ S  ·  44°50′ W',
        meadow: 'Personal garden',
        ember: 'A journal in four parts',
        kite: 'Studio wall',
        forma: 'Project 01',
        veil: 'Personal',
        thread: 'Workspace',
        halo: 'Personal space',
        tide: 'Serra Fina',
      }[design]
    }</small><h1>Night atlas${design === 'forma' ? '<i>.</i>' : ''}</h1></div>
    <div class="buttons">${B('mine', G(mine ? 'user-round' : 'users-round', 16) + (mine ? 'Mine' : 'Everyone'), 'filter' + classOn(mine), 'Toggle my tasks')}
    ${B('create:' + lane, G('plus', 16) + '<span>New card</span>', 'primary', 'Add card')}</div></div>`;
    const all = lanes.map((_, i) => group(i)).join('');
    const currentGroup = laneCards(lane);
    let contents = `<div class="groups">${all}</div>`;
    switch (design) {
      case 'halo':
        contents = `<div class="split">${pathOrbit()}${group(lane)}</div>`;
        break;
      case 'tide': {
        const top = currentGroup.find((c) => c.id === selected) || currentGroup[0];
        contents = `<div class="deck" data-lane="${lane}">${stageTabs()}<div class="stack ${currentGroup.length > 1 ? 'layered' : ''}">${top ? tile(top) : empty(lane)}</div>
        ${top ? `<div class="deck-footer">${I('page:-1', 'chevron-left', 'Previous card')}<span>${currentGroup.indexOf(top) + 1} / ${currentGroup.length}</span>${I('page:1', 'chevron-right', 'Next card')}${B('advance:' + top.id, lanes[(lane + 1) % 4] + G('arrow-right', 15), 'primary')}</div>` : ''}</div>`;
        break;
      }
      case 'carbon':
        contents = `<div class="terminal"><div class="command">${G('terminal')}<input type="search" data-search placeholder="Filter records…" aria-label="Filter records" value="${esc(typed)}"><kbd>/</kbd></div>
      ${contents}<div class="guide"><span>↑ ↓ Select</span><span>Enter Open</span><span>→ Move</span><span>M Actions</span><span>N New</span></div></div>`;
        break;
      case 'thread':
        contents = `<div class="graph" data-scroll="graph"><div class="network" style="zoom:${scale}"><svg class="edges" aria-hidden="true"></svg>${contents}</div></div>
      <div class="zoom">${I('zoom:-1', 'minus', 'Zoom out') + B('fit', Math.round(scale * 100) + '%', '', 'Fit graph') + I('zoom:1', 'plus', 'Zoom in')}</div>`;
        break;
      case 'ledger':
        contents = `<div class="register"><div class="list-head"><span>No.</span><span>Entry</span><span>When / where</span><span>Owner</span><span>Stage</span></div>${contents}</div>`;
        break;
      case 'meadow':
        contents = `<div class="garden">${flowers(84, 7)}${flowers(52, 6)}${flowers(40, 8)}</div>${contents}`;
        break;
      case 'still':
        contents = `<div class="table-controls">${stageTabs()}${B('order', G('arrow-right-left', 15) + 'Reverse', 'filter' + classOn(reverse))}</div>
      <div class="lightbox" data-lane="${lane}">${(reverse ? currentGroup.reverse() : currentGroup).map(tile).join('') || empty(lane)}</div>
      <div class="contact-strip">${data
        .filter((c) => !mine || c.who === 0)
        .map((c) =>
          B('see:' + c.id, art(c, true) + two(c.id + 1), 'negative' + classOn(lane === c.status), c.name)
        )
        .join('')}</div>`;
        break;
      case 'moss':
        contents = `<div class="cross-map">${contents}<span class="cross">${G('compass', 28)}</span></div>`;
        break;
      case 'veil':
        contents = `<div class="stacks">${contents}</div>`;
        break;
    }
    return `<section class="board">${project}${contents}</section>`;
  }

  // The record uses the same fields in different reading orders.
  function recordView() {
    const c = current(),
      items = c.items,
      text = esc(c.name);
    const controls = `<div class="record-bar">${B('view:kanban', G('arrow-left', 16) + 'Night atlas', 'back')}
   ${leftRight('cycle', 'record')}${B('view:time', G('timer', 16) + 'Focus', 'track')}
   ${I('actions:' + c.id, 'ellipsis', 'Record actions')}</div>`;
    const title = `<div class="subject"><small>${design === 'carbon' ? 'record/' + two(c.id + 1) + '.lingua' : 'Record ' + two(c.id + 1)}</small>
   <h1 contenteditable="plaintext-only" aria-label="Record title" role="textbox" data-edit="name">${text}</h1></div>`;
    const note = `<div class="note" contenteditable="plaintext-only" role="textbox" aria-label="Note" data-edit="note" data-empty="Write a note…">${esc(c.note)}</div>`;
    const details = `<div class="details">
   <label>${G(marks[c.status], 16)}${select('move:' + c.id, 'Stage', lanes, c.status)}</label>
   <label>${user(c)}${select('person:' + c.id, 'Owner', names, c.who)}</label>
   ${c.tag ? `<span>${G('calendar', 15)}${esc(c.tag)}</span>` : ''}</div>`;
    const checklist = `<section class="checklist"><div><h2>Checklist</h2><small>${checkCount(c)} / ${items.length}</small></div>
   ${items.map((it, i) => `<label><input type="checkbox" data-check="${i}" ${it.done ? 'checked' : ''}><span>${esc(it.name)}</span></label>`).join('')}
   <form data-form="item"><input name="text" placeholder="Add an item" aria-label="New item" maxlength="120" required><button class="icon" aria-label="Add item">${G('plus')}</button></form></section>`;
    const visual = art(c, true);
    const strip = `<div class="contact-strip">${data.map((item) => B('record:' + item.id, art(item, true) + two(item.id + 1), 'negative' + classOn(item.id === selected), item.name)).join('')}</div>`;
    const body = {
      halo: `<div class="lens">${visual}</div><div class="reading">${title + details + note + checklist}</div>`,
      forma: `<div class="form-title">${title + details}</div><div class="spread">${visual}<div>${note + checklist}</div></div>`,
      still: `<div class="light-frame">${visual}</div><div class="reading">${title + note + details + checklist}</div>${strip}`,
      carbon: `<aside>${data.map((item) => B('record:' + item.id, two(item.id + 1) + ' ' + esc(item.name), 'file' + classOn(item === c))).join('')}</aside><div class="reading">${title + details + note + checklist}</div>`,
      ledger: `<div class="margin">${title + details + visual}</div><div class="reading">${note + checklist}</div>`,
      thread: `<div class="cluster">${title + details + visual}</div><div class="offshoot">${note + checklist}</div>`,
      ember: `<div class="chapter-title">${title + details}</div><div class="reading">${note + checklist}</div>`,
      kite: `<div class="cutout">${visual + title + details}</div><div class="paper-note">${note + checklist}</div>`,
      moss: `<div class="reading">${title + details + note + checklist}</div><div class="map-print">${visual}<small>FIG. ${two(c.id + 1)} &nbsp; / &nbsp; SERRA FINA</small></div>`,
      meadow: `<div class="reading">${flowers(70) + title + note + details + visual + checklist}</div>`,
      tide: `<div class="reading">${title + details + note + checklist}</div>`,
      veil: `<div class="reading">${visual + title + note + details + checklist}</div>`,
    }[design];
    return `<section class="reader">${controls}<div class="record-body">${body}</div></section>`;
  }
  function ring() {
    const ticks = Array.from(
      { length: 60 },
      (_, i) =>
        `<path d="M100 5v${i % 5 === 0 ? 8 : 3}" stroke-width="${i % 5 === 0 ? 1.4 : 0.8}" transform="rotate(${i * 6} 100 100)"/>`
    ).join('');
    return `<svg class="dial" viewBox="0 0 200 200" aria-hidden="true" fill="none"><g stroke="currentColor" opacity=".5">${ticks}</g>
  <circle cx="100" cy="100" r="83" stroke="currentColor" stroke-opacity=".18"/>
  <circle class="elapsed" cx="100" cy="100" r="83" stroke="var(--ac)" stroke-width="2" pathLength="100" transform="rotate(-90 100 100)"/>
  <circle class="sweep" cx="100" cy="9" r="3.6" fill="var(--ac)"/></svg>`;
  }
  function timeView() {
    const target = task(clockId);
    const attach = `<div class="assignment">${G(bound ? 'file-text' : 'timer')}<select data-select="clock" aria-label="Time belongs to" ${tracking() ? 'disabled' : ''}>
  <option value="none"${bound ? '' : ' selected'}>Standalone stopwatch</option>
  ${data.map((c) => `<option value="${c.id}" ${bound && c === target ? 'selected' : ''}>${esc(c.name)}</option>`).join('')}</select></div>`;
    const readout = `<strong data-time>${clockText(now())}</strong>`;
    const instrument =
      {
        meadow: flowers(340, 12),
        moss: ring(),
        halo: ring(),
        veil: ring(),
        still: art(target, true),
        thread: ring(),
        tide: '<i class="sunmark"></i>',
        forma: '<div class="ruler"></div>',
        carbon: '<i class="gridmask"></i>',
        ember: '<i class="glow-sun"></i>',
      }[design] || '';
    const active = timer !== null;
    return `<section class="time">
   <div class="clock">${attach}<div class="instrument">${instrument}${readout}</div>
    <div class="progress"><i data-meter></i></div>
    <div class="clock-controls">${B('run', G(active ? 'pause' : 'play', 16) + (active ? 'Pause' : elapsed ? 'Resume' : 'Start'), 'primary')}
      ${tracking() ? B('stop', G('square', 15) + 'Stop', 'stop') : ''}
      ${B('goals', clockGoal + ' min' + G('chevron-down', 14), 'goal', 'Change target duration')}
      ${B('log', G('history', 16) + 'Log' + (logs.length ? ' · ' + logs.length : ''), 'log')}
    </div>
    <small>${bound ? 'Time logs to this record' : 'Standalone · no record attached'}</small>
   </div>${design === 'ledger' ? logEntries() : ''}
 </section>`;
  }
  function logEntries() {
    return `<div class="logbook"><h2>Work log</h2>${logs.map((entry) => `<div><span>${entry.id === null ? 'Standalone' : esc(task(entry.id).name)}</span><b>${clockText(entry.time)}</b></div>`).join('') || '<p>Stop a session to add your first interval.</p>'}</div>`;
  }
  function tick() {
    const label = root.querySelector('[data-time]');
    if (!label) return;
    const t = now(),
      ratio = Math.min(1, t / (clockGoal * 60000));
    const text = clockText(t);
    if (label.textContent !== text || !label.childElementCount)
      label.innerHTML = text
        .split('')
        .map((n) => `<span>${n}</span>`)
        .join('');
    root.querySelector('[data-meter]').style.width = ratio * 100 + '%';
    root.querySelector('.elapsed')?.setAttribute('stroke-dasharray', ratio * 100 + ' 100');
    root
      .querySelector('.sweep')
      ?.setAttribute('transform', 'rotate(' + (360 * (t % 60000)) / 60000 + ' 100 100)');
  }
  function actionsView() {
    const c = current();
    const actions = [
      ['record:' + c.id, 'file-text', 'Open record'],
      ['view:time', 'timer', 'Focus'],
      ['assign', 'user-round', 'Assign'],
      ['copy', 'copy', 'Duplicate'],
    ];
    const stages = lanes
      .map((n, i) => {
        const token = design === 'forma' ? two(i + 1) : design === 'moss' ? symbol(i) : G(marks[i], 15);
        return B(
          'move:' + i,
          token + '<span>' + n + '</span>' + (i === c.status ? G('check', 15) : ''),
          'pick' + classOn(c.status === i)
        );
      })
      .join('');
    const tools = actions
      .map(([key, g, t], i) =>
        B(key, G(g, 17) + t + (design === 'carbon' ? '<kbd>' + 'OTAC'[i] + '</kbd>' : ''), 'quick')
      )
      .join('');
    const subject = `<div class="subject-line">${art(c)}<b>${esc(c.name)}</b>${I('close', 'x', 'Close')}</div>`;
    const destinations = `<small>Move to</small><div class="picks">${stages}</div>`;
    const commands = `<div class="action-grid">${tools}</div>`;
    if (design === 'halo') {
      return `<div class="orbit-menu">${subject}${commands}</div>${destinations}`;
    }
    if (design === 'tide')
      return (
        subject +
        B(
          'advance:' + c.id,
          'Move to ' + lanes[(c.status + 1) % 4] + G('arrow-right', 15),
          'primary onward'
        ) +
        commands +
        destinations
      );
    if (design === 'thread') return commands + subject + destinations;
    if (['forma', 'moss', 'kite', 'ledger'].includes(design)) return subject + destinations + commands;
    return subject + commands + destinations;
  }
  const findRows = (q) =>
    data
      .filter((c) => (c.name + ' ' + c.note).toLowerCase().includes(q.toLowerCase()))
      .map((c) => B('record:' + c.id, G(marks[c.status], 15) + esc(c.name), 'pick'))
      .join('') || '<p>No matching records</p>';
  function modal() {
    if (!overlay) return '';
    let content = '';
    const head = (t) => `<div class="dialog-head"><h2>${t}</h2>${I('close', 'x', 'Close')}</div>`;
    switch (overlay) {
      case 'actions':
        content = actionsView();
        break;
      case 'assign':
        content =
          head('Assign to') +
          names
            .map((n, i) => B('assign:' + i, user({ who: i }) + n, 'pick' + classOn(i === current().who)))
            .join('');
        break;
      case 'switch':
        content =
          head('Design directions') +
          `<div class="choices">${ids.map((id) => B('style:' + id, G(studies[id][1]) + titleOf(id), 'pick' + classOn(id === design))).join('')}</div><a href="index.html#view=${view}">All 16 directions ${G('arrow-up-right', 15)}</a>`;
        break;
      case 'search':
        content =
          head('Find a record') +
          `<input type="search" data-autofocus data-find aria-label="Search records" placeholder="Title or note"><div class="matches">${findRows('')}</div>`;
        break;
      case 'create':
        content =
          head('Add to ' + lanes[lane]) +
          `<form data-form="create"><input name="text" data-autofocus placeholder="Card title" aria-label="Card title" maxlength="100" required><button class="primary">Add card</button></form>`;
        break;
      case 'goals':
        content =
          head('Focus target') +
          [5, 15, 25, 45, 60]
            .map((n) => B('goal:' + n, G('clock-3') + n + ' minutes', 'pick' + classOn(clockGoal === n)))
            .join('');
        break;
      case 'log':
        content = I('close', 'x', 'Close', 'log-close') + logEntries();
        break;
      case 'options':
        content =
          head('Display') +
          [
            ['large', 'Larger text', large],
            ['media', 'Card artwork', media],
          ]
            .map(([a, n, on]) => B(a, n + G(on ? 'square-check' : 'square'), 'pick preference'))
            .join('') +
          '<p>Use [ and ] to switch directions, 1–4 for examples, F for focus and / to find a record.</p><p>This is a local sample. Reload to reset it.</p>';
        break;
    }
    return `<div class="scrim ${overlay}" data-dismiss><section role="dialog" aria-label="${overlay}" aria-modal="true" class="dialog">${content}</section></div>`;
  }

  // Keep edits and the running clock when changing studies within the tab.
  function route() {
    const parts = location.hash.slice(1).split('/');
    design = ids.includes(parts[0]) ? parts[0] : document.body.dataset.study;
    show(examplesList.includes(parts.at(-1)) ? parts.at(-1) : 'kanban');
    draw();
  }
  function show(key) {
    view = key;
    overlay = '';
    typed = '';
    if (view === 'popover') {
      if (mine && current().who !== 0) mine = false;
      lane = current().status;
      anchor = 'menu:' + selected;
      overlay = 'actions';
    }
    if (view === 'time' && !tracking()) clockId = selected;
  }
  function fitGraph() {
    const graph = root.querySelector('.graph');
    if (!graph) return;
    const net = graph.firstElementChild;
    const box = net.getBoundingClientRect();
    const positions = [...net.querySelectorAll('.group')].map((group) =>
      [...group.querySelectorAll('.tile')].map((el) => {
        const r = el.getBoundingClientRect();
        return {
          x: (r.left - box.left) / scale,
          y: (r.top + r.height / 2 - box.top) / scale,
          end: (r.right - box.left) / scale,
        };
      })
    );
    const svg = net.querySelector('.edges');
    svg.setAttribute('viewBox', '0 0 ' + box.width / scale + ' ' + box.height / scale);
    svg.innerHTML = positions
      .slice(1)
      .map((next, i) =>
        next
          .map((b, j) => {
            const a = positions[i][j % positions[i].length];
            if (!a) return '';
            const mid = (a.end + b.x) / 2;
            return `<path d="M${a.end} ${a.y} C${mid} ${a.y},${mid} ${b.y},${b.x} ${b.y}" fill="none" stroke="currentColor" stroke-width="1.4"/>`;
          })
          .join('')
      )
      .join('');
  }
  function position() {
    fitGraph();
    const existing = root.querySelector('.actions .dialog');
    if (existing) {
      existing.style.position = '';
      existing.style.top = '';
      existing.style.left = '';
    }
    const dlg = root.querySelector('.actions .dialog');
    const src = anchor && root.querySelector('[data-action="' + anchor + '"]');
    if (
      !dlg ||
      !src ||
      innerWidth < 805 ||
      ['halo', 'carbon', 'veil', 'tide', 'thread', 'kite', 'ember', 'meadow', 'forma', 'moss'].includes(
        design
      )
    )
      return;
    const r = src.getBoundingClientRect();
    const x =
      r.right + 12 + dlg.offsetWidth < innerWidth - 16 ? r.right + 12 : r.left - 12 - dlg.offsetWidth;
    dlg.style.left = Math.max(12, x) + 'px';
    dlg.style.top = Math.max(70, Math.min(r.top - 24, innerHeight - dlg.offsetHeight - 74)) + 'px';
    dlg.style.position = 'fixed';
  }
  function draw() {
    const old = document.activeElement,
      act = old?.dataset.action,
      focus = old?.dataset.check;
    const prev = root.dataset.view;
    const sameDesign = design === root.dataset.design;
    root.dataset.design = design;
    const page = root.querySelector('main');
    const y = prev === view && sameDesign ? page?.scrollTop || 0 : 0;
    const offsets = [...root.querySelectorAll('[data-scroll]')].map((el) => [el.scrollLeft, el.scrollTop]);
    const draft = root.querySelector('[data-form="item"] input')?.value;
    const sameRecord = root.dataset.record === String(selected);
    root.dataset.record = selected;
    document.body.className =
      design + ' ' + (large ? 'large ' : '') + (focusMode ? 'focused ' : '') + (media ? '' : 'no-media');
    root.dataset.view = view;
    root.classList.toggle('enter', prev !== view || !sameDesign);
    document.title = titleOf(design) + ' · ' + examples[view][0] + ' · Lince';
    const hash = '#' + (design === document.body.dataset.study ? '' : design + '/') + view;
    if (location.hash !== hash) history.replaceState(null, '', hash);
    root.innerHTML =
      mainNav() +
      `<main>${view === 'record' ? recordView() : view === 'time' ? timeView() : board()}</main>` +
      modal();
    const main = root.querySelector('main');
    main.scrollTop = y;
    if (prev === view)
      root.querySelectorAll('[data-scroll]').forEach((el, i) => el.scrollTo(...(offsets[i] || [0, 0])));
    const item = root.querySelector('[data-form="item"] input');
    if (sameRecord && draft && item) item.value = draft;
    if (overlay === 'actions')
      root
        .querySelector('[data-action="' + anchor + '"]')
        ?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    if (queued) {
      root.querySelector(queued)?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
      queued = '';
    }
    if (design === 'carbon' && typed) filterTerminal();
    if (overlay) {
      main.inert = true;
      if (overlay !== 'actions') root.querySelectorAll('nav,.restore').forEach((el) => (el.inert = true));
      root.querySelector('.dialog [data-autofocus],.dialog button')?.focus({ preventScroll: true });
      root.querySelector('.dialog [data-autofocus]')?.focus({ preventScroll: true });
    } else {
      const el =
        focus != null
          ? root.querySelector('[data-check="' + focus + '"]')
          : act && root.querySelector('[data-action="' + act + '"]');
      el?.focus({ preventScroll: true });
    }
    position();
    tick();
  }
  function setStyle(id) {
    design = id;
    if (view === 'popover') {
      overlay = 'actions';
      anchor = 'menu:' + selected;
    }
    if (overlay === 'actions') anchor = (view === 'record' ? 'actions:' : 'menu:') + selected;
    else overlay = '';
  }
  function pick(id) {
    selected = Number(id);
    lane = current().status;
    activeRow = selected;
  }
  function stage(index) {
    lane = index;
    const row = laneCards(index)[0];
    if (row) {
      selected = row.id;
      activeRow = row.id;
    }
  }
  function move(c, index) {
    const old = c.status;
    if (index === old) return;
    c.status = index;
    pick(c.id);
    queued = '[data-task="' + c.id + '"]';
    tell('Moved to ' + lanes[index], () => {
      c.status = old;
      pick(c.id);
    });
  }
  function dispatch(action) {
    const [cmd, value] = action.split(':'),
      id = Number(value);
    if (['prev', 'next', 'style'].includes(cmd)) {
      setStyle(
        cmd === 'style' ? value : ids[wrap(ids.indexOf(design) + (cmd === 'next' ? 1 : -1), ids.length)]
      );
      draw();
      return;
    }
    const previous = overlay;
    overlay = '';
    if (
      view === 'popover' &&
      !['assign', 'options', 'switch', 'search', 'large', 'media'].includes(cmd) &&
      !(cmd === 'close' && previous !== 'actions')
    )
      view = 'kanban';
    switch (cmd) {
      case 'close':
        break;
      case 'focus':
        focusMode = !focusMode;
        break;
      case 'large':
        large = !large;
        overlay = 'options';
        break;
      case 'media':
        media = !media;
        overlay = 'options';
        break;
      case 'order':
        reverse = !reverse;
        break;
      case 'switch':
      case 'options':
      case 'search':
      case 'goals':
      case 'log':
        overlay = cmd;
        break;
      case 'view':
        show(value);
        break;
      case 'stage':
        stage(id);
        break;
      case 'mine':
        mine = !mine;
        break;
      case 'create':
        lane = id;
        overlay = 'create';
        break;
      case 'record':
        pick(id);
        show('record');
        break;
      case 'see':
        pick(id);
        queued = '[data-task="' + id + '"]';
        break;
      case 'page': {
        const visible = laneCards(lane);
        const first = Math.max(0, visible.indexOf(current()));
        if (visible.length) pick(visible[wrap(first + id, visible.length)].id);
        break;
      }
      case 'cycle':
        pick(data[wrap(data.indexOf(current()) + id, data.length)].id);
        break;
      case 'menu':
      case 'actions':
        pick(id);
        anchor = action;
        overlay = 'actions';
        break;
      case 'assign':
        if (value == null) overlay = 'assign';
        else {
          current().who = id;
          if (view === 'popover') view = 'kanban';
          tell('Assigned to ' + names[id]);
        }
        break;
      case 'copy': {
        const c = structuredClone(current());
        c.id = data.length;
        c.name += ' · copy';
        data.push(c);
        pick(c.id);
        show('kanban');
        queued = '[data-task="' + c.id + '"]';
        tell('Card duplicated');
        break;
      }
      case 'complete':
        move(task(id), task(id).status === 3 ? 2 : 3);
        break;
      case 'advance':
        move(task(id), (task(id).status + 1) % 4);
        break;
      case 'move':
        move(current(), id);
        break;
      case 'zoom':
        scale = Math.max(0.45, Math.min(1.5, scale + 0.1 * id));
        break;
      case 'fit': {
        const el = root.querySelector('.graph');
        scale = Math.max(0.28, Math.min(1, el.clientWidth / el.firstElementChild.offsetWidth));
        break;
      }
      case 'goal':
        clockGoal = id;
        break;
      case 'run':
        if (timer == null) timer = Date.now();
        else {
          elapsed = now();
          timer = null;
        }
        break;
      case 'stop':
        logs.unshift({ id: bound ? clockId : null, time: now() });
        timer = null;
        elapsed = 0;
        overlay = 'log';
        break;
    }
    if (view === 'popover' && !overlay && previous !== 'actions' && cmd === 'close') overlay = 'actions';
    if (view === 'popover' && !overlay) view = 'kanban';
    draw();
    if (previous === 'actions' && !overlay && cmd === 'close')
      root.querySelector('[data-action="' + anchor + '"]')?.focus({ preventScroll: true });
  }
  function filterTerminal() {
    const matches = [];
    root.querySelectorAll('[data-task]').forEach((el) => {
      const c = task(el.dataset.task);
      el.hidden = !(c.name + ' ' + c.tag + ' ' + names[c.who]).toLowerCase().includes(typed.toLowerCase());
      if (!el.hidden) matches.push(c.id);
    });
    if (!matches.includes(activeRow) && matches.length) activeRow = matches[0];
    root
      .querySelectorAll('[data-task]')
      .forEach((el) => el.classList.toggle('is-on', Number(el.dataset.task) === activeRow));
    return matches;
  }
  feedback.onclick = (e) => {
    if (e.target.closest('[data-action="undo"]') && undo) {
      undo();
      undo = null;
      feedback.className = '';
      draw();
    }
  };
  root.addEventListener('click', (e) => {
    const action = e.target.closest('[data-action]')?.dataset.action;
    if (action) dispatch(action);
    else if (e.target.hasAttribute('data-dismiss')) dispatch('close');
  });
  root.addEventListener('contextmenu', (e) => {
    const el = e.target.closest('[data-task]');
    if (el) {
      e.preventDefault();
      dispatch('menu:' + el.dataset.task);
    }
  });
  root.addEventListener('input', (e) => {
    const t = e.target;
    if (t.hasAttribute('data-find')) root.querySelector('.matches').innerHTML = findRows(t.value);
    if (t.hasAttribute('data-search')) {
      typed = t.value;
      filterTerminal();
    }
    if (t.dataset.edit) {
      const v = (t.dataset.edit === 'name' ? t.textContent : t.innerText).trim();
      if (v || t.dataset.edit === 'note') current()[t.dataset.edit] = v;
    }
  });
  root.addEventListener('focusout', (e) => {
    if (e.target.dataset.edit === 'name' && !e.target.innerText.trim())
      e.target.textContent = current().name;
  });
  root.addEventListener('change', (e) => {
    const t = e.target;
    if (t.dataset.check != null) {
      const it = current().items[Number(t.dataset.check)];
      it.done = t.checked;
    } else if (t.dataset.select) {
      const [key, id] = t.dataset.select.split(':');
      if (key === 'move') move(task(id), Number(t.value));
      if (key === 'person') {
        task(id).who = Number(t.value);
        tell('Assigned to ' + names[task(id).who]);
      }
      if (key === 'clock') {
        bound = t.value !== 'none';
        if (bound) clockId = Number(t.value);
      }
    } else return;
    draw();
  });
  root.addEventListener('submit', (e) => {
    e.preventDefault();
    const kind = e.target.dataset.form;
    const input = e.target.elements.text;
    const value = input.value.trim();
    if (!value) {
      input.focus();
      return;
    }
    if (kind === 'create') {
      const c = {
        id: data.length,
        name: value,
        note: '',
        who: 0,
        status: lane,
        img: '',
        tag: '',
        items: [],
      };
      data.push(c);
      pick(c.id);
      show('kanban');
      queued = '[data-task="' + c.id + '"]';
      tell('Added to ' + lanes[lane]);
    } else if (kind === 'item') {
      current().items.push({ name: value, done: false });
      input.value = '';
    }
    draw();
    if (kind === 'item') root.querySelector('[data-form="item"] input').focus();
  });
  root.addEventListener('dragstart', (e) => {
    const el = e.target.closest('[data-task]');
    if (el) e.dataTransfer.setData('application/lince-task', el.dataset.task);
  });
  root.addEventListener('dragover', (e) => {
    if (!e.dataTransfer.types.includes('application/lince-task')) return;
    const el = e.target.closest('[data-lane],[data-action^="stage:"]');
    if (el) {
      e.preventDefault();
      el.classList.add('over');
    }
  });
  root.addEventListener('dragleave', (e) => {
    const el = e.target.closest('.over');
    if (el && !el.contains(e.relatedTarget)) el.classList.remove('over');
  });
  root.addEventListener('dragend', () =>
    root.querySelectorAll('.over').forEach((el) => el.classList.remove('over'))
  );
  root.addEventListener('drop', (e) => {
    const el = e.target.closest('[data-lane],[data-action^="stage:"]'),
      payload = e.dataTransfer.getData('application/lince-task');
    if (!el || !payload || !task(payload)) return;
    e.preventDefault();
    move(task(payload), Number(el.dataset.lane ?? el.dataset.action.split(':')[1]));
    draw();
  });
  let swipe;
  root.addEventListener(
    'touchstart',
    (e) => {
      swipe = e.touches[0].clientX;
    },
    { passive: true }
  );
  root.addEventListener('touchend', (e) => {
    if (design !== 'tide' || !e.target.closest('.deck')) return;
    const delta = e.changedTouches[0].clientX - swipe;
    if (Math.abs(delta) > 60) dispatch(delta < 0 ? 'page:1' : 'page:-1');
  });
  root.addEventListener('pointerdown', (e) => {
    const graph = e.target.closest('.graph');
    if (!graph || e.target.closest('.tile,button') || e.pointerType !== 'mouse') return;
    graph.setPointerCapture(e.pointerId);
    const x = graph.scrollLeft,
      y = graph.scrollTop;
    graph.onpointermove = (ev) => {
      graph.scrollLeft = x + e.clientX - ev.clientX;
      graph.scrollTop = y + e.clientY - ev.clientY;
    };
    graph.onlostpointercapture = () => (graph.onpointermove = null);
  });
  document.addEventListener('keydown', (e) => {
    const t = e.target,
      key = e.key;
    if (key === 'Escape') {
      if (overlay) dispatch('close');
      else if (focusMode) dispatch('focus');
      else t.blur();
      return;
    }
    if (key === 'Enter' && t.dataset.edit === 'name') {
      e.preventDefault();
      t.blur();
      return;
    }
    if (key === 'Enter' && t.hasAttribute('data-search')) {
      const first = filterTerminal()[0];
      if (first != null) dispatch('record:' + first);
      return;
    }
    if (key === 'Enter' && t.hasAttribute('data-find')) {
      root.querySelector('.matches button')?.click();
      return;
    }
    if (t.matches('input,textarea,select,[contenteditable]') || e.ctrlKey || e.altKey || e.metaKey) return;
    if (key === '[' || key === ']') {
      dispatch(key === '[' ? 'prev' : 'next');
      return;
    }
    if (/^[1-4]$/.test(key)) {
      dispatch('view:' + examplesList[Number(key) - 1]);
      return;
    }
    if (overlay === 'actions') {
      const keys = { o: 'record:' + selected, t: 'view:time', a: 'assign', c: 'copy' };
      if (design === 'carbon' && keys[key]) {
        dispatch(keys[key]);
        return;
      }
      if (['ArrowDown', 'ArrowUp', 'ArrowLeft', 'ArrowRight'].includes(key)) {
        e.preventDefault();
        const items = [...root.querySelectorAll('.actions button')];
        const delta = ['ArrowUp', 'ArrowLeft'].includes(key) ? -1 : 1;
        items[wrap(items.indexOf(t) + delta, items.length)]?.focus();
      }
    }
    if (overlay) return;
    if (key === 'f') dispatch('focus');
    if (key === '/') {
      e.preventDefault();
      if (design === 'carbon' && view === 'kanban') root.querySelector('[data-search]').focus();
      else dispatch('search');
    }
    if (design === 'carbon' && view === 'kanban') {
      const matches = filterTerminal();
      if (key === 'n') dispatch('create:' + lane);
      if (!matches.length) return;
      if (key === 'ArrowDown' || key === 'ArrowUp') {
        e.preventDefault();
        activeRow =
          matches[wrap(matches.indexOf(activeRow) + (key === 'ArrowDown' ? 1 : -1), matches.length)];
        filterTerminal();
        root.querySelector('[data-task="' + activeRow + '"]').scrollIntoView({ block: 'nearest' });
      }
      if (key === 'Enter' && !t.closest('button,a')) dispatch('record:' + activeRow);
      if (key === 'm') dispatch('menu:' + activeRow);
      if (key === 'ArrowRight') {
        e.preventDefault();
        dispatch('advance:' + activeRow);
      }
    }
  });
  window.addEventListener('resize', position);
  window.addEventListener('hashchange', route);
  setInterval(() => {
    if (timer !== null) tick();
  }, 200);
  route();
  document.fonts.ready.then(position);
})();
