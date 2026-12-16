// In-memory sample only. Simulation owns its copy; agreements never deduct stock.
const Records = (() => {
  const state = {
    water: 320,
    threshold: 160,
    enabled: false,
    alert: false,
    amount: 60,
    stage: 0,
    recipient: 'Lia Costa',
    items: {},
    notes: [
      {
        name: 'Basil',
        body: 'The north bed dries first. Check it before watering.',
        tag: 'Plants',
        star: true,
      },
      {
        name: 'First shoots',
        body: 'The first green shoots appeared after two days of rain. The basil leans toward the morning sun.',
        tag: 'Journal',
      },
      {
        name: 'Roof plan',
        body: 'Six growing beds under glass. The rain tank holds 500 litres.',
        tag: 'Places',
      },
    ],
  };
  const meta = {
    stock: ['Rain tank', 'Stock', 'waves'],
    world: ['Roof garden', 'World simulation', 'sprout'],
    rule: ['Refill reminder', 'Automation · Karma', 'workflow'],
    transfer: ['Water for Lia', 'Transfer', 'arrow-right-left'],
    collection: ['Field notes', 'Personal collection', 'book-open'],
  };
  const log = ['Tank opened with 320 L'];
  const preview = { day: 0, usage: 40, rain: 0, start: null, playing: false };
  const projected = () => {
    const base = preview.start || state;
    const water = Math.max(0, Math.min(500, base.water + preview.day * (preview.rain - preview.usage)));
    return { ...base, water, day: preview.day, fired: base.enabled && water < base.threshold };
  };
  const stages = ['Draft', 'Proposed', 'Agreed', 'Delivered'];
  const actual = () => ({ ...state, day: 0 });
  function caption(id) {
    const s = state;
    if (id === 'stock') return s.water + ' L';
    if (id === 'world') return preview.start ? 'Day ' + preview.day : 'Simulate';
    if (id === 'transfer') return s.stage === 0 ? s.amount + ' L' : stages[s.stage];
    if (id === 'rule') return !s.enabled ? 'Paused' : s.alert ? 'Refill' : 'Armed';
    if (id === 'collection') return s.notes.length + ' entries';
    return s.items[id]?.type === 'count' ? String(s.items[id].quantity) : '';
  }
  function syncReminder() {
    const trigger = state.enabled && state.water < state.threshold;
    if (trigger && !state.alert) {
      state.notes.unshift({
        name: 'Refill the tank',
        body: 'The tank reached ' + state.water + ' L, below your ' + state.threshold + ' L threshold.',
        tag: 'Karma',
        star: true,
      });
      log.unshift('Karma added a refill reminder');
    }
    state.alert = trigger;
  }
  let last;
  function commit(message, change) {
    last = { state: structuredClone(state), log: [...log] };
    change();
    log.unshift(message);
    syncReminder();
  }
  function undo() {
    if (!last) return false;
    Object.assign(state, last.state);
    log.splice(0, log.length, ...last.log);
    last = null;
    return true;
  }
  function register(id, name, type, text) {
    state.items[id] = { type, quantity: 0, text };
    meta[id] = [
      name,
      type === 'count' ? 'Quantity Sand' : 'Note Sand',
      type === 'count' ? 'list-plus' : 'file-text',
    ];
    last = null;
  }
  function resetPreview() {
    Object.assign(preview, { start: null, playing: false, day: 0 });
  }
  function step(day) {
    if (!preview.start) preview.start = actual();
    preview.day = Math.max(0, Math.min(7, day));
    if (preview.day === 7) preview.playing = false;
  }
  return {
    state,
    meta,
    caption,
    actual,
    commit,
    log,
    undo,
    register,
    stages,
    preview,
    projected,
    resetPreview,
    step,
  };
})();
