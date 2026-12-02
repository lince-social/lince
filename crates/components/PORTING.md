# Building a component on the content core

How to port one of the product's components to the interface core. The design is `05ah`
(moving a component, seven steps), `05e` (components as rows), `05f` (data) and `05y` (the
Protein Area). The Todo (`src/todo.rs`) is the worked example throughout; the Record card, the
Protein Area and the Kanban (`src/card.rs`, `src/protein.rs`, `src/kanban.rs`) show the rest.

A component lives in its own crate (`crates/components`, `crates/boards`, ...) and depends on
`lince-content` only (`05x`): never on `lince-stage`, `lince-wire`, a GPU binding or a backend
crate. Everything you need is `lince_content::world::World`'s API and the plain types in
`lince_content::vocab`. Tests may use `lince-stage` and `lince-wire` as dev-dependencies.

## 1. The five lists, and where each goes

`05ah` step 2 describes a component by five lists. Each maps onto one part of the API.

| List (`05ah`) | What it is in code | Todo |
| --- | --- | --- |
| **Its data** | `w.open_query(item, sub, query, SubDemand { live, window, fields, keys_only })` in the builder; then `w.sub_keys(sub)` (tracked) for membership and `w.cell(record, field)` (tracked) for values. Field ids by name: `w.schema.id("quantity")` | the focus queue or a named Protein; `head`, `slug`, `body`, `quantity` |
| **Its view state** | signals and plain state *outside the item's rows*, in a store outside every item's scope, per item (see §5) | the Protein name, `show_ids`, the selection, the status, remembered completions, the unsent "New task" |
| **Its rows** | the builder: `w.node`, `w.owner_node`, `w.label`, `w.bound_label`, `w.field`, `w.list`, or a compiled template (§2) | frame, Protein field, buttons, status, the task list and its row builder |
| **Its handlers** | `w.on_click(node, Action::Fn(..))`, `Handlers::key`, a field's `on_submit`, receipts through the store | j/k/Space/Enter on the list; "Done"; "Undo completion"; "Add task" |
| **Its bindings to the outside** | named events (`w.emit` / `w.listen`, §6), Area rules (§7), requests to the backend through the store, named operations for the tutorial (`w.operation_allowed`, `w.report_operation`) | it reports "complete a task" and "undo a task", which the tutorial may forbid |

A component is a function `fn(Def) -> Builder`: the builder runs inside the item's scope when the
views first ask for the item at a readable size (Live demand), and everything it creates is
disposed when the item is released. The Todo:

```rust
pub fn todo(def: TodoDef) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        let sub = def.sub;
        // Field ids come from the Program's catalogue, never from constants.
        let (q, head) = (w.schema.id("quantity"), w.schema.id("head"));
        // The query belongs to the item: paused while it has no rows, ended when it is closed.
        let fields: Vec<_> = ["head", "slug", "body", "quantity"].iter().filter_map(|f| w.schema.id(f)).collect();
        w.open_query(item, sub, FOCUS_QUEUE.into(), SubDemand { live: true, window: 0..u32::MAX, fields: fields.into(), keys_only: false });
        // Derived values: memos re-run only when what they read changes.
        let open = w.memo(move |w| /* sub_keys(sub), minus the rows whose quantity cell is 0 */);
        let col = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(10.0).gap(6.0), visual);
        let title = w.label(col, LayoutStyle::default(), text(15.0, INK), "Todo focus");
        w.semantics(title, Semantics { role: Role::Label, ..Default::default() });
        // ... buttons with w.on_click, the status as a bound_label, the list (§3)
    })
}
```

## 2. Rows and templates

- **Rows**: `w.node(parent, kind, LayoutStyle, Visual)`; `w.owner_node(..)` for a row with its
  own chunk and transform node (list rows, anything that moves or changes alone); `w.label`
  (fixed text, shaped once per distinct word); `w.bound_label(parent, l, style, |w| text)` (an
  effect keeps it current); `w.field(parent, l, v, style, FieldBinding, multiline)` (an editor;
  `FieldBinding::Cell { record, field }` edits a Record field through its text session). A
  multi-line field is as tall as its text: put it in a scroll container (`NodeKind::Scroll`, a
  fixed or filled height, `.scroll_y()`) to bound it. It keeps its text as paragraphs (C-131): a
  key lays out and draws the paragraph it is in, only the paragraphs near what the container
  shows exist as rows, and the caret is brought into view when input moves it — a long text
  costs what is seen of it. Raise `max_chars` (4,096 by default) for a long text.
