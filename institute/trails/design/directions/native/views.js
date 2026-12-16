// Small instruments share their field values with the inspector and the native-control list.
const bound = (x, a, b) => Math.max(a, Math.min(x, b));
const pad = (x) => String(x).padStart(2, '0');
const figure = (inner, title, sub = '') =>
  `<figure class="plot"><svg viewBox="0 0 420 178" role="img" aria-label="${E(title)}" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" fill="none">${inner}</svg><figcaption>${E(title)}<span>${E(sub)}</span></figcaption></figure>`;
const tag = (x, y, t) =>
  `<text x="${x}" y="${y}" stroke="none" font-size="11" fill="currentColor" text-anchor="middle">${E(t)}</text>`;
const dot = (x, y, r = 4) =>
  `<circle cx="${x}" cy="${y}" r="${r}" stroke="var(--base)" fill="var(--accent)" />`;
const repeat = (n, f) => Array.from({ length: n }, (_, i) => f(i)).join('');
function drawing() {
  const q = state(),
    n = current;
  if (n === 64) {
    const [width, depth, bore, h] = [2, 4, 6, 13].map((i) => parseFloat(valueAt(i)));
    if (!(width > 0 && depth > 0 && h > 0 && bore >= 0 && bore < Math.min(width, depth)))
      return issue('Check the dimensions. The bore must fit inside the solid.');
    const k = Math.min(278 / (width + depth), 118 / (0.44 * (width + depth) + h)),
      w = k * width,
      d = k * depth,
      r = (k * bore) / 2,
      x = w / 2,
      y = d / 2;
    const plane = `matrix(1 .44 -1 .44 ${210 - x + y} ${86 - 0.44 * (x + y) - (k * h) / 2})`;
    const top = `<g transform="${plane}"><rect width="${w}" height="${d}" fill="var(--tint)" stroke="currentColor"/><circle cx="${x}" cy="${y}" r="${r}" fill="var(--base)" stroke="var(--accent)" stroke-width="1.9"/><path d="M-10 ${y}h${w + 20}M${x} -10v${d + 20}" stroke-dasharray="4 4" opacity=".55"/></g>`;
    return figure(
      `<g transform="translate(0 ${h * k})">${top}</g><g transform="${plane}">${[
        [0, d],
        [w, d],
        [w, 0],
      ]
        .map(([a, b]) => `<path d="M${a} ${b}l${(k * h) / 0.88} ${(k * h) / 0.88}"/>`)
        .join(
          ''
        )}</g>${top}${tag(92, 32, depth + ' mm')}${tag(310, 40, width + ' mm')}${tag(381, 116, h + ' mm')}`,
      'Width × depth · extrusion',
      'Bore Ø ' + bore + ' mm'
    );
  }
  if (n === 74 || n === 75) {
    const e = n === 74 ? 0.0167 : Number(valueAt(2)),
      a = 148,
      b = 72 * Math.sqrt(1 - e * e);
    if (!(e >= 0 && e < 1)) return issue('Enter a bound eccentricity from 0 up to, but excluding, 1.');
    return figure(
      `<path opacity=".3" stroke-dasharray="3 5" d="M18 88H402M210 0V176"/><ellipse cx="210" cy="88" rx="${a}" ry="${b}"/>${dot(210 + a * e, 88, 9)}${dot(62, 88, 5)}<path d="M62 88H${210 + a * e}" stroke="var(--accent)"/>${tag(210 + a * e, 114, 'F')}`,
      'Orbit sketch · axes scaled separately',
      n === 75 ? 'e = ' + e : 'Illustration'
    );
  }
  if (n === 125) {
    const bars = (n === 125 ? [2, 8] : [2]).map((i) => Math.max(parseFloat(valueAt(i)) || 0, 0));
    const max = Math.max(...bars, 600) + 150,
      scale = 300 / max;
    return figure(
      repeat(11, (i) => `<path d="M${78 + i * 30} 12v140" opacity=".13"/>`) +
        bars
          .map(
            (v, i) =>
              `<g transform="translate(0 ${i * 72})">${tag(37, 48, i ? 'B' : 'A')}<path d="M78 68V28H${78 + v * scale}V68H378" stroke-width="2" stroke="var(--accent)"/>${tag(114, 52, v + ' ms')}</g>`
          )
          .join(''),
      'Hold interval · single trigger',
      'Draft'
    );
  }
  if (n === 135 || n === 106 || n === 104 || n === 136) {
    const bend = q.angle || 0;
    return figure(
      `<path opacity=".25" d="M20 130h380M196 15v145" stroke-dasharray="4 4"/><rect x="48" y="113" width="148" height="34" rx="17"/>${dot(62, 130, 7)}<g transform="rotate(${-bend} 196 130)"><path d="M196 114L306 121L338 117L353 138L310 137L196 146Z" fill="var(--tint)"/>${repeat(12, (i) => `<path d="M${201 + i * 9} ${114 + i / 2}v${32 - i}" opacity=".4"/>`)}${dot(308, 130)}</g>${dot(196, 130, 8)}${tag(168, 94, bend + '°')}`,
      'Pose sketch',
      'Local'
    );
  }
  if (n === 110) {
    q.cells ??= new Set([63, 64, 66, 87, 91, 110, 116, 134, 140, 159, 163, 184, 185, 187]);
    return (
      `<div class="garden">${repeat(240, (i) => `<button data-action="cell" data-i="${i}" aria-label="Cell ${i + 1}" aria-pressed="${q.cells.has(i)}" class="${q.cells.has(i) ? 'on' : ''}"></button>`)}</div>` +
      note('Sample patch · ' + q.cells.size + ' live cells · generation ' + (q.generation || 0))
    );
  }
  if (n === 163) {
    const w = bound(+valueAt(0) || 0, 1, 100000),
      h = bound(+valueAt(1) || 0, 1, 100000),
      s = Math.min(265 / w, 126 / h);
    return figure(
      `<rect x="${210 - (s * w) / 2}" y="${89 - (s * h) / 2}" width="${s * w}" height="${s * h}" stroke="var(--accent)" fill="var(--tint)"/>${tag(210, 18, w + ' px')}${tag(380, 90, h + ' px')}`,
      'Placement · fit to view',
      q.applied || 'Draft'
    );
  }
  if (n === 166 || n === 146 || n === 48 || n === 151) {
    const d = n === 151 ? bound(Number(valueAt(8)) || 0, 1, 52) : 17;
    const area = n === 146 || n === 166;
    return figure(
      `<g transform="translate(210 120) scale(1 .46) rotate(32)">${repeat(17, (i) => `<path d="M${-240 + i * 30} -240V240M-240 ${-240 + i * 30}H240" opacity=".12"/>`)}${area ? '<circle r="132" stroke-dasharray="5 4" fill="var(--tint)"/>' : ''}<rect x="-81" y="-58" width="162" height="116" fill="var(--tint)"/></g>
   <path d="M172 78v-${d}M310 117v-${d}M248 162v-${d}M110 123v-${d}"/><path d="M172 78L310 117 248 162 110 123Z" transform="translate(0 -${d})" fill="var(--base)" stroke="var(--accent)"/>${dot(210, 120 - d)}${area ? dot(80, 92) + dot(350, 130) : ''}`,
      area ? 'Area · sample target' : n === 151 ? 'Depth · ' + d : 'Workspace placement',
      'Sketch'
    );
  }
  return '';
}
function simulation() {
  const data = genericParts(),
    q = sessions();
  let body;
  try {
    const source = JSON.parse(valueAt(25)),
      { cells, inputs, checks } = source;
    const frame = bound(q.frame || 0, 0, inputs.length);
    const live = inputs[frame - 1];
    body =
      intro(
        source.name,
        'Seed ' + source.seed + ' · ' + checks.length + ' checks',
        status(inputs.length + ' inputs')
      ) +
      `<div class="sim">${cells.map((c) => `<div class="${[live?.cell, live?.event?.peer].includes(c.name) ? 'hot' : ''}">${I('database', 21)}<strong>${E(c.name)}</strong><small>${c.seed.length} ${c.seed.length === 1 ? 'seed' : 'seeds'}</small></div>`).join('')}</div>` +
      (inputs.length
        ? rail(
            bare('frame', 'chevron-left', 'Previous input', { d: -1 }),
            button('frame', frame + ' / ' + inputs.length + ' · Step through inputs', 'step-forward', '', {
              d: 1,
            })
          ) +
          note(
            live
              ? [live.cell, live.event?.kind, live.event?.peer].filter(Boolean).join(' → ')
              : 'Before first input'
          )
        : note('This case starts from the seed alone.')) +
      sampleTable(
        ['Cell', 'Seed', 'Action'],
        cells.flatMap((c) => c.seed.slice(0, 5).map((x) => [c.name, x.id, x.action.action]))
      ) +
      note('Input preview only. Checks and execution require the native simulator.');
  } catch {
    body = issue('The draft must contain a simulation case with cells, inputs and checks.');
  }
  data.splice(1, 0, { ...part('Case preview', body, 'play'), result: true });
  return data;
}
function storeContents(filter = '') {
  return (
    storeItems
      .filter((e) => queryText(tokens(e), filter))
      .map((e) => jump(e.n, e.name, e.icon, 'store-entry'))
      .join('') || note('No matching Store entries.')
  );
}
function makeParts() {
  const q = state(),
    n = current;
  if (n === 27 && !page) return queryParts();
  if (n === 33 && !page) return editorParts();
  if (n === 24) return contacts();
  if (n === 28) return karma();
  if (n === 30) return transfer();
  if (n === 32) return fiote();
  if (n === 44) return simulation();
  if (n === 45) return [part('Columns', board())];
  if ((n === 34 && !page) || n === 154)
    return [
      part(
        'Relations',
        sceneDiagram() +
          rail(
            button('record', 'Edit ' + selected().title, 'file-text', '', { i: recordIndex }),
            ...rangeRows(1, 5).map((i) => rowHtml(i))
          )
      ),
    ];
  if (n === 42 || n === 169) return [part('Period', calendar())];
  if (n === 6 && !page) return [part('Time', clockFace())];
  if (n === 140)
    return [
      part(
        'Store',
        field('store', 'Filter Sand store', q.store || '', 'search') +
          `<div class="store-list">${storeContents(q.store)}</div>`
      ),
    ];
  if (n === 171)
    return [
      part(
        'Scheduled time',
        sectionTitle('Scheduled time') +
          controls([1, 2, 3, 4, 5, 6, 7, 8], true) +
          issue() +
          (q.chosen ? note(q.chosen, 'calendar') : '')
      ),
    ];
  if (n === 168)
    return [
      part(
        'Colour',
        `<input type="color" aria-label="Pick a colour" data-key="native-0" data-index="0" value="${E(valueAt(0))}">` +
          controls(rangeRows(0), true)
      ),
    ];
  if (n === 162) return [part('Compact group tabs', rail(...rangeRows(0).map((i) => rowHtml(i))))];
  if (n === 167 || n === 173 || n === 150 || n === 161)
    return [
      part(
        'Commands',
        `<div class="menu-grid">${controls(rangeRows(n === 167 || n === 161 ? 1 : 0))}</div>`
      ),
    ];
  if (n === 153)
    return [
      part(
        'Label',
        `<div class="tooltip">${I('pencil')} Edit mode</div>` + bare('edit', 'pencil', 'Edit mode')
      ),
    ];
  if (n === 157 || n === 137)
    return [part('Controls', n === 137 ? jump(138, 'Show controls') : jump(158, 'Notifications'))];
  if (n === 138) return [part('Workspace', controls(rangeRows(1)))];
  if (n === 20) {
    return [
      part(
        'Sketch',
        controls(rangeRows(1, 10)) +
          `<svg class="sketch" aria-label="Drawing surface" viewBox="0 0 480 220">${(q.ink || []).map(strokeHtml).join('')}</svg>` +
          note('Draw directly on the surface. Undo removes one stroke.')
      ),
      part('Clipboard & export', controls(rangeRows(12))),
    ];
  }
  if (n === 14 && !page)
    return [
      part(
        'Todo focus',
        controls([1, 2]) +
          records
            .filter((r) => r.qty < 0)
            .map((r) => recordButton(r))
            .join('') +
          controls([11, 12, 5])
      ),
    ];
  if (n === 23 && !page) {
    const parts = genericParts();
    parts[0].body = titleSync() + controls([2, 3]) + parts[1].body;
    parts.splice(1, 1);
    return parts;
  }
  if (n === 29 && page)
    return [
      part(
        'New frequency',
        controls([7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18]) +
          issue() +
          rail(
            button('frequency', 'Create draft', 'plus', 'primary'),
            button('page', 'Cancel', '', '', { page: '' })
          )
      ),
    ];
  const small = smallSubjects();
  if (small) return [part(nowEntry().name, small)];
  const groups = genericParts();
  if (n === 29 && q.frequency) groups[0].body = note(q.frequency, 'repeat-2') + groups[0].body;
  const plot = drawing();
  if (plot) groups.push({ ...part(n === 110 ? 'Garden' : 'Preview', plot, 'scan'), result: true });
  if (n === 125 && q.preview)
    groups.at(-1).body +=
      '<div class="variant-state">' +
      status(q.preview + ' · ' + (q.adopted ? 'adopted locally' : 'previewed'), 'ok') +
      '</div>';
  if (nowEntry().run && !page && n !== 110) {
    const label = nowEntry().run[0],
      i = rows().findIndex((r) => r[1] === label);
    if (n > 50 && !plot) groups.push({ ...part('Native sample', evidence(), 'file-text'), result: true });
    if (i >= 0 && !groups.some((g) => g.body.includes('data-i="' + i + '"')))
      groups[0].body += rowHtml(i, true);
  }
  return groups;
}
const strokeHtml = (s) =>
  `<polyline fill="none" stroke="${s.color}" stroke-width="${s.size}" stroke-linecap="round" stroke-linejoin="round" points="${s.points}"/>`;
