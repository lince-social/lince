// Shared names and routes for the directory and the small interactive studies.
const studies = {
  halo: ['Halo', 'orbit', 'Navigate the stages of a project by orbit.'],
  forma: ['Forma', 'grid-2x2', 'Scan four stages in a bold typographic grid.'],
  meadow: ['Meadow', 'flower-2', 'Plan with soft colors and illustrated stages.'],
  still: ['Still', 'aperture', 'Review work on a photographer’s light table.'],
  tide: ['Tide', 'waves', 'Turn through one card at a time by the sea.'],
  carbon: ['Carbon', 'square-terminal', 'Run the board from the keyboard.'],
  thread: ['Thread', 'network', 'Follow connections on a zoomable canvas.'],
  ember: ['Ember', 'sun', 'Expand a chapter in a panoramic landscape.'],
  ledger: ['Ledger', 'notebook-tabs', 'Change assignments in a working register.'],
  kite: ['Kite', 'shapes', 'Move paper notes across a studio wall.'],
  moss: ['Moss', 'compass', 'Scan a field map in four quadrants.'],
  veil: ['Veil', 'layers-2', 'Switch between stacks with one thumb.'],
};
const originalStudies = {
  eclipse: ['Eclipse', 'eclipse', 'A dark workspace with a floating dock.'],
  folio: ['Folio', 'book-open', 'A paper notebook with inline editing.'],
  relay: ['Relay', 'radio', 'Keep a live inspector beside the work.'],
  drift: ['Drift', 'waves', 'Pull up tools over a mountain horizon.'],
};
const catalogue = { ...studies, ...originalStudies };
const examples = {
  kanban: ['Kanban', 'kanban'],
  record: ['Record Sand', 'file-text'],
  popover: ['Popover', 'mouse-pointer-2'],
  time: ['Time Castle', 'clock-3'],
};
const examplesList = Object.keys(examples);
const routes = (id, view) => id + '.html#' + (id in originalStudies ? id + '/' : '') + view;
const mark = `<svg width="26" height="26" aria-hidden="true" viewBox="0 0 1105 1105" fill="none" stroke="currentColor" stroke-width="33" stroke-linecap="round" stroke-linejoin="round">${lynx}</svg>`;
const glyph = (name, size = 17) =>
  `<svg aria-hidden="true" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">${glyphs[name] || ''}</svg>`;
const htmlSafe = (text) =>
  String(text).replace(
    /[&<>"']/g,
    (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]
  );