- **Layout**: `LayoutStyle` (`dir`, `size: [Sizing; 2]` with `Fixed`, `Fit`, `Fill(weight)`,
  `min`, `max`, `padding`, `gap`, `align`, `overflow`: `Visible`, `Clip`, `Scroll`). Layout
  never reads position, camera or scroll offset. The item root is `Fill` on both axes; a
  builder that wants its item as tall as its content says
  `w.set_layout(root, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit))`, and the item
  then reports its natural height and the Stage resizes the placement (a Protein Area's cards
  do, C-43).
- **Scrolling**: a `NodeKind::Scroll` or `List` node gets the wheel's region by itself (C-41:
  it catches the wheel only, so presses reach the controls inside); there is nothing to add.
- **Semantics**: give every control a role and a name (`w.semantics(node, Semantics { role,
  name, .. })`, X3). The test protocol finds controls by them. A status line or a toast also
  says `live: Some(Live::Polite)`, so its changes are announced.
- **Coloured text** (syntax, a link, search matches): `w.bound_rich_label(parent, l, style, |w|
  (text, Some(spans)))`, spans being byte ranges with colours (`text::Spans`), or
  `w.set_rich_text(node, text, spans)`; a change of colours alone paints again, nothing is
  shaped.
- **Code and other monospace text**: `w.code_view(parent, l, v, CodeDef { count, style, tab,
  on_press }, line)` shows a text of `count` lines that `line(w, i)` reads (a rope's line and
  its colour spans): only the lines in view exist. After an edit,
  `w.code_edit(view, first, removed, inserted, count)` (a keystroke inside a line reads one
  line); `w.code_set_marks(view, CodeMarks { caret, anchor })` in (line, column);
  `w.code_columns(view, first, cols)` for a long line; `w.code_reveal(view, line)`. Columns and
  bytes: `text::mono_col`, `text::mono_byte`. Give the view focus, `.key_mods`/`.key` and
  `.text` handlers (below) to edit through it. The code editor (`src/editor.rs`) is the worked
  example: `editor(doc, face, size)` over a `Doc`, or `Kind::Editor(EditorDef { doc: key, .. })`
  through `Components`, documents shared by key.
- **A terminal**: `w.terminal(parent, l, v, shared, style)` shows a `term::TermShared` screen. An
  emulator thread parses into a `term::Grid` of its own (cells, `scroll_up`, the cursor), holding
  no lock, and calls `shared.publish(&mut grid)` after a piece when `shared.taken()`, and before it
  waits for more output; Content takes the rows that changed once per frame while a view shows
  it at Live, and draws each row straight from its cells. `shared.write(|grid| ..)` writes the
  shared screen directly, for tests. The terminal component (`src/terminal.rs`: a VT/xterm emulator per
  `Session`, keys back as bytes) is the worked example.