function evidence() {
  const [label, pairs] = nowEntry().run;
  const last = pairs.find((pair) => pair[1]?.length > 90) || pairs[0];
  const [name, full] = last;
  const value = full || name;
  let body = '';
  if (value.startsWith('{')) {
    try {
      const data = JSON.parse(value.slice(0, value.lastIndexOf('}') + 1));
      const records = Object.entries(data.result).filter(
        ([key, v]) => key !== 'summary' && typeof v === 'number'
      );
      body =
        intro(data.result.summary || data.title, data.validity) +
        sampleTable(['Property', 'Value'], records.slice(0, 5));
    } catch {}
  }
  if (!body) {
    const lines = value.split('\n').filter(Boolean);
    body =
      sectionTitle(full ? name : 'Observation') +
      lines
        .slice(0, 3)
        .map((s) => note(s.slice(0, 230) + (s.length > 230 ? '…' : '')))
        .join('');
  }
  return `<div class="evidence">${status('Recorded in Lince')}${body}
 ${button('evidence', 'Inspect full sample', 'file-text', 'quiet')}
 ${note('Captured after “' + label + '” with the initial inputs.')} </div>`;
}
function titleSync() {
  return (
    intro(
      'File sync',
      state().sync ? 'Enabled in this draft only.' : 'Choose the folders to mirror on this Cell.',
      status(state().sync ? 'Draft' : 'Stopped')
    ) + (state().folders || []).map((name) => note(name, 'folder')).join('')
  );
}

