// The URL remembers the selected example, filter and comparison pair.
// Older links to the original four still resolve to the full prototype.
(() => {
  const mount = document.getElementById('directory'),
    status = document.querySelector('.status');
  const order = Object.keys(catalogue);
  const storeKey = 'design-directions.bookmarks.v1';
  let favorites = [],
    saved = true;
  try {
    const list = JSON.parse(localStorage.getItem(storeKey) || '[]');
    if (Array.isArray(list)) favorites = order.filter((id) => list.includes(id));
  } catch {
    saved = false;
  }
  let view = 'kanban',
    filter = 'all',
    pair = [],
    timeout;
  const contexts = {
    desktop: 'Workspace',
    stock: 'Stock',
    world: 'Simulation',
    rule: 'Automation',
    transfer: 'Transfer',
    collection: 'Personal notes',
    edit: 'Edit space',
  };
  let context = 'desktop';
  const labels = { all: 'All', new: 'New', original: 'Original', favorites: 'Saved' };
  const groups = () => ({
    all: order,
    new: Object.keys(studies),
    original: Object.keys(originalStudies),
    favorites,
  });
  const valid = (id) => order.includes(id);
  const btn = (a, inner, cls = '', title = '', pressed = null) =>
    `<button data-cmd="${a}" class="${cls}" ${title ? 'title="' + title + '" aria-label="' + title + '"' : ''} ${pressed === null ? '' : 'aria-pressed="' + pressed + '"'}>${inner}</button>`;
  function read() {
    const hash = location.hash.slice(1);
    if (Object.hasOwn(originalStudies, hash.split('/')[0])) {
      location.replace(hash.split('/')[0] + '.html#' + hash);
      return;
    }
    const params = new URLSearchParams(hash);
    context = Object.hasOwn(contexts, params.get('space')) ? params.get('space') : 'desktop';
    view = examplesList.includes(params.get('view')) ? params.get('view') : 'kanban';
    filter = Object.hasOwn(labels, params.get('show')) ? params.get('show') : 'all';
    pair = (params.get('pair') || '').split(',').filter(valid);
    if (pair.length !== 2 || pair[0] === pair[1]) pair = [];
    draw();
    if (!pair.length && (hash === 'screens' || params.has('view')))
      mount.querySelector('#screens').scrollIntoView();
    if (!pair.length && (hash === 'desktops' || params.has('space')))
      mount.querySelector('#desktops').scrollIntoView();
  }
  function write(push = false) {
    const hash =
      '#view=' +
      view +
      (filter === 'all' ? '' : '&show=' + filter) +
      (pair.length ? '&pair=' + pair.join(',') : '');
    history[push ? 'pushState' : 'replaceState'](null, '', hash);
  }
  function report(text) {
    clearTimeout(timeout);
    status.textContent = text;
    status.classList.add('showing');
    timeout = setTimeout(() => status.classList.remove('showing'), 1900);
  }
  function bookmark(id) {
    const included = favorites.includes(id);
    favorites = included ? favorites.filter((x) => x !== id) : favorites.concat(id);
    try {
      localStorage.setItem(storeKey, JSON.stringify(favorites));
    } catch {
      saved = false;
    }
    report((included ? 'Removed ' : 'Saved ') + catalogue[id][0] + (saved ? '' : ' for this session'));
  }
  function tabs() {
    return `<nav class="examples" aria-label="Preview example">${examplesList.map((key) => btn('view:' + key, glyph(examples[key][1], 16) + examples[key][0], '', examples[key][0], view === key)).join('')}</nav>`;
  }
  function card(id, n) {
    const [name, icon, desc] = catalogue[id],
      fav = favorites.includes(id);
    const address = routes(id, view);
    const controls = pair.length
      ? `<div class="choose">${btn('prev:' + n, glyph('chevron-left'), '', 'Previous direction')}
      <select aria-label="Direction ${n + 1}" data-slot="${n}">${order.map((k) => `<option value="${k}" ${id === k ? 'selected' : ''}>${catalogue[k][0]}</option>`).join('')}</select>
      ${btn('next:' + n, glyph('chevron-right'), '', 'Next direction')}</div>`
      : '';
    return `<article>
     ${controls}
     <a class="shot" href="${address}" aria-label="Open ${name} · ${examples[view][0]}">
       <img width="1000" height="632" alt="${name} ${examples[view][0]}" src="previews/${id}-${view}.webp">
       <i>${glyph('arrow-up-right', 19)}</i>
     </a>
     <div class="caption">
       <div><a class="name" href="${address}">${glyph(icon, 17)}${name}${pair.length ? glyph('arrow-up-right', 15) : ''}</a>
       <p>${desc}</p></div>
       ${btn('save:' + id, glyph('bookmark', 18), 'save', (fav ? 'Unsave ' : 'Save ') + name, fav)}
     </div></article>`;
  }
  function components() {
    const layouts = [
      ['dusk', 'Nocturne', 'protein-castle', 'Protein Castle', 'Filter Records with the results in sight.'],
      ['leaf', 'Paper', 'organ-castle', 'Organ Castle', 'Pair an Organ one step at a time.'],
      ['vector', 'Vector', 'dimensioned-solid', 'Dimensioned solid', 'Edit a dimension beside the solid.'],
    ];
    return `<section id="components" aria-labelledby="components-title">
        <div class="heading">
          <div><h1 id="components-title">Lince components<sup>184</sup></h1>
          <p>19 Sands, 117 Castles and 48 built-in surfaces. Switch designs without losing your draft.</p></div>
          <a href="lince.html#browse" class="compare">${glyph('search', 16)} Browse all</a>
        </div>
        <div class="directions">
         ${layouts
           .map(
             ([id, name, slug, example, desc]) => `<a class="workspace" href="lince.html#${slug}/${id}">
          <span class="shot"><img src="previews/native-${id}.webp" alt="${example} in ${name}" width="1088" height="688">
          <i>${glyph('arrow-up-right', 19)}</i></span><span class="name">${name}</span>
          <span class="try">${desc}</span></a>`
           )
           .join('')}
        </div>
        <nav class="direct" aria-label="Open a Lince component">
         <a href="lince.html#simulation-castle/vector/four-organs">Four Organs</a>
         <a href="lince.html#record-castle/leaf">Record</a>
         <a href="lince.html#sync-castle/dusk">Sync</a>
         <a href="lince.html#fiote-castle/vector">Fiote</a>
         <a href="lince.html#karma-castle/leaf">Karma</a>
         <a href="lince.html#transfer-castle/dusk">Transfer</a>
         <a href="lince.html#item-controls/vector">Item controls</a>
         <a href="lince.html#edit-panel/dusk/base/original">Compare Edit with native ${glyph('columns-2', 15)}</a>
        </nav>
      </section>`;
  }
  // Each desktop opens the same set of sample records in a different 3D space.
  function desktops() {
    const spaces = [
      ['canopy', 'Canopy', 'sprout', 'Drag water from the tank to the truck to prepare a transfer.'],
      ['flux', 'Flux', 'workflow', 'Drag the amber limit on the tank to change a refill rule.'],
      ['keepsake', 'Keepsake', 'notebook-pen', 'Write on a journal page or turn the timer switch.'],
      ['lumen', 'Lumen', 'orbit', 'Select the planet and step through a simulation from its orbit.'],
    ];
    const target = context === 'desktop' ? '' : '#' + context;
    return `<section id="desktops" aria-labelledby="desktop-title">
      <div class="heading"><h1 id="desktop-title">3D desktops<sup>4</sup></h1>
        <label class="space-picker">Preview
          <select aria-label="Preview a desktop component" id="space-context">
            ${Object.entries(contexts)
              .map(
                ([key, name]) =>
                  `<option value="${key}" ${key === context ? 'selected' : ''}>${name}</option>`
              )
              .join('')}
          </select>
        </label>
        <a href="#screens" class="jump">Screen studies · 16 ${glyph('arrow-down', 16)}</a></div>
      <div class="spaces">${spaces
        .map(
          ([id, name, icon, desc]) => `
        <a href="${id}.html${target}" class="workspace">
          <span class="shot"><img src="previews/${id}-${context}.webp" width="1088" height="688" alt="${contexts[context]}">
            <i>${glyph('arrow-up-right', 19)}</i></span>
          <span class="name">${glyph(icon, 18)}${name}</span>
          <span class="try">${desc}</span>
        </a>`
        )
        .join('')}
      </div>
      <div class="setup">One garden, four workspaces. Drag to orbit, scroll to zoom, or press ? for controls. Changes reset when you leave.</div>
    </section>`;
  }
  function draw() {
    const focus = document.activeElement?.dataset;
    const items = pair.length ? pair : groups()[filter];
    document.title =
      (pair.length ? pair.map((id) => catalogue[id][0]).join(' + ') : 'Design directions') + ' · Lince';
    mount.innerHTML = `<header><div class="wrap">
     <a href="index.html" class="wordmark">${mark} Lince</a><span class="crumb"> / &nbsp; Design</span>
     ${pair.length ? '' : '<a href="#desktops" class="desk-link">3D desktops</a>'}
     <a class="original-link" href="compare.html#eclipse/${view}/compare">Original gallery ${glyph('arrow-up-right', 15)}</a>
     ${btn('compare', pair.length ? glyph('layout-grid') + 'Index' : glyph('columns-2', 16) + 'Compare screens', 'compare')}
    </div></header>
    <main class="wrap">
     ${pair.length ? '' : components() + desktops()}
     <div class="heading" id="screens"><h1>${pair.length ? 'Side by side' : 'Screen studies'}${pair.length ? '' : '<sup>16</sup>'}</h1>
       ${tabs()}</div>
     ${
       pair.length
         ? ''
         : `<nav class="filter" aria-label="Collection">${Object.entries(labels)
             .map(([key, label]) =>
               btn(
                 'filter:' + key,
                 label + ' <span>' + groups()[key].length + '</span>',
                 '',
                 '',
                 filter === key
               )
             )
             .join('')}</nav>`
     }
     <div class="wall ${pair.length ? 'pair' : ''}">${items.map(card).join('')}</div>
     ${items.length ? '' : `<div class="empty">${glyph('bookmark', 24)}<h2>Save a direction to see it here.</h2>${btn('filter:all', 'Browse all 16', 'compare')}</div>`}
     <footer><span>${pair.length ? 'Choose a different direction above either preview.' : 'The first twelve screen studies have four examples each. The original four have twelve.'}</span>
     <span>Open a preview to try it.</span></footer>
    </main>`;
    if (focus?.cmd) mount.querySelector('[data-cmd="' + focus.cmd + '"]')?.focus({ preventScroll: true });
    if (focus?.slot)
      mount.querySelector('[data-slot="' + focus.slot + '"]')?.focus({ preventScroll: true });
  }
  function setSide(slot, id) {
    if (pair[1 - slot] === id) pair.reverse();
    else pair[slot] = id;
  }
  function swap(slot, d) {
    let i = order.indexOf(pair[slot]);
    do i = (i + order.length + d) % order.length;
    while (order[i] === pair[1 - slot]);
    setSide(slot, order[i]);
  }
  mount.addEventListener('click', (e) => {
    const button = e.target.closest('button');
    if (!button) return;
    const [a, id] = button.dataset.cmd.split(':');
    switch (a) {
      case 'compare':
        pair = pair.length ? [] : [...new Set([...favorites, ...groups()[filter], ...order])].slice(0, 2);
        window.scrollTo(0, 0);
        break;
      case 'view':
        view = id;
        break;
      case 'save':
        bookmark(id);
        break;
      case 'filter':
        filter = id;
        break;
      case 'prev':
      case 'next':
        swap(Number(id), a === 'next' ? 1 : -1);
        break;
    }
    write(a === 'compare');
    draw();
    if (a === 'compare' && !pair.length) mount.querySelector('#screens').scrollIntoView();
  });
  mount.addEventListener('change', (e) => {
    if (e.target.id === 'space-context') {
      context = e.target.value;
      history.replaceState(null, '', '#space=' + context);
      mount.querySelector('#desktops').outerHTML = desktops();
      mount.querySelector('#space-context').focus({ preventScroll: true });
    }
    if (e.target.dataset.slot != null) {
      setSide(Number(e.target.dataset.slot), e.target.value);
      write();
      draw();
    }
  });
  window.addEventListener('hashchange', read);
  document.addEventListener('keydown', (e) => {
    if (e.target.matches('select,input') || e.ctrlKey || e.altKey || e.metaKey) return;
    if (e.key === 'Escape' && pair.length) pair = [];
    else if (/^[1-4]$/.test(e.key)) view = examplesList[Number(e.key) - 1];
    else return;
    write();
    draw();
    if (!pair.length) mount.querySelector('#screens').scrollIntoView();
  });
  read();
})();