- **A value control** (a slider, the colour picker's square): `.value = Some((ValueSpec { axes,
  steps, thumb: Some(thumb_owner_node) }, Rc::new(|w, node, fraction, phase| ..)))` in its
  handlers. The Stage drags it and moves the thumb in the same frame; your handler gets the
  fractions (`Begin`, `Move`, `End`) and sets the value, and the thumb follows it from layout.
- **Work off the Content thread** (a lexer, a search, a decode): `w.job(move || work(snapshot),
  |w, result| ..)` runs the first part on a worker and the second on the Content thread in a
  later turn; `w.cancel_job(id)`. Give the work a snapshot (a rope's clone is cheap), never the
  World. Keep at most one job in flight per thing and fold what piled up into the next.
- **Pictures**: `let key = w.image_from_bytes(bytes);` then `w.image(parent, l, v, key,
  ImageFit::Contain | Fill)`; give it `Semantics { role: Role::Image, name: Some(alt) }`. It is
  decoded at the size it is shown, sharper when shown larger, and its texture goes when nothing
  shows it. A picture a Record names (a stored file, a blob, a URL): `w.image_source(parent, l,
  v, source, max_bytes, fit)`; one fetch per source for every node showing it, a placeholder until
  the bytes land, and the bytes let go (a fetch on its way cancelled) when nothing shows it.
- **Templates** (a card, a row repeated many times): `let mut t = w.template("name");` then
  `t.node`, `t.label`, `t.field_text` / `t.field_text_or` (a Record field, with a local value),
  `t.done_box` (a colour rule), `t.edit` (an editable field), `t.kind_node` (a scroll container),
  `t.on_click(k, action, name)`; `let tpl = t.compile();` once per definition, then
  `w.instantiate(tpl, parent, record)` per instance. Slot bindings are function pointers: no
  allocation per binding. A recycled instance is rebound with `w.rebind_instance(id, record)`.

## 3. Lists

`w.list(parent, l, v, ListDef { count, row_h, estimate }, row_builder)` makes a virtual list:
only the rows near the viewport exist. `estimate: None` gives uniform rows (arithmetic); an
estimate function gives measured rows with anchoring. The row builder gets the row's `index`
as a signal: read it in your bindings, and a pooled row is rebound by setting it (its rows get a
new binding generation, so a press aimed at the old content does nothing). Change the length
with `w.set_list_count(list, n)`; ask the Stage to show a row with `w.list_scroll_to(list, i)`;
keep a log at its end with `w.scroll_stick_end(list, true)` (a plain `NodeKind::Scroll` node
too, a stack of notices). A measured list estimates rows it has not measured, and rows added
later, at its `row_h` or at what `w.set_list_estimate(list, f)` gives. The scroll offset is the
Stage's: never set it, never read it to draw.

## 4. The Record store and receipts

- Read with `w.cell(record, field)` inside computations (tracked: the cell names its readers)
  and `w.store.peek(record, field)` outside them. What you show is always the cell's value
  (C1): never copy Record data into your state.
- Write a scalar with `w.mutate(record, field, value)`: shown at once through an overlay, sent
  to the backend, confirmed or reverted by its receipt. Create and delete Records with
  `w.create_record(values)` and `w.delete_record(record)`. Text goes through fields bound to
  cells; operations leave in the turn they are made.
- Show save state with `w.save_status_tracked(record, field).label()`: "Saving locally…",
  "Saved locally · syncing…", "Saved", or the error. Where any mutation stands is
  `w.receipt(id)`, tracked: `Pending`, `Journaled`, `Accepted { created, warnings }` (the
  Record a creation or an action made) or `Refused(reason)`. To act once when it is saved or
  refused, `w.on_receipt(id, |w, result| ..)` (the Todo clears "New task" only if it still
  holds what was sent).
- What is not a field write (an assertion, a thread message, an ontology change) is
  `w.action(record, json)`: an engine action as JSON, answered like a mutation. The bytes of a
  resource a Record names: `w.fetch(source, max_bytes)`, then `w.fetched(id)` (tracked), and
  `w.cancel_fetch(id)` when it is no longer wanted.
- A query is opened with `w.open_query(item, sub, query, demand)`: it belongs to the item, is
  paused while the item is released, resumed when the builder opens it again, and ended by
  `w.remove_item(item)`. Opening it with another query issues it again ("Use Protein");
  `w.subscribe` issues one from nothing (an empty result until the snapshot, "Refresh"). A
  query whose rows other items show (an Area's cards) is opened with `w.hold_query`: live while
  the item exists, built or not.
- Membership: `w.sub_keys(sub)` (tracked), `w.take_ops(sub)` (insert, remove, move), and
  `w.store.subs[&sub]` for `records` (row key → Record) and `groups` (from the backend).
- Messages for a status line (receipt errors and warnings) are in `w.store.messages`.

## 5. Handlers, focus and view state

- `w.on_click(node, Action::Fn(Rc::new(|w, node| ..)))` or a registered action
  (`w.register_action(..)`, `Action::Id(id, args)`) for templates. A press acts only on the
  control the user saw; that check is Content's, not yours.
- Keys: `w.rows.handlers.entry(node).or_default().key = Some(Rc::new(|w, node, keysym, repeat|
  .. -> bool))` on a focusable node; return `true` when you used the key. Fields handle their
  own editing keys; for Enter, set `on_submit` in `w.fields.get_mut(&field_node)` (it runs once:
  not on key repeat, not while an input method composes). A computation that follows what is
  typed (a completion list, a live search) reads `w.field_value(field)`: text and caret,
  tracked. The wheel over a node that wants it (a calendar's months): `.wheel = Some(Rc::new(|w,
  node, steps| ..))` in its handlers. Typed text to a node that is not a field (a code view):
  `.text = Some(Rc::new(|w, node, text| .. -> bool))`, what the keymap and the input method made
  (never with Ctrl, never a control character), pasted text and input-method commits. A press
  with its point in the node's box: `.press = Some(Rc::new(|w, node, point, clicks, mods| ..))`.
  The clipboard: `w.copy_text(text)`; `w.paste(item)` asks for its text, which comes to the
  focused node's text handler. `vocab::Mods` names the modifiers.
- Focus: `w.set_focus(Some(node))`; Tab order is tree order of focusable nodes. A node in
  another item hands the keyboard focus over (a notification opening its thread): the Stage's
  focus follows with the next transaction, and keys go there. A focus the keyboard moved (Tab,
  arrows, a key handler) shows the focus ring; a press does not. `w.focus_tracked()` re-runs a
  computation on every focus change (a dropdown closing when the focus leaves it). Keys with
  modifiers (Shift+Tab inside a dialog) reach `.key_mods` before `.key`.
- Commands and the shell: `w.on_command(id, Rc::new(|w, item, seq| ..))` runs in input order,
  so what it builds (a palette) gets the keys typed right after; `w.on_shell(Rc::new(|w, ev|
  ..))` hears `ShellEvent::{PopupDismissed, Tooltip, Mode, DeleteRequest, CanvasZoom}`
  (`CanvasZoom { workspace, zoom }`: the zoom of the canvas a workspace shows);
  `.tooltip = Some(text)` in a node's handlers gives it a tooltip (`.tooltip_anchored = true`: it
  never times out). The shell event comes at once with the text; the tooltip element answers
  with `w.show_tooltip(tip, control, size, anchored)`, and the Stage places and hides it.
  `w.tooltip_setting()` (tracked) says whether ordinary controls show their help through info
  marks. Both registrations go with the scope that makes them. `w.camera(item, CameraOp::..)`
  moves the camera of the canvas the element is on (recentre, zoom, reset, bring the elements
  here).
- An element that must be live whenever it shows (a toolbar shown by a reveal):
  `w.set_immediate(item, true)`, so it is built as soon as a view asks for it, without the dwell
  that keeps cards sweeping through a moving view from being built. Elements Content declares,
  pins, covers, fills or opens as popups are already.
- Controls that are not text say so: `Role::{Slider, ComboBox, Dialog, TabList, Tab, Image}`
  with `Semantics { value, range, expanded, selected, modal, .. }`; `Wait::Value` reads
  `value`. The colour picker's square and strip are `w.set_paint(node, Paint::PickerHsv { hue })`
  and `Paint::PickerHue`.
- **View state survives the item being released and rebuilt**: keep it in signals created in a
  scope outside every item's rows, keyed by what it belongs to: a Record (`card::ViewStore`) or
  the item (`lince_content::view_state::PerItem<T>`: `store.get_or_make(w, item, |w| ..)` in the
  builder makes it once, under the item's kept scope, and it goes when the item is removed).
  Effects that must run whether or not the item has rows (an Area's data binding) are made the
  same way, once. The builder finds or creates its state there; field text is kept on release with `w.on_cleanup`
  (registered after the fields, it runs before they go). The Program reads what to save with
  `Components::settings` and gives it back as the component's `Def`. Never put view state in rows: rows
  are disposed.
- A list row bound by index shows another Record when the result changes: call
  `w.rebind(row)` when its Record changes, so a press aimed at what it showed does nothing.
- Writes inside an effect are applied in the next turn; a handler reads its own writes at once.
  An effect owns what it creates while running and disposes it before re-running, so building
  rows inside an effect is the way to show or hide a part (`card.rs`, property slots).

## 6. Events between components

Named events are how components drive each other, built-in or made by users: a user's
composition (`src/composition.rs`, `Kind::Composition`) listens and emits with the same names. A
component that emits a payload others may hear sends plain values (`Arc<str>` text, a `u64` Record,
a number): compositions read those.

`let name = w.rt().event_name("record-selected"); w.emit(scope, name, Rc::new(payload));` and
`w.listen(name, |w, msg| ..)` in the listener's scope. An event reaches every listener of its
name in the emitter's boundary (`w.set_boundary(scope, Some(Boundary::Names(..)))`), queued,
never nested, cut after 16 hops and 4,096 events per flush. Listeners go with their scope.

## 7. Areas, placements and `content::vocab`

- A data-bound view places one card per result row: `w.spawn(owner, rows, mode, builder)` with
  `vocab`'s `SpawnRow { key, record, order, group, size, title, colour }`; later
  `w.despawn(owner, keys)`, `w.reorder(owner, moves)`; `w.arrange(owner, Arrangement::grid(..)
  | Groups { .. } | Graph(..))`. The Stage owns positions and computes targets; Content never
  sends a position. Spawned items are built by `builder` when Live; `w.item_of_row(owner, key)`
  finds an item; `w.placed_signal()` re-runs a computation when the Stage answers.
- Arrows: `w.set_edges(owner, &[(item_a, item_b)], colour)`.
- Areas inside an item: `w.areas(owner, defs)`; once named (`AreaOf`),
  `w.set_area_rules(owner, key, Some(AreaRules { entry, leaving, enabled, filter }))` sends the
  rules (Kanban columns) or a match-only filter to Dynamics.
- Where the item takes input: set `body` in `w.items.get_mut(&item)` to `BodyHit::Whole` (the
  default: a press anywhere hits it), `Band(px)` (only the outline, as a Protein Area), or
  `None`. An item is transparent wherever it has no region (C-42).

## 8. Testing

- **Headless, no GPU, no threads**: `lince_content::harness::headless_content(fonts)` and
  `StageDouble::new(content, block, [w, h])`. Then `place(item, pos, size, Lod::Live)`,
  `pump()` (runs Content to rest, applies transactions, flips a frame), `attach()` (the
  accessibility tree with its name index), and the protocol: `find(role, name)`,
  `click(role, name)` (through the hit test, with binding generations), `text(s)` (the
  input-method commit path), `press(keysym)`, `type_keys(s)`, `ime(ev)`, `wheel(pos, dy)`,
  `wait(Wait::Visible | Absent | Value | Focused, turns)`, and `readable(node)` (the `05am` §4
  definition on published prims). Feed data with `d.c.bus.push_back(Envelope { .. })` after the
  component has subscribed. `d.zoom`, `d.owned`, `d.arrangement`, `d.edges_of`, `d.rules_sent` show
  placements and Dynamics commands.
- **The real Stage, no GPU**: `lince_stage::harness::spawn_null(..)` with `Content::run(ends,
  Some(BusEnds { rx, req, acked, access, access_actions }))` on its own thread, data through
  `bus::bus_ring`, input through `StageCtl::{KeyEvent, Ime, Resize, Pointer}`, and what the Stage
  holds through `StageCtl::ItemBox { item, reply }` (a placement's centre and size) and
  `StageCtl::HitProbe { item, reply }` (hit maps, focus, the newest input-method state). A press
  focuses the item it hits, so `HitProbe`'s `focus_item` shows where a press landed. The `Rig`
  in `components/tests/null_stage.rs` wraps all of it in a few lines per test; see also
  `content/tests/null_stage.rs`.
- **Which to use**: the real Stage for input routing, the wheel and Grid or Groups placements;
  the double for Graph arrangements and Areas inside items, until the Stage builds them, and
  for anything that inspects Content's rows directly (the real loop keeps them on its thread).
- Run cargo only through the shared guard, inside the dev shell (07-workstreams §4):
  `nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-<ws> CARGO_BUILD_JOBS=2
  .agents/reports/interface-architecture/tools/cargo-guarded.sh <ws> test -p <crate>`.

## 9. Parity, counters, measurement

- **Step 1, the parity list**: collect every capability from the product's code, tests,
  Laboratory rules and handbook text, as numbered lines (the Todo has 35). Behaviour is designed
  fresh; a line where the component differs is marked "changed" with its default (the Todo's
  continuous list, edits shown at once).
- **Step 5, the parity run**: every line becomes a protocol test against the new component; a line
  that differs without a decision is settled before the component ships.
- **Step 6, measure**: Content time per event (`StageDouble::content_ns` around each input, or
  `Content::records`), computations per field change (`w.rt.stats.runs_last_flush`, assert an
  upper bound in a test), no frames while idle (the real-Stage test), and the daily scene.
  Measure under the lock; report median and spread of three runs with the conditions.

## 10. What a component may not do (`05ah`)

| It cannot | Because, in this API |
| --- | --- |
| run every frame | there is no frame callback; it reacts to input and to values that changed |
| know where it is on the canvas | positions are the Stage's; layout never reads them |
| keep its own copy of a Record | it reads cells; `w.cell` is the only way to show data |
| call the backend and wait | it can only request (`mutate`, `subscribe`, `create_record`) |
| hold a query, listener or resource after it is gone | listeners and rows belong to its scope; a query opened with `open_query` pauses with the item and ends when it is closed |
| draw into a texture of its own | it builds rows; Content encodes primitives |

## 11. Installing a component for the Program

A crate exposes `fn component(def: Def) -> Builder` (and a `Def` the Program saves with the
workspace). The Program creates the item with `w.add_item(item, title, builder)`, sets
`record` in `w.items.get_mut(&item)` for an item that shows one Record, and gives the Stage
its placement (in either order: a `Configure` or `Demand` that arrives first is kept, C-44).
It closes an item with `Components::close` (or `w.remove_item` for a kind with no kept state): the
rows, the placements it owns, the queries it opened and its kept state go.
In `crates/components`, `Components::install(w)` returns the shared view state and
`Components::builder(Kind)` the builder of each kind. Keep `Def` types plain data so the Program can
save and restore them.