// Each arrangement is made from the same sections. Compare mode keeps one copy of the data.
const isPanel = () => isEdit() || current === 166 || current >= 174;
const editHeading = () =>
  isEdit() ? editIds : [141, 174, 175, 176, 177, 178, 179, 180, 181, 182, 183, 184];
function pickerFor(ids, selected, title, key) {
  return `<label class="chooser">${E(title)}<select aria-label="${E(title)}" data-choose="${key}">${ids.map((n) => `<option value="${n}" ${n === selected ? 'selected' : ''}>${E(key === 'style' ? options[n][0] : n === 139 ? 'General' : item(n).name)}</option>`).join('')}</select></label>`;
}
function nativeReference() {
  const e = nowEntry(),
    src = activePage().ref || e.ref;
  const copy = activePage().ref
    ? 'Practice capture'
    : src
      ? 'Initial placement · practice capture'
      : 'Control layout · no capture';
  return `<div class="reference">
 ${intro(e.name, copy, button('all', 'Inspect', 'list'))}
 ${src ? `<button class="image-open" data-action="image"><img src="${src}" alt="${E(e.name)} in the Lince practice workspace"></button>` : actionPanel()}
 <small>${e.w} × ${e.h} &nbsp; · &nbsp; crates/${E(e.src)}</small></div>`;
}
function onPage() {
  const n = current;
  if (n === 6) return page || 'Clock face';
  return page || baseName[n] || '';
}
function frameHeader() {
  const e = nowEntry(),
    panel = isPanel(),
    q = state();
  const title =
    panel && current !== 166
      ? pickerFor(editHeading(), current, isEdit() ? 'Edit' : 'Settings', 'entry')
      : `<div class="object-name">${I(e.icon, 19)}<strong>${E(e.name)}</strong></div>`;
  return `<div class="handle" data-drag="true">
   ${title}<span class="spacer"></span>
   ${bare('all', 'list', 'Find a native control')}
   ${
     panel
       ? bare('done', 'x', 'Close edit mode')
       : bare(
           'pin',
           q.pin ? 'pin-off' : 'pin',
           q.pin ? 'Unpin from screen' : 'Pin to screen',
           {},
           q.pin ? 'active' : ''
         ) + bare('wide', wide ? 'minimize-2' : 'maximize-2', wide ? 'Restore size' : 'Expand')
   }
 </div>`;
}
const single = (content, cls = '') => `<section class="content ${cls}">${content}</section>`;
function arrange(parts, mode) {
  let idx = Math.min(section, parts.length - 1),
    chosen = parts[idx];
  const result = parts.find((x) => x.result);
  const menu = bare('sections', 'chevrons-up-down', 'All sections', {}, 'page-menu');
  const label = (p, i) =>
    button('section', p.title, p.icon || '', (idx === i ? 'active ' : '') + 'sect', { i }).replace(
      '<span>',
      `<small>${pad(i + 1)}</small><span>`
    );
  if (parts.length === 1) return single(chosen.body);
  if (mode === 'leaf') {
    const prev =
      idx > 0 ? button('section', parts[idx - 1].title, 'arrow-left', 'quiet', { i: idx - 1 }) : '';
    const next =
      idx < parts.length - 1
        ? button('section', parts[idx + 1].title, 'arrow-right', 'quiet', { i: idx + 1 })
        : '';
    return `<div class="folio"><div class="steps">${parts.map(label).join('')}${menu}</div>
    ${single(chosen.body)}
    <div class="leaf-turn">${prev}<span>${idx + 1} / ${parts.length}</span>${next}</div></div>`;
  }
  if (mode === 'vector') {
    return `<div class="inspector"><nav class="outline" aria-label="Tools">${parts.map(label).join('')}${menu}</nav><div class="inspect-body">
    ${single(chosen.body)}
    ${result && result !== chosen ? single(result.body, 'secondary') : ''}</div></div>`;
  }
  const group = (p, i) =>
    p.result
      ? ''
      : `<details data-section="${i}" ${(sessions().open?.[i] ?? (i === parts.findIndex((p) => !p.result) || (!result && i === 1))) ? 'open' : ''}>
 <summary>${I(p.icon || 'chevron-right', 15)}${E(p.title)}${I('chevron-down', 14)}</summary>${single(p.body)}</details>`;
  return `<div class="two-up ${result ? 'with-result' : ''}"><div>${parts.map(group).join('')}</div>
 ${result ? single(result.body, 'secondary') : ''}</div>`;
}
function toolbar() {
  const e = nowEntry();
  return `<header class="studio-top"><div class="tools">
 <a href="index.html" class="brand" title="Design directions" aria-label="All design directions">${mark}</a>
 <button type="button" data-action="picker" class="picker" title="Find a component (/)">${I('search')}<span>${E(e.name)}</span>${I('chevron-down', 14)}</button>
 ${bare('step', 'chevron-left', 'Previous component  [', { d: -1 }, 'skip') + bare('step', 'chevron-right', 'Next component  ]', { d: 1 }, 'skip')}</div>
 <nav class="styles" aria-label="Design direction">${directions.map((d) => button('style', options[d][0], options[d][1], d === style ? 'active' : '', { d }, options[d][0]).replace('type="button"', `type="button" aria-pressed="${d === style}"`)).join('')}</nav>
 <div class="tools end">${button('compare', 'Compare', 'columns-2', side ? 'active' : '', {}, 'Compare two directions') + bare('all', 'list', 'Native controls and sources') + bare('help', 'circle-help', 'Guide and shortcuts  ?') + bare('quiet', 'fullscreen', 'Hide study controls  F')}</div></header>`;
}
function dock() {
  const panel = isPanel();
  return `<div class="dock">${button('edit', panel ? 'Done editing' : 'Edit', panel ? 'check' : 'pencil', panel ? 'primary' : '', {}, panel ? 'Done editing' : 'Edit mode')}
 ${!side ? bare('focus', 'focus', 'Focus / Unfocus') + button('dimension', state().space ? '2D' : '3D', '', 'ic', {}, '2D / 3D') + bare('zoom', 'minus', 'Zoom out', { d: -1 }, 'zoomer') + button('resetZoom', Math.round(scale * 100) + '%', '', 'zoomer') + bare('zoom', 'plus', 'Zoom in', { d: 1 }, 'zoomer') : ''}
 ${bare('operate', 'terminal', 'Operation palette') + bare('notices', 'bell', 'Notifications')}</div>`;
}
function orbitTools() {
  return `<div class="orbit-tools" role="group" aria-label="3D camera">
 ${bare('orbit', 'arrow-left', 'Orbit left', { x: -6 })}
 ${bare('orbit', 'arrow-up', 'Orbit up', { y: -6 })}
 ${button('homeOrbit', 'Recenter', 'focus', '', {}, 'Recenter camera')}
 ${bare('orbit', 'arrow-down', 'Orbit down', { y: 6 })}
 ${bare('orbit', 'arrow-right', 'Orbit right', { x: 6 })}</div>`;
}
function workspace(mode, parts) {
  const e = nowEntry(),
    n = current,
    panel = isPanel() && mode !== 'original',
    large = parts.some((p) => p.result);
  const compact = [1, 2, 3, 6, 137, 153, 157, 167, 168, 169, 173].includes(n) && !page;
  const size =
    n === 45 ? 'board-size' : compact ? 'compact' : large ? 'large' : e.w >= 700 ? 'roomy' : 'standard';
  const notes = instructions[n] && !page ? note(instructions[n]) : '';
  const alternate = side
    ? `<div class="side-label">${
        mode === style
          ? options[mode][0]
          : pickerFor(
              directions.filter((d) => d !== style),
              mode,
              'Compare with',
              'style'
            )
      }</div>`
    : '';
  const regular = `<article class="window ${size} ${wide ? 'expanded' : ''} ${panel ? 'edit-panel' : ''}" style="--x:${panX}px;--y:${panY}px;--scale:${scale}">
 ${frameHeader()}${navigation(mode)}<div class="scroll" tabindex="0" aria-label="${E(e.name)} content">
 ${reportHtml()}${notes}${arrange(parts, mode)}</div></article>`;
  return `<section class="stage ${mode} ${state().space && mode !== 'original' ? 'spatial' : ''} ${state().pin ? 'pinned' : ''}" aria-label="${options[mode][0]} workspace">
 ${alternate}<div class="canvas" style="--yaw:${state().yaw ?? -16}deg;--pitch:${state().pitch ?? 7}deg">
 ${panel ? `<div class="backdrop-item">${I(item(previous).icon, 23)}<strong>${E(item(previous).name)}</strong>${previous <= 136 ? note(item(previous).desc) : ''}${jump(previous, 'Return', 'arrow-left')}</div>` : ''}
 ${mode === 'original' ? nativeReference() : regular}
 ${mode === 'original' ? '' : dock()}${state().space && mode !== 'original' ? orbitTools() : ''}${side ? '' : `<div class="signature">${state().space ? (state().pin ? 'Pinned to screen' : 'Drag the background to orbit') : E(e.group) + ' &nbsp; ' + String(n).padStart(3, '0') + ' / ' + entries.size} &nbsp; · &nbsp; Local sample</div>`}
 </div></section>`;
}
function measureMenus() {
  $$('.destinations,.steps,.outline').forEach((nav) => {
    const more = $('.page-menu', nav);
    if (!more) return;
    more.hidden = true;
    more.hidden = nav.scrollWidth <= nav.clientWidth;
  });
}
window.addEventListener('resize', measureMenus);
function paint(keep = false) {
  const holder = $('#study'),
    pos = keep ? $$('.scroll').map((s) => s.scrollTop) : [];
  const active = document.activeElement,
    restore = keep && holder.contains(active) && active.tagName === 'BUTTON' ? active.outerHTML : '';
  const parts = makeParts();
  document.title = nowEntry().name + ' · ' + options[style][0] + ' · Lince';
  holder.className = (side ? 'compare ' : '') + (quiet ? 'quiet-view' : '');
  holder.innerHTML =
    (quiet ? bare('quiet', 'panel-top', 'Show study controls  F', {}, 'restore') : toolbar()) +
    `<main>${workspace(style, parts)}${side ? workspace(side, parts) : ''}</main>`;
  $$('.scroll').forEach((s, i) => {
    s.scrollTop = pos[i] || 0;
  });
  if (restore)
    $$('button', holder)
      .find((el) => el.outerHTML === restore)
      ?.focus({ preventScroll: true });
  measureMenus();
  $$('.destinations .active, .steps .active, .outline .active').forEach((el) => {
    const nav = el.parentNode;
    if (nav.scrollWidth > nav.clientWidth)
      nav.scrollLeft = Math.max(0, el.offsetLeft - nav.clientWidth / 3);
  });
}
