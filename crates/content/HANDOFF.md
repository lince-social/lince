# Content and components: hand-off

The Content workstream of the interface core owns `crates/content` (the Content thread:
reactive core, rows, layout, text, encoding, the Record store, accessibility, the test protocol)
and `crates/components` (the built-in components on it). Decisions are in
[`DECISIONS.md`](DECISIONS.md) (C-01…); the guide for building a component is
[`../components/PORTING.md`](../components/PORTING.md). The design is the clean-room reference
in `.agents/reports/interface-architecture/` (`04-tuned-architecture.md`, `04a`–`04d`, `05*`).

## Round 11 (2026-11-27 to 28): what changed, what is untested, what is parked

**Changed** (C-131, [`DECISIONS.md`](DECISIONS.md); main's first item, from Records' finding that a
key in a long description cost its whole text — 17 ms at 58 KB):

- **A field's text is paragraphs** (`src/text/area.rs`, `Area`): one string changed in place, a
  paragraph per hard line, each laid out with Parley on its own and only when asked; the caret and
  the selection are places (paragraph, byte) moved by Parley's rules inside a paragraph and by the
  module's own across them. It is the engine of every field (`src/text/field.rs` is the thin part
  around it: the filter and the limit, held input, the keys); `PlainEditor` is used by nothing but
  the tests' reference (`src/text/whole.rs`, the old field).
- **A multi-line field shows its paragraphs as rows** (`src/field_rows.rs`, `NodeKind::Para`): a
  chunk owner per paragraph near what can be seen, the selection in the field's own chunk, the
  caret a node above the rows; rows follow the scroll container that holds the field
  (`World::scroll_offsets`, `scroll_adjusts`) and are built in steps (`World::fields_owe`). A key
  lays out and draws one paragraph; an arrow key draws nothing. The caret is brought into view
  when input moves it. A single-line field is one paragraph drawn by the field's own chunk.
- **For the components nothing changes** in what they call. `Field::editor` is gone (nothing used it);
  `Field::area()` gives the paragraphs; a multi-line field's AccessKit role is
  `MultilineTextInput`, and its node carries no value (its runs are its text; `Access::values`
  still holds every field's text for the test protocol).
- For Elements: `ShellEvent::{TileGroup, Switcher}`, `World::{tab_strip, activate, join_tile}`,
  `vocab::{Placed, SwitchEntry, SwitcherEvent}` (4bfdd1b9, dacb9f33).

**Tested, and when.** On the night of 27 November, with the engine behind a switch: the
comparison with the old engine (`text::area::tests`, 840,000 random inputs once), five tests on
the stage double (`tests/field_rows.rs`), the whole content and components suites with every
field on the new engine, and Records' and Boards' suites. **Not run since** (the owner's order of
28 November: compile checks only): the last edits — the switch and the old path removed, the
field rewritten around the one engine, the test reference moved to `whole.rs`, `Access::values`
restored for fields, `World::area_owed`, a lint fix in `field_rows::materialise`. Everything
compiles (`cargo check --tests --examples` of content, components, the component crates, lince-interface;
clippy clean on content and components). **Run first:** `cargo test -p lince-content
-p lince-components`, then controls' and lince-workspace's suites (they read fields' values; they
failed on a mistake of mine since fixed, and were not run again), then Life's `castle` and
`castle_cards_null_stage` (two tests about card sizes failed once that night in a run with other
workstreams' edits in the tree; they hold no field, and I could not look further).
**Not measured under the lock.** Unlocked first figures are in C-131 (a key in a 58 KB body
21 ms → 47 µs). `examples/load.rs` has the scenario (`load field_long`); the binaries kept from
before the change are `target/next-content/bins/{records-measure,load}-before-c131`.

**Known limits.** A key costs its paragraph: Parley lays a paragraph out whole, about 320 µs a
key in a 500-byte paragraph in the first look, so one paragraph of 1 KB or more is over the
0.5 ms step. A field with a maximum height and a clip (Boards' composer) is still not clipped to
its box and does not scroll itself. The first step of opening a 58 KB field was 0.5–0.6 ms in the
first look (the item's build, the paragraphs' split and the first rows in one step).

**Not done, with what I found** (the performance items main listed after the field):
- *One Parley layout per label while a screen reader is attached* (C-117): not written. Keeping
  the Parley layout made for a label's runs and drawing from it saves only the word path's own
  layout (1–2 µs of about 16 µs a label); the 10 µs is Parley itself. The real saving is runs made
  from the word path's data — each shaped word keeping its clusters' lengths and advances — with no
  Parley layout at all for plain text. That is a design to measure, not a small change.
- *A composition's template released when no item uses it* (C-116): not written. It needs: a
  count of the items holding a `Doc` (`composition.rs`: `ItemState::doc`, `CompositionStore::docs`),
  the template's slot in `World::templates` freed for reuse only when no `Instance` names it, the
  document's `checked` signal (made in the root scope) and the logic's kept values dropped, and a
  job still checking the document finding it gone. I was not sure of the last two without tests.
- *A label layout that resumes at its last line when its text only grew*, and *the cost of one
  very long paragraph*: not started.

## Parked by the owner's change of scope (28 November): not started, with what was agreed

The owner's order of 28 November: wrap up the frontend's performance refactor; nothing outside it
unless it is a big bug. These three were in round 11's queue and are **not built**:

1. **Markdown links that can be opened, and `![[target]]` blocks** (Records' DE30–DE38 and
   DE57–DE68). The shape was agreed with Records on 27 November ("land it like that"); nothing of it
   is in the tree. Whoever builds it should keep to it, or agree a change with Records:
   - **Parsing:** `Block.links: Arc<[Link]>`, `Link { range: Range<u32> /* bytes of Block.text */,
     target: Arc<str> }`, ascending. Forms: `[text](target)`, `<address>`, `[[target]]`,
     `[[Title|target]]` (shows Title), `@slug` (letters, digits, `-`, `_`; not after a letter, a
     digit or `_`; the target is the slug without `@`, the text keeps it). None in code or escaped
     text. Targets are raw (Records does DE35's trimming and the lookup). `BlockKind::Embed {
     target }` for `![[target]]` and `![[Title|target]]`: a block of its own; the paragraph around
     it is split into the text before and the text after. A link's target is part of the block's
     identity (id, equality), so a changed target makes its row again.
     pulldown-cmark 0.13.6 has `Options::ENABLE_WIKILINKS`: `[[a|b]]` comes as `Tag::Link {
     link_type: WikiLink { has_pothole }, dest_url: a }` with `b` as its text, and `![[…]]` as
     `Tag::Image` with the same link type; it honours escapes and code spans. The product's order
     is the other way round (Title first), so take both parts from the tag's source range and
     split at the first `|`. `@slug` is not pulldown's: scan a leaf's text when it is finished,
     leaving out code spans, existing links and an `@` whose source has an odd run of backslashes
     before it.
   - **Rows:** a hooks struct, the old signatures kept —
     `MdHooks { on_task: Option<TaskFn>, on_link: Option<LinkFn>, embed: Option<EmbedFn>,
     links_navigate: bool }`, `LinkFn = Rc<dyn Fn(&mut World, NodeIdx /* the link's node */,
     &Block, &Link)>`, `EmbedFn = Rc<dyn Fn(&mut World, NodeIdx /* parent */, &Block, &str)>`
     (built in the row's own scope: what it subscribes to ends when the row goes);
     `World::markdown_with`, `md_block_with`, `md_block_owned_with`, `markdown_list_with`;
     `md_block_update` keeps its signature and keeps a row's links working.
   - **On screen:** each link a real node, a child of its paragraph's label: `Role::Link` (new),
     its name the link's text, the target as its description and as its tooltip when it differs;
     one Tab stop per link, Enter or Space opens; the focus ring around the link's text, line by
     line when it wraps; hit regions over the link's text only, pointer cursor (a press elsewhere
     in the paragraph is not taken); `MdLook.link` colour and an underline; struck text a real line
     through it; links inside table cells too. Without `on_link` links show but take nothing;
     without `embed` an Embed block shows its target as a link line.
   - **How (designed, not written):** the text layer reports where marked byte ranges landed —
     `text::Mark { range, line, colour }` on a text node, `TextLayout.marks: Vec<MarkRect { mark,
     line, x0, x1 }>` filled by the word path (cuts at mark boundaries, as colour spans cut) and by
     Parley's selection geometry on its path; the encoder draws the underlines from them; a link's
     node (`World::mark_node(label, mark)`) is placed by layout's pass 5 over its mark, and the hit
     map and the focus ring take one rectangle per line from it. Nothing is cut or laid out for a
     hover: the cursor and the tooltip are the Stage's. `colours()` in `markdown.rs` should flatten
     overlapping inline spans with links first (a link inside strong text loses its colour today).
2. **The clipboard's remaining forwards** (shell's wire: `ShellRequest::Paste { item, seq, mimes }`
   is in — shell made the edits in `world.rs` and `harness.rs`; `World::card_anchors` is in, by
   shell). Left: the stage double reading the request's `mimes` instead of `World::paste_mimes`;
   the primary selection (`SetPrimary { id, mimes }`, `PastePrimary { item, seq, mimes }`): a field
   whose selection becomes non-empty offers it, a middle press in a field pastes it.
3. **The Protein Area through `Components::declare`** (the Program still adds Protein Areas with
   `add_item`; the one-line move makes an Area seen only as a summary place its cards).

## Round 10 (2026-11-27, from 20:18): what is added

- **Runs** (C-122, queue item 1, agreed with Life; the adapter side is the Program's, told and
  accepted: `adapter/runs.rs`, each run its own task, Stop answered at once): long work the user can
  Stop, with data at its end. `World::run(owner, record, spec) -> MutationId` sends `Request::Run`;
  `World::run_state(id)` (tracked per run) is `RunState::{Running(Progress), Stopping(Progress),
  Done(Option<Reply>), Failed, Stopped(Option<Reply>)}`; `World::stop` shows `Stopping` in the same
  turn and asks once; `World::forget_run` supersedes (stopped, forgotten, a late answer dropped by
  id); `World::on_run_end`. Wire: `Request::{Run, Stop}`, `Body::Progress` (latest-only),
  `Receipt::{Done, Stopped}`; `bus::{Reply, Progress}` (`Reply::new`, `Reply::get::<T>()`, typed by
  the component crate, never serialised). `ReceiptState::Accepted` gains `reply` (an action answers data
  through `Receipt::Done`). A run is its owner item's: it outlives a release and a rebuild and goes
  with the item's removal. Module `src/runs.rs`. Tests: `runs::tests` (3), `tests/runs.rs`.

- **A list's rows in steps** (C-123, queue item 2): a step builds list rows only within
  `list::STEP_NS` (350 µs), the rows in view first, each laid out as it is built, encoding
  estimated per row from the steps before (`World::row_post_ns`); the rest is owed
  (`ListState::owed`) and built by the next steps while no input waits (`World::lists_owe`,
  `Content::deferred_due`). A list growing by many rows is one pass over its sum tree
  (`SumTree::splice`; it was O(n²): 2.5 ms for 2,000 rows). `StageDouble::steps` records each
  step's time; `load markdown_open` measures a 2,000-block body opening. Test `protocol`
  `a_long_lists_rows_come_in_steps_those_in_view_first`.

- **A re-issued subscription can keep its rows** (C-124, main's item from Life's LF-11):
  `World::keep_rows_on_reissue(sub)`; the previous answer stays shown until the new one lands
  (`SubState::reissued` meanwhile). Opt-in: the default still empties (Records' "Refresh Record"
  relies on it). Test `store::tests::a_reissued_subscription_keeps_its_rows_until_the_new_answer_when_asked`.

- **Field undo and redo** (C-125, queue item 3 with Records' RV56): `text::undo::TextUndo`
  (256 steps, runs of typing per word); sessions use it (`TextSession::history`, `undo_edit`,
  `redo_edit`, `apply_history`; `World::edit_text_from_history`), local fields keep their own
  (`FieldState::history`); Ctrl+Z, Ctrl+Shift+Z / Ctrl+Y (`Edit::Redo`); `World::hold_field_history`;
  `set_field_text` restarts the history except for a refused undo's reset. `Splice::removed`.

- **A body re-cut around an edit** (C-126, item 3 with Records): `markdown::recut(old_src, &old,
  new_src)` re-cuts from the last top-level block after a blank line before the change to the first
  one after it that comes back unchanged; other blocks keep ids; whole cut as the fallback. 54–92 µs
  against a whole cut's 2.3–6.6 ms for one edit in 2,000 blocks (loaded machine). Records uses it
  in the description (inline small, worker large).

- **Pasted pictures** (C-127, item 4): `World::on_paste(field, mimes, f)` (Ctrl+V takes those types
  first, then text), `World::paste_as(control, mimes, f)` (a "Paste image" button; an empty type when
  the clipboard has none); answers go to what asked (`World::pastes`, `paste_mimes`);
  `StageDouble::clipboard`. **Waiting on shell:** the clipboard glue on the Stage (nothing reads the
  compositor's clipboard yet, text included) and `ShellRequest::Paste { mimes }`; when it lands, fill
  `mimes` from `World::paste_mimes(seq)` in `ask_paste`.

- **A streamed reply's block in place** (C-128, item 5 with Boards): `World::md_block_update(row,
  was, now, look) -> bool`, `World::md_block_owned`; `load stream_reply` measures it (61–67 µs per
  update for a paragraph growing to about 1,000 characters, unlocked: cut and update 13, layout 30,
  encoding 22). Next: a label layout that resumes at its last line when its text only grew. Also a
  built list row's glyphs are defined within its step (`list::warm_glyphs`): C-123's cold first
  step 320–390 µs.

- **Input events in order** (C-129, Life's LF-23): each input event's dependents run before the
  next event is handled (`Content::handle` flushes after input), so keys sent at once see what the
  keys before them made; components' own `w.flush()` calls are no longer needed.

- **The test protocol builds no text runs** (C-130, Boards' 3.5–4× finding): `StageDouble::attach()`
  keeps the name index only; `attach_reader()` attaches as a screen reader (texts' runs). Figures
  taken with `attach()` before C-130 include C-117's runs (about 12 µs per changed label).

Round 10 figures (the measuring lock, 22:27, quiet by `wait-quiet.sh` after builds — load 12.9
falling from 19, CPU 3.0–3.5 GHz, package 80–86 °C; fast profile, the stage double; binary built
from the shared tree at `a221cd49` with others' uncommitted work outside the measured paths, kept
with its tree record and raw runs in `target/next-content/measure/steps-20261127-2226/`; three
invocations of three runs each: the median of nine, range in brackets):

| What | Figure |
| --- | --- |
| A 2,000-block body's blocks landing in a 480 px list, cold (C-123) | longest step 291 µs [277–393], in 3–4 steps, 535–937 µs in all (before C-123: one step of 0.5–1.0 ms, 3.0–4.7 ms with the O(n²) growth) |
| The same in a second view, warm | longest step 211 µs [154–250], in 2 steps, 242–451 µs in all |
| A streamed reply's paragraph growing by a word, updated in place (C-128) | median 35.1 µs [28.5–48.0] per update (the cut and update 5.5–8.8, layout 13.6–21.6, encoding 9.5–15.0), p95 63–93 µs; made again 46.4 µs [34.4–65.2]; `05aa`: 20–50 µs |
| One block edited in a 2,000-block body (C-126) | re-cut around the edit 42.9 µs [38.7–61.5]; the whole cut 2.10 ms [1.65–3.78] |
| The 2,000-block document read upward, 300 wheel steps of 240 px | median 0.3–0.5 µs, p95 262–459 µs per wheel step (round 4: p95 299–491) |

## Made by Media under main's one-off (28 November; Content paused)

- **A node that shows a stream** (`crates/av`'s MD-29; `src/media.rs`). `World::media(parent,
  layout, visual, &MediaSource, fit)` makes an owner node (a chunk of its own) that shows a
  moving picture: it allocates an image slot (`Images::alloc_slot`, the pictures' range), asks
  the source for a consumer end and sends `ShellRequest::Stream { slot, source }`; it draws a
  dark backdrop over its box and one `Image` prim naming the slot, the picture fitted as
  `ImageFit` says from the source's size; released, it sends `DropImage { slot }` (the slot
  comes back through `FreeMsg::Surface` like a picture's). Content never sees a frame and takes
  no turn for one. `media::MediaSource::new(size, attach)` is made by the Program around what
  gives the frames (`lince-av`'s `Player::stream`, `Camera::preview`); `attach` runs once per
  node made, so an item released and built again shows the stream again. Hooks, one line or one
  block each: `world.rs` (the `media` field, `release_node`), `encode.rs` (the node's prims,
  beside the picture's), `image.rs` (`image_aspect` and `image_width` answer for a media node
  too, so layout treats it as a picture), `harness.rs` (the stage double keeps the streams by
  slot: `StageDouble::streams`). Test, written and never run: `tests/media.rs` (2). Not built:
  a summary's thumbnail of a stream (a summary shows the title), and nothing tells a component the
  size the picture is drawn at (the Stage tells the decoder itself, `stage/media.rs`).

## Made by shell under main's one-off (27–28 November, round 12; Content paused)

- **A node the Stage turns** (stage DS-94; `PropPatch::Spin`). `World::spin(node,
  Option<world::Spin>)` for an owner node (`owner_node`): `Spin { pivot, rate, epoch, radius }`,
  the pivot in the node's own box. `Owner` keeps `spin` and `spin_sent`; `encode.rs::owner_props`
  sends `PropPatch::Spin` — the node's translation as its transform at the epoch, the pivot in
  the parent's space — when the node is added, moves, or its turn changes, in place of the
  `SetLocal` a move would send (which would end the turn), and a `SetLocal` when the turn ends.
  Nothing else is sent while the node turns. The stage double (`harness.rs`) records a node's turn
  (`Inner::spin`, `spins_told`). Test: `tests/protocol.rs`
  `a_node_the_stage_turns_is_described_once_and_again_only_when_it_moves_or_its_turn_changes`.
- **Anchored cards** (stage DS-93). `World::card_anchors(owner, points)` sends
  `ShellRequest::CardAnchors`; `World::inner_slot(node)` gives an owner node's inner slot for
  `AnchoredLayout::node` (0 for any other node); `place` re-exports `AnchoredLayout` and
  `CardPoint`. The same test covers them.
- **Typed pastes** (stage DS-90, `79a25061`; agreed with Content before its round ended):
  `World::paste` sends no types (text), `ask_paste` the node's accepted types
  (`ShellRequest::Paste { item, seq, mimes }`); `SetPrimary` / `PastePrimary` exist on the wire
  for a middle click and nothing in Content sends them yet. `UiEvent::TileGroup` and
  `UiEvent::Switcher` (stage DS-87, DS-89) are not forwarded to components yet either.

## Made by Life under main's one-off (27 November)

- **The Protein Area hears "Record selected"** (`crates/components/src/protein.rs`; Life's TC60–TC61,
  `crates/life/DECISIONS.md` LF-27): `ProteinDef::listen_record_selection` (off in
  `ProteinDef::new`). An Area with it on listens, in its kept scope, for `protein::RECORD_SELECTED`
  (the payload is the Record, `u64`: a Time Castle's selected entry) and re-issues its query as
  `record {id}` (`World::hold_query` on its own subscription) — the text of Records' `RecordQuery::Record`,
  which the Program answers by the Record's id. While one of its Records has an edit not yet saved
  (`World::save_status` of the card's fields, the body and the quantity is not `Clean`) the query stays
  and its status line reads `protein::UNSAVED_EDITS`. The binding now keeps a notice signal
  (`PerItem<Bound>`). The switched query is view state: the Program saves nothing new. Test:
  `tests/components.rs::a_listening_area_shows_the_selected_record_unless_edits_are_unsaved`.

## Made by the Program under main's one-off (27 November, round 11)

- **components/src/editor.rs:** a document with no file grant is saved by its owner. Ctrl+S sends
  `editor::SAVE_DOCUMENT` ("save-document") from the root with `SaveDocument { key, text }`. The
  owner shows `editor::set_status` ("Saving…") and then `editor::saved` (the receipt: "Saved" or
  "Not saved: why", the text kept). A document nobody owns says nothing. `Doc` keeps its store key
  (`DocStore::open` sets it). The Program answers effect documents (`editor::effect_doc`) with
  `SaveEffect` for F5's editor. Test: `ctrl_s_asks_the_owner_of_a_document_of_its_own_to_save_it`.

## Made by render under main's one-off (27 November; Content paused)

- **Pictures' level of detail completed** (stage DR-88; Content's own scheme already decoded a
  version at the device px a node covers, rounded up to a power of two, sharper at once):
  - **Down after 5 s** (`src/image.rs` `images_ask`, `Entry::smaller_since`, `Images::down_at`,
    [`image::DOWN_AFTER_NS`]): a picture shown smaller than its version for 5 s gets a smaller one
    in the same slot, its memory given back; never sooner, so a pan or a zoom that passes decodes
    nothing again. `src/content.rs` waits for `down_at` with the loop's other deadlines and sets
    `ask` when it comes.
  - **JPEG through DCT scaling** (`src/image.rs` `decode_jpeg_scaled`, `jpeg-decoder` 0.3.2, already
    in the lock, single-threaded): a JPEG needed at half its size or less is decoded at 1/2, 1/4 or
    1/8 and resampled from there (EXIF orientation applied); CMYK and 16-bit JPEGs, and versions at
    more than half the size, take the general decoder.
  - **A face's scale in 3D** comes from the Stage at the camera's rest (stage DR-88, the 3D
    workstream's `spatial.rs` under main's one-off): Content's pictures and drags on a face use it as
    they use a flat view's zoom.
  - Measured (`tests/images.rs::measure_picture_levels`, release, under the lock): a 4,000 × 3,000
    JPEG for a 200 × 150 card 88.9 ms by DCT scaling against 198.9 ms decoded whole; one of sixteen
    large pictures zoomed in 8 times and out again 4.00 → 19.75 → 4.00 MiB on the Stage (before,
    19.75 for good); 16 versions in 20 s of pan and zoom between 1 and 1.5, one sharper version each.
  - Tests: `tests/images.rs::a_picture_shown_smaller_gets_a_smaller_version_after_five_seconds_and_not_before`
    (a virtual clock: `lince-wire`'s `test-clock` feature in the dev-dependencies),
    `image::tests::a_jpeg_shown_small_is_decoded_at_a_dct_scale_into_the_same_version`,
    `tests/protocol.rs::a_press_on_an_item_shown_four_times_larger_drags_after_5_px_on_the_screen`.

## Made by Boards under main's one-off (27 November; Content paused)

- **The test protocol's name index forgets a row whose slot was used again** (`src/access.rs`): a row
  freed and its slot taken by a new row in the same turn stayed in the (role, name) index under its old
  name when the new row had no semantics (the sweep looked only for rows that were not live), so `find`,
  `Wait::Absent` and counts saw a row that was gone. Each named entry now keeps the row's version
  (`Rows::ver`, bumped when a row is freed) and the sweep unindexes entries whose version moved; the
  AccessKit id map (`by_id`) keeps the version too, so an assistive technology's action aimed at a gone
  row no longer reaches the row that took its slot. Test:
  `tests/protocol.rs::a_freed_rows_name_leaves_the_index_when_its_slot_is_used_again`.

## Made by Stage · shell under main's one-off (27 November; Content paused)

- **An undo chord no element used goes to the Stage** (`src/content.rs`, `forward_undo`; stage
  DS-84): `Ctrl+Z` as `World::stage_command(command::UNDO)`, `Ctrl+Shift+Z` and `Ctrl+Y` as
  `command::REDO` (the letter in either case, so `Caps Lock` does not matter; never with Alt or the
  logo key). Undo is per feature (`01`): a focused text field undoes its own text and keeps the
  chord (`Edit::Undo`), and so does any focused control or item root whose key handler takes it;
  only a chord left by all of them — after the root's handlers with nothing focused inside the
  item, or after the focused control and its root (not `Escape`, not `Tab`) — undoes the scene's
  newest change. Test: `tests/protocol.rs::an_undo_chord_no_element_uses_undoes_the_scenes_change`.

## Made by Life under main's one-off (27 November; Content paused)

- **Strokes over a node:** `World::set_strokes(node, Rc<[Stroke]>)` with `world::Stroke { a, b,
  width, colour }` — straight segments in the node's own box space, drawn after its fill (and its
  picture) and before its children, one `Kind::Line` prim each with its width in an interned GPU
  style (`params[0]`), square ends. A side table like `paints`, released with the node in
  `release_node`; replacing the strokes repaints the node's boundary chunk only, an empty list
  removes them. Strokes take no input: a component's press handler works out what is under its point.
  For the Time Castle's dial (`05ab` §1 "a custom drawing node"): the spiral track, bands, rim
  ticks and the hand; the hand lives in its own owner node, so its once-a-second step re-encodes
  one prim. Test: `tests/protocol.rs::strokes_are_drawn_as_lines_over_their_node`.
- **Later (wire, the Stage):** a hand moved by the Stage itself at the rate its tip visibly moves
  (`05ab` §3, `05g` §8) instead of Content's once-a-second step; round caps or joins for wide
  curved strokes would be render's shader item.

## Made by the Program under main's one-off (27 November; Content paused)

- **The Record card hosts the assertion editor** (lince-interface P-74): `card.rs`'s Record card looks up
  `lince_component_hosts::AssertionEditor` with `World::ext` and, when the Program installed it (Boards'
  saved-mode editor), builds it in place of the assertions' text, editable, for the card's Record;
  without it the text shows as before. `lince-components` depends on the new contracts crate
  `lince-component-hosts` (keys and handle traits only, on `lince-content`), never on lince-boards. Test:
  `tests/components.rs` `the_record_card_hosts_the_assertion_editor_the_program_installed`.

## What it is

Two interaction threads (`04`): the Stage (input, placements, scene, clocks, GPU) and Content
(components, layout, text, encoding). Content builds the rows of the items the views ask for
(Live demand), lays them out, encodes them into prims in the Stage's arena and publishes one
transaction per turn; the Stage applies it whole. Content never knows positions, never runs per
frame, and never touches the GPU, the backend or the file system (`05x`): data comes through the
bus (`bus.rs`), the Program translating to and from the backend.

| Module | What |
| --- | --- |
| `reactive` | signals, memos with equality cut-off, effects, scopes, events with boundaries |
| `rows`, `style`, `template`, `list` | the node table, interned styles, compiled templates, virtual lists (uniform and measured, anchored) |
| `layout` | five linear passes, clean subtrees skipped |
| `text` | the word cache (Parley-shaped at a reference size; words with digits set from pieces), colour spans on labels and paragraphs, monospace lines on a cell grid, editable fields (Parley's editor), text sessions |
| `code` | the code view: uniform lines in a virtual list, read from the component's text, caret and selection by column |
| `image` | pictures: decode on workers at the size shown, slots, versions, release |
| `jobs` | work on two workers, its result back on the Content thread in a later turn |
| `term` | the terminal: the emulator's own grid published into a shared screen (a publication number per ring row), a view's copy of it taken at the Stage's frame callback while Live, rows drawn straight from cells (`text::CellTable`); the history the Stage scrolls back through (rows only while scrolled back); the grid size that fits the view; clusters shaped once |
| `markdown` | a body cut into blocks with stable ids (pulldown-cmark), shown as rows: a card's column of blocks, a long body's measured virtual list |
| `encode` | owners and chunks, hit maps, the summary chunk, publication |
| `store` | the Record store: cells, overlays and receipts, text sessions, subscriptions, receipt states, fetches |
| `place` | placements of data-bound views (spawn, arrange, Areas and their rules) |
| `previews` | live previews of workspaces the Stage draws over a node (`World::preview`, C-113) |
| `scroll` | scroll containers of several elements sharing one offset, Content's (`World::share_scroll`, `follow_scroll`, C-113) |
| `access` | the AccessKit tree, the test index |
| `files` | the interface's file picker as components ask for it (C-93): grants, never paths |
| `drag` | content dragged out of the canvas into programs; native drops (C-97) |
| `harness` | the stage double and the test protocol (find, click, text, press, wait, readable) |
| `view_state` | per-item state kept apart from rows |
| `content` | the thread: turns, demand, input, Dynamics' events, the real loop |

`crates/components`: the Record card and template cards (`card`, descriptions as Markdown blocks),
the Protein Area (`protein`), the Todo (`todo`), the Kanban (`kanban`), the code editor
(`editor`: sideways scrolling, find), the terminal (`terminal`), user compositions
(`composition`, each in an isolating Area of its own), custom Castles (`castles`), the Organ
library (`organ`); `Components` installs them for the Program.

## Made by Stage · shell under main's one-off (round 10, 2026-11-27, Content paused)

- **A drag onto a live preview** (stage DS-81; Overview's OV24–OV32): `World::preview_drag(node,
  start, hear)` in `drag.rs` — the drag-out's 5 px rule shared (`drag_press`, `drag_motion`); past
  it `start` (`PreviewDragFn` → `PreviewDragStart { carry, follower }`) is called once, so a
  follower can be made on demand, and `ShellRequest::PreviewDrag` goes to the Stage; the control
  hears `PreviewDragEvent::Over { over, at }` (the live preview under the pointer, the pointer in
  the item's space) and `Ended { carry, moved }` once, from `UiEvent::PreviewDrag` and
  `PreviewDragEnded` (`content.rs`); the region carries `hit_flags::DRAG` (`encode.rs`);
  `Handlers::preview_drag`, `preview_hear` (`rows.rs`). Test `protocol`
  `a_press_that_travels_5_px_drags_an_element_onto_previews`. Overview's use is in
  `lince-workspace` (its HANDOFF).
- **F5 effect diagnostics** (stage DS-83): `UiEvent::EffectChecked` → `ShellEvent::EffectChecked {
  effect, revision, diagnostics }` (`content.rs`, `world.rs`); `vocab::{EffectDiagnostic,
  source_revision, PreviewAt}`; `World::code_line_fn` (tests read what a line draws). The code
  editor (`components/src/editor.rs`): an effect's source is the document `effect_doc(effect)`
  (`effect:<id>`); a report whose revision is the `source_revision` of the text shown marks each
  line with a finding in `FINDING` red and says the first under the text, an older text's report is
  dropped, a passing check clears them. Test components `editor`
  `an_effects_check_marks_the_lines_of_the_text_it_checked`.
- **A field's selection dragged out through the real Stage** (C-114, the Compositor's report): test
  `null_stage` `a_fields_selection_is_dragged_out_through_the_real_stage` — Content and the Stage
  start the drag (`ProgramEv::CanvasDrag`). The end-to-end test failed because its program had
  no `wl_data_device` (the glue's test, fixed under main's one-off; it passes now).

## Round 9 (2026-11-26): what was added

- **User compositions on the template path** (C-116, queue item 1; 049434c3, aa0fd996): a
  template carries a `TemplateLogic` (an instance's locals, texts computed from them, clicks,
  listeners, parts it builds itself) shared by every instance; an instance holds rows,
  function-pointer bindings and listeners (`RtExt::listen_bind`, `on_cleanup_fn`) and its
  locals, no closure. `TemplateDef::{computed_text, on_logic_click, listen, part, logic,
  semantics, event_name}`, `World::{local, instance_item}`, `PerItem::within`. A composition
  document is checked once on a worker and compiled into one template, whatever the number of
  items showing it; its values belong to its item and outlive a release (zooming out no longer
  resets a counter). An item shows nothing while its document is being checked.
- **Read-only text and code lines as text runs** (C-117, queue item 2; 06df85f9): every semantic
  label's text reaches a screen reader by character and word — Parley's run builder over the
  text as laid out (width, faces), or the cell grid for a monospace line; Markdown blocks and the
  code view's lines are labels now. Nothing without a client (`TextStats::access_runs`).

- **Content never parks with sends left on its side of a full ring** (C-118): a spilled
  transaction (the Stage's ring holds 64) or command is flushed again within a millisecond, not at
  the next unrelated wake. Test `real_loop`.
- **Hover** (C-119; the Stage side under main's one-off in wire and shell's `stage/input.rs`):
  `World::on_hover(n, f)`, `Handlers::hover`, `hit_flags::HOVER`, `UiEvent::Hover`, the double's
  `hover`; `World::set_presentational(item, on)` leaves an item out of the accessibility tree; the
  tree's root names items made after a client attached (a gap: they were unreachable).
- **Edge scrolling of a scroll group** (C-120, OV33–OV34): `World::edge_scroll(group, n, depth,
  speed)`, `scroll::edge_depth`, `World::edge_scrolling`; stepped on Content's timer, by elapsed
  time (at most 0.1 s a step), stopping at the end. Overview's entry `Workspace::overview_edge`
  waits for the Stage's drag between previews to drive it.

- **A create-only file grant** (C-121, main's one-off in the wire's `files`, the engine's
  `file_grants` and three match arms of the Program's `grants.rs`; 01e55ad3): `FileMode::Create`
  / `Mode::Create`; minted for `folder/name` only while nothing is there; read before the first
  save: not found; the first save creates the file exclusively and the grant turns read-write;
  `FileGrants::set_on_created` for the Program to keep its record read-write across restarts
  (the Program's to wire). The picker's name field uses it (lince-workspace EL-54).

Round 9 figures (the measuring lock; fast profile; the stage double; binaries from clean
snapshots kept in `target/next-content/bins/` with their `.tree`; raw runs, ambient and summaries
in `target/next-content/measure/twin-20261126-2158/`, `twin2-20261126-2203/`,
`access-20261126-2214/`; scripts `content-scripts/measure-twin.sh`, `measure-twin2.sh`,
`measure-access.sh`, `sum-twin.py` in the session's temporary directory). Compositions: quiet by
`wait-quiet.sh`, other workstreams' rustc at idle priority capped to a core by the hold, load
5.4, package 88 °C, CPU powersave, GPU busy 8–9 %; two processes each, three runs in each:
medians of six [spread].

| The Day counter (a title, a count over a value, a button, a listener), per instance | build | an event every instance shows | heap |
| --- | --- | --- | --- |
| built-in on the template path, × 1,000 (aa0fd996) | 6.64 µs [6.17–7.46] | 2.72 µs [2.59–2.78] | 6.76 KB |
| composition, × 1,000 (aa0fd996) | 6.72 µs [6.51–9.46] | 2.92 µs [2.82–3.04] | 6.82 KB |
| composition through the Program's item path (its own Area, CC11), × 1,000 (aa0fd996) | 7.53 µs [7.17–8.72] | 2.96 µs [2.84–3.16] | 7.67 KB |
| the same item path before (2534ea49) | 16.51 µs [14.61–21.95] | 4.16 µs [3.91–4.39] | 10.91 KB |
| built-in with closures (how most components are written), × 1,000 (aa0fd996) | 6.86 µs [6.30–9.18] | 2.70 µs [2.62–3.49] | 6.03 KB |
| × 100: template / composition / item path (aa0fd996) | 6.81 / 7.34 / 7.33 µs | 2.33 / 2.49 / 2.52 µs | 6.83 / 6.89 / 7.74 KB |
| × 1 (one instance after one built and removed): template / composition / item path | 12.0 / 12.4 / 14.6 µs | 3.06 / 3.01 / 3.20 µs | 2.21 / 2.28 / 3.29 KB |

The first instance of a document (its template compiled, its words shaped; the item path also
waits for the worker's check) costs 154–247 µs, once. The old benchmark "an item of 50 parts"
went from 1.17× to 1.08× a built-in template (built-in 44.6 µs, composition 48.1 µs at
aa0fd996); what is left there is the composition's own layout (free positions, fixed sizes) under
an extra frame, not the template path. The expression change of aa0fd996 alone: an event at
1,000 instances 3.08 → 2.92 µs per instance.

Read-only text runs (`load access_text`, 06df85f9; quiet, load 6.9, package 87 °C, CPU 2.5 GHz
mean powersave, GPU busy 9 %; two processes, three runs each): a Markdown document of 2,000 blocks
(640 × 1,000) and a code view of 100,000 lines (800 × 1,000) on screen.

| | without a client | with a client (the test session: also the name index) |
| --- | --- | --- |
| attaching (the whole tree, 192 texts given runs) | — | 1.3–2.5 ms |
| the document read, a wheel step of 240 px | median 144–214 µs | median 489–595 µs (about 11 texts given runs a step) |
| the code view, a wheel step of 24 px | median 0.3–0.4 µs, p95 10–13 | median 0.8–0.9 µs, p95 14–29 |
| texts given runs | 0 | 1,693 in 300 steps |

## Round 8 (2026-11-26): what was added

- **Live previews over a node** (C-113, queue item 1; stage DS-76): `World::preview(n, key,
  workspace)`; the core sends `ShellRequest::Preview` with the node's slot, box and clip once laid
  out and encoded, again only when one changes, and `None` when the node goes.
  `World::clip_around`, `preview_sent`.
- **Scroll groups** (C-113; DS-77's "one scroll offset driving both, Content's to keep"):
  `World::share_scroll(group, n)` (its viewport takes the wheel for the group),
  `World::follow_scroll(group, n)` (follows, no region), `scroll_group_offset`,
  `scroll_group_to`; every member gets the exact offset in the same transaction;
  `scroll_into_view` moves a member's group. The stage double routes `WHEEL` regions to Content.
- **Text with no ink** (colour 0) emits no glyphs: a layout twin.
- **`World::pin_to_window`** (stage DS-74, queue item 2).
- **A field's selected text dragged into a program, as a move** (C-114, queue item 3): a press
  on the selection drags it out past 5 px (the caret moves only if it stays a click); a program
  that takes it away removes it from the field (undoable through the session), a copy leaves it.
  `Field::{selected, on_selection}`.
- **`World::keep_tab(item, on)`** (C-115): `Tab` wraps inside an element without making it modal;
  the notifications panel uses it (lince-boards, main's one-off).

Round 8 figures (Overview's previews on the GPU and the double; the full table and conditions in
`crates/workspace/HANDOFF.md`): opening Overview over 5 workspaces (500 buttons, 5 previews)
3 frames, 0 late, Content's build turn 0.9–1.0 ms; scrolling one wheel step a frame, 90 of 90 on
time in three runs, Content 12 µs per wheel turn (p95 26–34 µs), Stage compose 0.14–0.18 ms p50,
GPU 0.84–1.39 ms p50; nothing at rest.

Round 8 tests: content 47 unit, protocol 36 (new: previews, a scroll group, a field's selection
dragged out), the rest unchanged; lince-workspace overlays 8 (new: live previews), dialogs 6
(rewritten: the notice on its window), null_stage 6; lince-boards notifications 10 (fixed); all
pass, clippy clean.
- **In lince-workspace, under main's one-off (Elements paused):** Overview's live previews as two
  elements drawn as one (EL-51) and the not-responding notice on its own window (EL-52); see
  `crates/workspace/HANDOFF.md`.

## Round 7 (2026-11-26): what was added

- **Components' timers** (C-109): `World::after(delay_ns, f) -> TimerId`, `cancel_timer`,
  `next_timer`, `run_timers(now)`; Content's loop parks until the earliest timer too, so a pending
  one costs one wake when due. First user: the refused-command notice (lince-workspace EL-50).
- **A text field's inline text boxes** (C-110, queue item 4): non-secret fields get Parley's
  `TextRun` children (characters' lengths, positions, widths; words), their caret and selection as
  `text_selection`, and `SetTextSelection` (gated like a focus); Parley's `accesskit` feature is
  on (`Field::access_runs`, `Field::select_from_access`). Not yet: read-only text and the code
  view as runs.
- **Only the core sends the Stage requests** (C-112): `World::shell` is `pub(crate)`; built-in
  code asks through the World's typed calls. Nothing outside Content used it.
- **A summary's thumbnail from the Live decode** (C-111, queue item 5): a summary picture's Live
  decode also resizes its pixels into the thumbnail the summary will need, kept unsent
  (`Entry::thumb_ready`) and sent when the card is let go — no second decode of the bytes.
  `image::thumb_from`, `ImageStats::{thumbs_decoded, thumbs_from_live}`; the load scenario
  `thumbs_from_live`.

Round 7 figures — thumbnails from the Live decode (the measuring lock, 17:10, quiet by
`wait-quiet.sh` with other workstreams' rustc at idle priority capped to a core by the hold, load
8.9–9.9, CPU mean 2.0–2.5 GHz powersave, GPU busy 7 %, package 94–100 °C; fast profile, built from
f84b3bc0 (`load.tree`); one process, three runs; raw output and ambient in
`target/next-content/measure/thumbs-20261126-1709/`):

| What | Figure (median, spread of three) |
| --- | --- |
| 200 picture cards of 320 × 180 built at zoom 1, zoomed out and let go | 4.3 µs of Content time per card (4.0–4.3); 200 thumbnails sent from the Live decode, 0 decoded, 200 summaries drawing the picture |
| A worker's thumbnail of 108 × 81 from a 2048 × 1536 JPEG photo | decoded from the bytes 32.6 ms (30.1–32.8); made from its Live version (512 × 384) 0.77 ms (0.77–1.30) |
| The same from a 320 × 240 PNG | decoded 821 µs (778–913); from the Live version (320 × 240) 421 µs (378–496) |
| For reference, never-built summaries (`summary_pictures`, unchanged) | a thumbnail landing 14.9 µs of Content time (14.0–15.7); a worker's decode 908 µs (842–999) |
- **In lince-workspace and controls, under main's one-off (Elements paused):** flat and 3D from
  the interface (EL-48), the picker's last folders across restarts (EL-49), a refused command's
  reason as a notice that goes by itself (EL-50), and the two flaky idle checks of its
  `null_stage.rs` found — a test start-up race, behind which the Stage composed a frame for a
  hidden element's released rows (fixed by render, DR-68); see `crates/workspace/HANDOFF.md`.

Round 7 tests: content 47 unit, protocol 33 (new: a timer, a field's text runs), the rest
unchanged; all pass.

## Round 6 (2026-11-26): what was added

- **The tutorial's gate** (C-105; stage DS-52, TU26–TU28): `World::gate(Some(list))` sends
  `ShellRequest::Gate` only when the list changes; `World::set_navigates` / `Handlers::navigates`
  publish `hit_flags::NAVIGATE`. Content's own side of the gate: Tab inside an element
  (`focus_order`) and `FocusEnter` visit only what it allows; the focus leaves, and `set_focus`
  refuses, what it does not; assistive technology cannot click, focus or type into such a control;
  an element listed by one control takes no keys at its root; a popup opened from an allowed
  control is listed with it while it is open. `World::{gated, gate_allows, gate_lists}`.
- **A drag into a program ends when the program finishes** (C-106; shell's DS-65,
  `UiEvent::DragOutFinished`): `DragEnd::{Cancelled, Copied, Moved, Canvas}` (`Elsewhere` became
  `Cancelled`); `DragOffer::moving()` allows a move; the control's `DragEndFn` removes what it
  offered on `Moved`; a Move for a copy-only offer counts as a copy. No built-in offers a move.
- **A picture card's summary shows its picture** (C-107, queue item 6): an item whose root shows a
  picture filling it does so by itself; a component names one with `World::summary_picture(item,
  source, max_bytes, fit)` or `summary_picture_key` (needed for an item drawn as a summary before
  it was ever built). The Live version while one is at hand, else a thumbnail decoded on the
  workers at the box's size at the Live threshold (0.45), at most 128 px on its longer side; a
  band of constant screen height behind the title; the clip rounded, and made again on a resize.
- **An editor saves the file it shows** (C-108): `Components::settings` answers `Kind::Editor` with
  the picked file's grant source and no text; declared again, the editor reads the file through
  the grant (`editor::is_file_source`); Ctrl+O asks with `keep: true`. Waits for the Program to
  save components' settings and the Backend to persist grants.
- **Clippy clean** over content, components, controls and lince-workspace (`--all-targets
  --no-deps`).
- **In lince-workspace and controls, under main's one-off (Elements paused):** EL-43–EL-46 (the
  tutorial's gate, `TutorialOp::Start`, Overview's close, programs not responding); see
  `crates/workspace/HANDOFF.md`.

Round 6 tests: content 47 unit, protocol 31 (new: the gate, a program finishing a drop), images 6
(new: a picture card's summary, a summary's picture by source), null_stage 5 (new: content moved
into a program window removed, a copy left), term 19 and the rest; components 16 unit and the rest
(2 ignored measurements); all pass.

Round 6 figures — the summary thumbnails (the measuring lock, 15:30–15:33, quiet by
`wait-quiet.sh`, one other workstream's rustc at idle priority capped to a core by the hold, load
4.1–5.9, CPU 2.4 GHz mean powersave, GPU busy 8.7 %; three runs each; raw runs, ambient and tree
records in `target/next-content/measure/summary-20261126-1528/`):

| What | Figure |
| --- | --- |
| Content, fast profile, stage double (`load summary_pictures`; `load.tree`: HEAD 26cb1aeb, content and components clean): 200 picture cards of 320 × 180 at zoom 0.36, never built | a summary with the title only 2.3–2.5 µs per card; naming its picture (band, picture pending, fetch asked) 1.6–1.9 µs; each thumbnail landing (bytes applied, decode asked, thumbnail sent, summary encoded again) 14.9–18.9 µs, all 200 in 84–105 ms wall on two workers; a summary encoded again with its thumbnail resident median 1.5–1.6 µs; a worker's decode of a 320 × 240 PNG into its 108 × 81 thumbnail 796–872 µs; 45.6 KiB resident per card (texture and mips), no bytes kept |
| The same machine, `pictures_landing` for comparison (200 Live pictures of 84 × 63) | 22.4–29.5 µs of Content time per landed picture, 93–108 ms wall |
| GPU, the Stage's proof (render's clean snapshot of a0be67e7, `stage-proof-dr61` copied to `target/next-content/bins/`, with its tree record), headless 1920 × 1080 busy output and a 1366 × 768 idle one, 1,000 cards and 2,000 links, a pan at 600 px/s, paced at 60 Hz, 15 s, under `hang-watch.sh` | zoom 0.36, summaries with titles only (`pan --zoom 0.36`): GPU per frame p50 1.358 ms [1.354–1.359], p95 4.18 [3.97–4.30], p99 4.60 [4.34–4.63]; Stage compose CPU p50 0.35 ms; 892–896 of 900 frames on time, never two late in a row |
| | zoom 0.36, every summary showing one of 200 distinct pictures of 128² (`images --zoom 0.36 --pictures 200:128`; 146 in view): GPU p50 1.672 ms [1.672–1.682] (+0.31 ms), p95 4.86 [4.80–4.94], p99 5.46 [5.21–5.69]; Stage compose CPU p50 0.40 ms; 892–896 of 900 on time (the same late frames as titles only: the GPU's clock at 150 MHz at those fences, DR-53), never two late in a row |

The proof's stand-in Content draws its picture under the title (`standin/content.rs`), where
Content draws it inside the whole frame with a band behind the title: one opaque and one
translucent rect more per card, a small share of the 0.6 M more fragments per frame.

## Round 5 (2026-11-26): what was added

- **For Elements** (C-93, C-94, C-98): the file picker as components ask for it
  (`World::set_file_picker` with a `PickerOpener`, `pick_file`, `file_picked`,
  `file_picker_closed`; the requester hears `ShellEvent::FileGranted` / `FileRefused`,
  "Cancelled" when the picker closes without a pick); `Handlers::pick` published as
  `hit_flags::PICK` only on an open picker; `World::highlight`, `hide_tooltip`,
  `scroll_into_view(n, margin)`; `vocab` re-exports of `FileGrant`, `FileMode`, `FileScope` and
  the drag types; keys nothing focused used reach the item root's handlers.
- **The terminal's encoding** (C-95, C-96): one chunk per view lists the glyphs (rows list none;
  the Stage's per-patch ensure stops walking 60 lists); rows measured on the emulator's thread
  at publication (extent, backgrounds, underlines) so the take copies and the encoding reads
  only what draws, plain rows skip two passes; a plain ASCII cell is one 16-byte load of its
  prim's first four words. Back to back a full flood screen went from 55–60 to 22–26 µs, at
  60 Hz from 103–109 to 48–64 µs (figures below).
- **Drag out** (C-97): `World::drag_out(node, offer, end)`; after 5 px the offer is built and
  `ShellRequest::DragOut` sent; `DragOutEnded` reaches the control (`DragEnd`) and a canvas drop
  reaches every component (`ShellEvent::Dropped`). The Record card's title drags the card out as text.
- **The editor opens a picked file** (C-99): Ctrl+O, the grant's source through
  `DocStore::open_file`, the item rebuilt with `World::set_builder`.
- **A contact's packages in the Organ library** (C-100): the catalogue, a package's manifest
  with what it asks for shown first, Receive after that.
- **Bold and italic as faces** (C-101): `text::Faces` on a text node (`World::set_text_faces`),
  the word path and Parley's; Markdown's strong, emphasis, headings and table heads; a
  terminal's bold and italic cells (`CellTable::faces` from `styled_face`). The Program
  must load Lato Bold, Italic and Bold Italic (asked of main); without them nothing changes.
- **The picker's safety** (C-102): `set_file_picker` returns a `PickerKey`;
  `file_picked_with(&key, ..)` is the only way to hand a choice over; assistive clicks reach
  `Txn::access` from Content's core only (DS-47).
- **Program windows in the selection** (C-103): `ShellEvent::Selection` / `DeleteRequest` carry
  `windows`; `World::close_windows`.
- **Builds nearest the centre, on the real Stage**: a burst of 45 cards is built from the view's
  centre outwards (content `null_stage`).
- **A refused Stage command** (C-104): `ShellEvent::CommandRefused { command, reason }`.
- **In lince-workspace, under main's one-offs while Elements was paused** (34eaa25d, 04b00fe1):
  program windows in the edit panel's selection and the deletion dialog (`Model::windows`,
  `selection_windows`; Delete closes them with `World::close_windows`); Group, Ungroup and Detach
  buttons with the refusal's reason. Noted in `crates/workspace/HANDOFF.md`.
- **Under main's one-off for Stage · shell (26 November; stage DS-54, DS-58)**, in `content.rs`
  and `world.rs`: `Tab` past an item's last focusable control (`Shift+Tab` past its first) reports
  `Txn::tab_out { item, back, seq }` instead of wrapping, and the Stage moves the keyboard to the
  next element in reading order; a modal item still wraps (`World::modal` keeps `World::modals`).
  `UiEvent::FocusEnter { item, from_end }` focuses the first control of `focus_order(item)`, or the
  last, by keyboard. `UiEvent::WorkspaceShown` is forwarded as `ShellEvent::WorkspaceShown { output,
  workspace }` for the components' model. Tested on the Stage (`crates/stage/tests/tab_null.rs`);
  content's own tests unchanged.

Round 5 tests: content 47 unit, files 6, markdown 3, null_stage 4 (the real Stage: the terminal,
drag out, nearest-centre builds), protocol 29, term 19 and the rest; components 16 unit, editor
9, organ 2 and the rest (2 ignored measurements); all pass.

Round 5 figures (the measuring lock, fast profile, reference machine at rest — load 0.5–1.0,
package 52–64 °C, CPU 0.4–1.4 GHz powersave idle — round-robin before/after, three runs each;
`target/next-content/measure/term-20261126-0351.txt`, `term-wide-20261126-0352.txt`):

| What | Before (0741af80 + picker) | After |
| --- | --- | --- |
| Flood, ~60-character lines at 60 Hz (`terminal flood`) | median 102.7–109.4 µs per take (take 19.1–20.3, encoding 78.9–83.3) | median 47.6–63.6 µs (take 13.3–16.7, encoding 30.1–40.5); with an arena written by copies as the GPU Stage writes: 53.3–56.7 µs |
| Full screens back to back (`terminal encode`) | median 55.4–60.1 µs (encoding 50.3–54.5) | 21.8–25.8 µs (encoding 19.4–23.3); copying arena 19.1–19.7 µs |
| One line printed at a time | median 8.1–27.6 µs | 7.5–17.4 µs |
| Idle for a second | 0 publications, 0 takes, no work | the same |
| Full-width rows, 12,780 cells of text, at 60 Hz (`LINCE_TERM_WIDE=1`) | — | median 90.6–104.4 µs (take 16.3–19.3, encoding 71.3–78.6), `05b` §8's budget ~120; copying arena 70.2–101.8 µs; back to back 53.6–58.4 µs |

## Round 4 (2026-11-26): what was added

- **The terminal's basics** (C-81–C-84): the grid follows the view's box (`World::terminal_on_size`;
  the component resizes its session, the program is told through the pseudo-terminal); the history
  (10,000 lines, shared `Line`s) the Stage scrolls back through — history rows exist only while
  scrolled back, so a flood or a prompt pays nothing for it; new lines, a key and a paste come
  back to the end; Shift+Page Up/Down scroll 10 lines; clusters (combining marks, variation
  selectors, zero-width joins) are one cell shaped once per view; the emulator keeps the
  alternate screen apart and erases the history on `CSI 3 J`.
- **Chunk ranges by size class** (C-85): constant-time allocation and return of the ranges every
  re-encode takes and gives back.
- **CC11–CC13 of compositions**: a composition's own isolating Area (C-86, with the one-off wire
  edit `AreaDef::immunity`); `World::poster()` and custom Castles' model and library (C-89; the
  Program does the files); the Organ library of Sand components (C-91; saving waits for the
  Backend's allowlisted `create-record`, packages for its `SandPackage` operations).
- **Markdown blocks** (C-88): card descriptions as blocks; `card::body_document` for long bodies.
- **The editor**: the columns follow the caret (C-87); find with Ctrl+F on a worker (C-90);
  saving a granted file, guarded by the hash of what was read (C-92, the Backend's shapes).
- Also: `World::item_size` (tracked), `World::set_ext`/`ext`, `World::mono_face` (the Program sets
  its monospace face), `World::rich_label`, `World::mono_label`, `World::scroll_tos` for plain
  scroll nodes.

## State (2026-11-25, round 3; round 4 above)

Built and tested: everything in the table above, the four components, the real-Stage input path
(keys, input method, resize, pointer, wheel), placements on the real Stage (Grid, Groups, Graph
through Dynamics), Dynamics' rule writes and Area status, the bus change (actions, receipts as
tracked states, fetches), the interface-control items (commands, shell events, roles, the focus
ring, element APIs, picker paint), elements Content declares itself (item blocks, `declare`,
`pin`, `fill`, `set_layer`, `camera`), builds scheduled newest-first and gathered into fewer
transactions with a promotion dwell for moving demands only, pictures, colour spans, the code
view, jobs, copy and paste for any node, value controls and tooltips for the Stage to move and
place, the terminal (published screens, taken at the Stage's frame callback, rows drawn from
cells: C-74–C-76); in components the code editor, the terminal (a VT emulator per session) and
user-authored compositions (checked on a worker, compiled, built as rows; one hears the boards'
calendar and drives another on the real Stage).
129 tests and 2 ignored (`cargo test -p lince-content -p lince-components`; the ignored ones are
measurements).

Measured (the measuring lock, reference machine, debug of the content crates unless said):

| What | Figure | Conditions |
| --- | --- | --- |
| Build one template card | median 22.4 µs Content time (spread 5.5) | 200 cards from one template, `examples/headless --measure`, 03:13 |
| One keystroke in a field | median 27.2 µs, p95 39.2 µs | the same run |
| 20,000-row list | 76 rows exist; 1,975 rebinds from the pool; no blank frame | the same run |
| 1,000-card relation view | median 5.81 ms Content time (spread 3.65) | `components/examples/measure`, scale 0.45, 168 built, 10:00 |
| A typed edit reaching N cards | 29.6 / 67.3 / 437.5 µs per key for 1 / 10 / 100 cards | the same run |
| 20,000-row list, 400 wheel steps of 240 px | median 119–124 µs, p95 160–174 µs per step (was 257–290 and 315–520 before C-64); 40 computations per step; 91 rows exist, no blank frame | `examples/load`, fast profile, the lock, 22:50; three runs; ambient load 7.5 (the desktop's own programs), governor powersave |
| 5,000-paragraph document read upward | median 0.3–0.4 µs, p95 268–427 µs per step; 764 anchoring corrections | the same run |
| Typing into a field, 1 item live / 1,001 items live | median 39–43 µs / 41–42 µs per key, p95 69–73 µs; 1 computation per key; of a turn, publish 11–12 µs, the rest under 1 µs; the remainder is the field's own editing | the same run (with 1,001 items it was 54–56 µs before C-63) |
| 1,000 cards on a zoom sweep, 100 steps | median 2.8–3.0 µs, p95 21–30 µs per step, the step that builds the most 3.1 ms; 357 built, 0 released | the same run |
| Memory per live template card | 5.6 KB (two properties; 3 signals per card) | the same run |
| Code editor, 400,000 lines | 113–121 µs per keystroke (p95 178–199), 1 line read; a line break 214–246 µs; a one-line scroll 0.2 µs; a jump 321–780 µs; the syntax worker 29–57 µs per keystroke, off the thread | `examples/load`, fast, the lock, 19:29 (after C-71) |
| A composition hearing "Date selected" and driving another | 6.5–12.2 µs per event, both answering; the two documents checked and compiled on a worker in 8.5–16 µs; 8.6 KB per counter composition | the same run |
| An item of 50 parts built | a built-in template 46–53 µs, a composition 55–64 µs (about 1.2×) | the same run |
| 200 pictures by source landing at once (`World::image_source`; one item, 20 × 10 at 84 × 63; 320 × 240 PNGs) | median 22.5–23.0 µs of Content time per landed picture, from the answer to the decoded version sent and drawn; all 200 sent in 86–90 ms; decoding on two workers | `examples/load pictures_landing`, fast profile, the lock, 22:42; three runs; rustc on about one core, load 2.6–2.8, CPU 2.5–2.9 GHz, GPU busy under 1 %, package 94–99 °C |
| Typing in a field with a turn-end hook set, and without | median 33.4–37.8 µs (p95 57.3–63.4) with, 35.2–38.5 µs (p95 56.7–64.8) without, per key | the same run |
| A terminal of 213 × 60 flooded for a second (the double answers frames at 60 Hz) | 58 takes (one per vblank); median 190–193 µs, p95 206–234 µs, max 708–870 µs of Content time per take (take and layout 25–26 µs, encoding and publication 161–164 µs), every row new each take; the program at 30–33 MiB/s. Was 116–120 reads at 2.4–3.0 ms (p95 7.6–14.5 ms) | `examples/load terminal`, fast profile, the lock, 21:12; three runs; measured while others compiled (wait-quiet found no quiet 30 s in 10 min; rustc at about six threads, load 6.5–9.1, CPU 2.8–2.9 GHz powersave, GPU busy 8–12 %, package 93–94 °C) |
| The same terminal idle at its prompt for a second | 0 publications, 0 takes, Content had work at 0 of ~1,000 checks | the same run |
| One line printed at a time (a one-line scroll) | median 19.0–20.5 µs, p95 22.6–26.1 µs, max 38.3–50.7 µs of Content time per take, frames answered at once; 2 rows copied (the new one and the cursor's) and 58 moved per take | the same run |
| Key to echo on screen, through the real Stage and Content's loop (an echo thread in place of the program and its pseudo-terminal) | 60 Hz each key just after a vblank: p50 16.7 ms, p95 16.7 ms, mean 16.7 ms; 60 Hz keys at random phases: p50 12.1 ms, p95 20.2 ms, mean 12.2 ms; 144 Hz each key just after a vblank: p50 6.9 ms, p95 7.6 ms, mean 7.0 ms; 144 Hz keys at random phases: p50 6.1 ms, p95 10.5 ms, mean 6.3 ms (a period is 16.7 / 6.9 ms) | `null_stage terminal_echo_latency`, fast profile, null host, the same lock; 150 keys per mode, one run each |
| A flood on the real Stage at 60 Hz, Content's real loop | 158,180 lines in a second made 116 transactions (a take and the next frame's request per vblank); at rest Content woke 0 times in 500 ms | `content null_stage a_terminal_is_taken…`, fast profile, the same lock |
| 1,000-card relation view on the real Stage and Dynamics, over 40 s | plain queue: 207 items built, 85 released, 345 turns, 104 ms busy; newest-first, gathered, 100 ms promotion dwell: 70 built, 0 released, 282 turns, 180 ms busy (busy time is noisy here); transactions stop within the first seconds after the dwell, while the Stage still composes 200+ frames/s at 40 s (the layout keeps moving) | debug, null host, `relation_view_timeline`, loaded machine, 21:25 (not under the lock) |

## Uncommitted or half-done

Round 9: see the round's commits (049434c3, aa0fd996, 06df85f9 and the hand-off commits).

Round 8: see the round's commits; not built: read-only text and the code view as text runs
(C-110's rest), compositions on the template path, the text components, the picker's name field.

Round 7: nothing uncommitted at the last commit. Not built: a built-in that offers a move (C-106);
read-only text and the code view as text runs (C-110); compositions on the template path; the
text components.

Round 6: nothing uncommitted at the last commit. Not built: narrowing `World::shell`; a built-in
that offers a move (C-106); the Program naming its never-built picture items' summary pictures
(`World::summary_picture`, told to the Program).

Round 5: see the last commit's message; the HANDOFF is committed with it. Not built yet: the
real-Stage nearest-centre test; `Components::settings` for an editor showing a picked file; removing
content at a drag-out's move end (`DragOutEnded` does not say whether the program took a copy or
a move); narrowing `World::shell` (pub: built-in code that depends on `lince-wire` —
the Program — can push any request; component crates cannot name `ShellRequest`).

Round 4: nothing uncommitted at the last commit.

Round 4 figures (the measuring lock; fast profile; reference machine under heavy load from
other workstreams' builds — wait-quiet found no quiet 30 s in 10 min — rustc at about five
threads, load 13.4–14.6, CPU 2.9 GHz powersave, package 93 °C; three runs each):

| What | Figure |
| --- | --- |
| A terminal of 213 × 60 flooded for a second (`examples/terminal flood`: a feeder thread plays the emulator, ~0.9 million lines a second, the double answers frames at 60 Hz) | 58 takes; median 175.9–178.6 µs, p95 195.7–223.7 µs of Content time per take (take and layout 24.5–26.9 µs; encoding and publication 146.0–147.9 µs, p95 161.5–189.0); 60 rows copied per take; the history full at 10,000 lines, 0 history rows made. Round 3: 190–193 µs, encoding 161–164 µs, under load 6.5–9.1 |
| One line printed at a time | median 20.7–20.8 µs, p95 24.9–25.6 µs per take; 1 row copied, 59 moved |
| The same terminal idle for a second | 0 publications, 0 takes, Content had work at 0 of ~1,000 checks |
| A Markdown document of 2,000 blocks (132 KB) as a measured list (`load markdown_document`) | cut in 2.3–5.0 ms (a worker's part); shown in 0.9–1.6 ms of Content time; read upward, 300 steps of 240 px: median 0.3–0.5 µs, p95 299–491 µs per step, 74 rows exist; an edit off screen: 71–118 µs, no row made again |
| 1,000 cards showing a Markdown description (6 blocks each; `load markdown_cards`) | median 42.6–65.7 µs, p95 76.7–87.5 µs of Content time per card built; 22.9 KB per card |

Round 3's notes:

- **Images** are in (C-62); their bytes come from `World::image_from_bytes`, or from
  `World::image_source` (`Request::Fetch`, which the Backend's adapter answers).
  Pictures get sharper on zoom now that the Stage sends `Demand` on a scale change within a
  level (994c321c, with render's one-line change).
- **The code view** (C-67) and **the editor** (C-70) are in. Not yet: horizontal scrolling of a
  long line (the view lays out only the columns `code_columns` names; the editor does not move
  them with the caret yet), drag to select, find and replace, saving (the editor holds the text;
  writing a file waits for a Backend request), language servers.
- **Markdown blocks**: a parser into blocks with stable ids is drafted outside the tree (not
  landed); colour spans (C-66) are in, so it can.

## How to build, test and measure

Always through the shared guard, inside the dev shell (07-workstreams §3–4):

```sh
nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-content CARGO_BUILD_JOBS=2 \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh content test -p lince-content -p lince-components
# lint (dependencies' working trees may not lint clean):
... cargo-guarded.sh content clippy -p lince-content -p lince-components --all-targets --no-deps
# the demo and the card/keystroke figures:
... cargo-guarded.sh content run -p lince-content --example headless --profile fast -- --measure
# the relation view and typed-edit figures:
... cargo-guarded.sh content run -p lince-components --example measure --profile fast
# the relation view's timeline on the real Stage with the real Dynamics thread:
... cargo-guarded.sh content test -p lince-components --test null_stage relation_view_timeline -- --ignored --nocapture
# the terminal: flood, idle, one-line scroll (the double), and key to echo on the real Stage:
... cargo-guarded.sh content run -p lince-components --example load --profile fast -- terminal
... cargo-guarded.sh content test -p lince-components --test null_stage --profile fast --no-run
#   then, inside the dev shell (the Stage links libxkbcommon), under the lock:
#   LINCE_HZ=60 <that binary> --ignored --nocapture --test-threads=1 terminal_echo_latency
```

`load [name…]` runs only the scenarios whose names contain one of the words (round 4 added
`markdown_document` and `markdown_cards`; round 9 `composition_twin` — the Day counter as a
built-in and as a composition at 1, 100 and 1,000 instances — and `access_text`, read-only text
runs with and without a client; `load composition` runs the three composition scenarios).

```sh
# the terminal's take and encoding on the Content thread, a feeder thread playing the emulator
# (no components crate, so it builds while a dev-dependency of components does not):
... cargo-guarded.sh content run -p lince-content --profile fast --example terminal [flood|line|idle|encode]
#   encode: full screens back to back, no pacing (for perf); LINCE_TERM_SECS=<s> sets how long
#   flood and encode run; LINCE_TERM_WIDE=1 prints text across the whole row (12,780 cells);
#   LINCE_TERM_COPY=1 writes the arena by copies, as the GPU Stage does (the double's
#   PlainBlock stores word by word, for its readers)
# a profile of the Content thread (perf is in the nix store; paranoid 2 allows user cycles,
# not LBR):
#   run-guarded.sh content /nix/store/*-perf-linux-7.3.4/bin/perf record -e cycles:u -F 25000 \
#     -o target/next-content/tmp/perf/x.data target/next-content/fast/examples/terminal encode
#   perf report -i ... --sort sym (with --tid <main thread> for flood, which has a feeder)
```

The before/after binaries and the tree each was built from are kept in
`target/next-content/measure/` (`terminal-before`, `terminal-after`, `*.tree`).

Measuring: take `target/.measuring.lock` with `workstream=content <ISO time> <what>`, wait with
`tools/wait-quiet.sh content`, run three times, report median and spread with the conditions.

The real-Stage tests build `lince-stage` (a dev-dependency); when the Stage's working tree does
not compile, every test target here waits for it.

## Public API and neighbours

Components use `lince_content::world::World` and `lince_content::vocab` only (PORTING.md lists the
calls). For the Program: `World::on_turn_end(Rc<dyn Fn(&mut World)>)` runs once at the end of a
turn in which component code ran, before layout and publication, never at rest;
`World::remove(items)` frees the rows (an owner's cards' too) and sends `ShellRequest::Remove`;
`World::stage_command(command)`; `ShellEvent::Selection` (C-78). Components:
`World::image_source(parent, l, v, source, max_bytes, fit)` shows a picture fetched once per source
(C-79). Content depends on `lince-wire` (the contract with the Stage and Dynamics), Parley,
swash and AccessKit. Dev-dependencies: `lince-stage` (the null host), `lince-dynamics` (the
real Dynamics thread in tests). Consumers: `crates/interface` (the Program: `Components`, the bus,
`Content::run`), `crates/boards`, `crates/controls` and the other component crates.

Round 9 additions: `template::{TemplateLogic, Click}`, `SlotProp::Computed`,
`TemplateDef::{computed_text, on_logic_click, listen, part, logic, semantics, event_name}`,
`Template::{listens, parts, logic, record}`, `Instance::{locals, scope}` (`record` is an
`Option` now), `World::{local, instance_item}`, `RtExt::{listen_bind, on_cleanup_fn}`,
`reactive::ListenBindFn`, `PerItem::within` (C-116); `TextSys::{access_runs, mono_access_runs}`,
`TextStats::access_runs`, `text::MAX_ACCESS_CHARS` (C-117). Components: `composition::Program::
run_with`; `composition::composition(compiled)` compiles its template at its first build.

Round 7 additions: `World::{after, cancel_timer, next_timer, run_timers}`, `world::TimerId`
(C-109); `Field::{access_runs, select_from_access}` (C-110); `image::thumb_from`,
`Entry::thumb_ready`, `ImageStats::{thumbs_decoded, thumbs_from_live}` (C-111). Narrowed:
`World::shell` is `pub(crate)` (C-112).

Round 6 additions: `World::{gate, gated, gate_allows, gate_lists, set_navigates}`,
`Handlers::navigates`; `drag::DragEnd::{Cancelled, Copied, Moved}`, `DragOffer::moving`;
`World::{summary_picture, summary_picture_key}`, `image::{THUMB_LIVE_SCALE, THUMB_MAX_SIDE,
thumb_size, decode_thumb}`, `Entry::{thumb, thumb_users, ..}`, `Images::summaries`.

Round 5 additions: `files::{PickerAsk, PickerOpener, CANCELLED, NO_PICKER}`,
`World::set_file_picker`, `pick_file`, `file_picked`, `file_picker_closed`,
`ShellEvent::{FileGranted, FileRefused, Dropped}`, `Handlers::{pick, drag_out, drag_end}`;
`drag::{DragOffer, DragOutFn, DragEnd, DragEndFn, DRAG_TRAVEL}`, `World::drag_out`;
`World::highlight`, `hide_tooltip`, `scroll_into_view`, `set_builder`; `term::RowMeta`,
`Grid::row_meta`; `CellTable::plain_prim`, `glyph_count`, `list_glyphs`; the double's
`glyph_lists`. Components: `editor::editor_in`, `Syntax::for_name`, `Doc::syntax`,
`Doc::shown_in`; `organ::{PACKAGES, PACKAGE_FIELDS, MANIFEST_FIELDS, package_query,
receive_action, asks_for}`, `Organ::{show_package, receive, package}`; `card::card_text`.

Round 4 additions: `World::terminal_on_size`, `term_follow`, `term_scroll_lines` (terminals);
`World::poster()` → `jobs::Poster` (work posted from other threads, run in the next turn);
`World::set_ext` / `ext::<T>()`; `World::item_size(item)` (tracked); `World::mono_face`;
`World::markdown`, `markdown_list`, `md_block`, `rich_label`, `mono_label` (`content::markdown`);
`World::code_reveal_col`, `code_first_col`; `World::save_file`, `on_saved`, `bus::file_stamp`,
`Request::SaveFile`, `Receipt::Saved`, `SaveOutcome`; the double's `areas_of`. Tests: content 46
unit, 17 terminal, 2 Markdown, 25 protocol and the rest; components 16 unit and 47 in its test
files (2 ignored).

## Open questions and known issues

- A 1,000-card relation view does not come to rest within 40 s on the null Stage in a debug
  build: there `lince-dynamics`, rapier and parry run at opt-level 0, so the physics thread
  cannot keep 120 Hz and cooling stretches in wall time, and Dynamics found an island of about
  935 touching cards that never sleeps (being fixed there). Time that test with the Program's
  overrides (`--config profile.dev.package.lince-dynamics.opt-level=3`, the same for rapier3d
  and parry3d) or the fast profile, and say so with the figures.
- The Program still adds Protein Areas with `add_item`; the one-line move to `Components::declare`
  makes an Area seen only as a summary place its cards.
- `UiEvent::Demand` carries no distance: "nearest the view's centre first" relies on the
  Stage's order of demand events (asked of Stage · shell).
- A released item publishes an empty hit map; below Live the Stage hits an item over its whole
  box when its map is empty (DS-28 as amended in b38a37d8), so released cards can be picked up.
- The terminal: within `05b` §8's ~120 µs per full screen at rest after round 5 (a full-width
  flood 91–104 µs, take 16–19); under heavy load from other workstreams' builds the same take
  runs about 1.8× longer (cold caches, the feeder sharing a core). What is left is mostly the
  glyph prims themselves (32 bytes each, one per drawing cell) and the copy into the arena;
  writing prims straight into the arena (no scratch buffer) needs a `BlockMemory` that lends
  its slice, a wire change. Key to echo on
  screen averages about 0.7 of a period at 60 Hz (keys at random phases) and one period for a
  key just after a vblank: the Stage's latch lead is part of it (DS-34). Combining marks are
  dropped by the emulator (a cluster cell, shaped once and cached, is not built); the grid does
  not follow the item's size yet (`Session::resize` exists; nothing calls it on `Configure`); no
  scrollback (`05k`: the Stage owns scrolling back).

## Next steps, in order (after round 11, 2026-11-28)

1. Run the suites named in round 11's section above (nothing was run after the last edits), and
   measure the field under the lock (`load field_long`, Records' `measure`).
2. The performance items of round 11 that are not done (above): runs from the word path, a label
   layout that resumes, a composition's template released, a long paragraph's cost.
3. The parked items (above), when the owner opens them again.

## Next steps after round 10 (kept for reference)

Round 10 did the queue's items 1–5 (C-122 runs, C-123 list steps, C-124 kept rows, C-125 field
undo, C-126 recut, C-127 pasted pictures, C-128 streamed blocks) and C-129 (input in order), C-130
(test protocol without runs). The components are using them: Life's Karma Simulation on runs (the
Program's adapter `runs.rs`, P-76), Records' one-line fields on `hold_field_history` and its
description on `recut`, Boards' threads on `md_block_update`/`md_block_owned`/`recut`.

1. **Shell's wire, as it lands** (agreed this round): `ShellRequest::Paste { item, seq, mimes }`
   with the Stage's clipboard glue (shell makes the mechanical edits in `world.rs`/`harness.rs`;
   afterwards the double may read the request's `mimes` instead of `World::paste_mimes`);
   `ShellRequest::CardAnchors { owner, points: Vec<CardPoint { key, at, colour }> }` and
   `AnchoredLayout.node` as a slot filled from a node handle like `Preview.slot` — add
   `World::card_anchors(owner, node, points)`; the primary selection (`SetPrimary { id, mimes }`,
   `PastePrimary { item, seq, mimes }`): a field whose selection becomes non-empty offers it, a
   middle press in a field pastes it.
2. **A label layout that resumes at its last line when its text only grew** (item 5's rest,
   Boards' first ask): the streamed update is 35 µs median now, of which the label's whole layout is
   14–22 µs for a long paragraph; keep the last line's first byte and the state there in
   `TextLayout`, re-lay from it (word path only; Parley texts as before).
3. **C-117's follow-up:** keep a label's Parley layout for its runs while a screen reader is
   attached (each changed label is laid out twice today, about 12 µs more; C-130 took it out of
   the test protocol's figures only).
4. **C-116's follow-up:** release a composition's template when no item uses it.
5. The Protein Area through `Components::declare` (open question below); a cache of cuts shared by two
   views of one body (low value since C-126).

6. **Links in Markdown that can be opened** (Records' request, DE30–DE34, DE57; ac14b0ebcdb3e1b1f,
   27 November): keep each link span's target in `Block` (a `links` list beside `spans`); a link
   callback beside `on_task` (`LinkFn = Rc<dyn Fn(&mut World, &Block, &str)>`; a primary press on a
   link's text calls it, a press elsewhere in the paragraph is not taken); one Tab stop per link
   with role link, its target as its name, Enter opening it; accent colour and an underline; the
   product's forms `[[target]]`, `[[Title|target]]`, `@slug` (not inside code or escaped text, not
   after a letter, digit or `_`); `![[target]]` as a block of its own (`BlockKind` with the target)
   whose rows the host builds (a transclusion). Prefer adding hooks in a struct over changing
   `md_block`'s signature (Boards, Records and the card call it).

## Next steps, in order (after round 9, 2026-11-26; the owner's priority: interface speed first)

1. **The text components: done.** The phrase comes from round 2's plan ("the text components, the code
   buffer and the terminal grid"): the text-based components — the code editor, the terminal and
   Markdown — all built in rounds 3–5 (main, round 9).
2. ~~Overview's edge scrolling driven by the Stage's drag between previews~~ (done in round 10 by
   shell under main's one-off: stage DS-81, `World::preview_drag`, above).
3. Smaller, from C-116/C-117: release a composition's template when no item uses it (today one
   per distinct document a session shows); keep a label's Parley layout for its runs, so a
   document read with a screen reader attached does not lay out each entering block twice (about
   0.35 ms more per 240 px step with a client).
4. The picker's name field: **done** in round 9 (C-121, lince-workspace EL-54). The Program
   registers `FileGrants::set_on_created` and keeps a created file's grant read-write across
   restarts (48c1d167, its P-65).
4. Overview (its previews are live: the Program sets `Model::overview_spaces` since 849ece69); edge
   scrolling while dragging an item (OV33) on the Content-owned group offset — a Stage animation
   would need a Stage scroller shared by two elements, else Content steps the group once a frame
   only while the pointer is in the band; a hover highlight would need hover events from the
   Stage.

## Next steps after round 8 (kept for reference)

1. Read-only text and the code view's lines as text runs (done in round 9, C-117).
2. Compositions on the template path (done in round 9, C-116), then the text components.
3. The picker's name field: blocked on a create-only grant.
4. Overview: edge scrolling, a hover highlight (round 9's queue).

## Next steps after round 7 (kept for reference)

1. Compositions on the template path (about 1.2× a built-in today: compile a composition into
   the `template` module's form so it builds as a built-in does); the text components.
2. Read-only text (paragraphs, Markdown blocks) and the code view's lines as text runs (C-110's
   rest), so a screen reader moves through documents by character and word.
3. Smaller: a built-in that offers a move where nothing can be lost (a field's selected text
   dragged into a program, removed on `Moved`, undoable: C-106); the Program saving components'
   settings (`Components::settings`, C-108) and naming never-built picture items' summary pictures
   (`World::summary_picture`).

Done in round 7 from the round-6 list: inline text boxes for fields (C-110), the picker's last
folders (lince-workspace EL-49), a summary thumbnail from the Live decode (C-111), narrowing
`World::shell` (C-112).

## Next steps after round 6 (kept for reference)

1. Inline text boxes in the accessibility tree; compositions on the template path (about 1.2×
   a built-in); the text components.
2. Smaller: the Program saving components' settings (`Components::settings`, now also an editor's picked
   file, C-108); the picker's last folders across restarts (lince-workspace, EL-47); a summary
   thumbnail from the Live decode (one decode instead of two when a card is let go: the worker
   could resize the decoded Live pixels).

## Next steps after round 5 (kept for reference)

1. The summary chunk's look (done, C-107); inline text boxes in the accessibility tree; the text
   components; compositions on the template path (about 1.2× a built-in).
2. Smaller: the editor's picked file in `Components::settings`; the Stage could ensure an item's text
   once per transaction instead of once per patched chunk (render's; told to main).

The round-4 list follows for reference (items 1, 2 and 6 are done in round 5).

## Next steps after round 4 (kept for reference)

1. **The terminal's encoding** (146–148 µs of a 176–179 µs flood take, loaded machine, against
   `05b` §8's ~120 µs). Profile `examples/terminal flood` first (`perf record` through
   `run-guarded.sh`; perf is in the nix store, `perf-linux-7.3.4`). Suspects, in order: the
   per-row chunk overhead in `encode::publish_item` (owner clones, `inherited_clip`, the glyph-use
   boxes of `glyph_uses_unique`), the stage double's word-by-word arena write (the GPU Stage
   copies with one `memcpy`: measure the encoding without it), the per-glyph table lookup and
   `first_use`. C-85 (size classes) and C-76's row skipping are already in.
2. **The Organ library's packages** (CC13): the Backend's shapes are agreed (main, 26 November):
   the catalogue `{"source":"sand-packages","organ":<uid|null>,"offset":0}` (rows: name, kind,
   author, execution, public, origin_verified, origin, version; field ids 29, 4, 46–50, 32), one
   package `{"source":"sand-package","package":<row id>}` (adds permissions 53, licenses 51,
   credits 52, payload 54), receiving `{"action":"sand-package","operation":"receive","package":
   <row id>}`; show the permissions before receiving. Saving into the Organ (`create-record` of
   kind Sand) is mapped by the Backend.
3. **Markdown**: strong and emphasis are colours today (C-88); faces in spans (a bold and an
   italic face per family, on the word path and Parley's) would show them as type.
4. Builds nearest the view's centre: C-60 builds the newest demands in the Stage's order (DS-22:
   nearest first); a test with the real Stage that a burst builds centre-first would pin it.
5. The summary chunk's look; inline text boxes in the accessibility tree (`SetTextSelection`);
   the text components; compositions on the template path (about 1.2× a built-in today).
6. Queued by main on 26 November, not started: the drag-out side (`ShellRequest::DragOut`,
   `UiEvent::DragOutEnded`; shell 41ce4c8f), and components opening the file picker
   (`ShellRequest::FilePicker`, `UiEvent::FileGranted` / `FileRefused`; shell b0178abc) — a
   granted file's source then goes to `DocStore::open_file` (C-92).

## From Insight, round 2 (28 November; additive, code only, never run)

- `src/explain.rs`: `World::explain(item)` asks Dynamics for an element's influence report through the Stage (`ShellRequest::Explain`), `World::influence(item)` reads the newest answer (tracked), `World::area_owner(area)` names an Area by its owner; `Content::dynamics` passes `DynContentEvent::Influence` on (`World::influence_answer`).
- State is one `World::ext` entry (`explain::Reports`); nothing is asked unless a component asks, and nothing repeats by itself.

## Components

- `src/composition.rs`: user compositions (`PARITY-compositions.md`: CC1–CC10, CC14–CC18 built;
  CC11–CC13 later). `Kind::Composition(CompositionDef { body })`. A Record part resolves its
  Record UID through a `uid_eq` query of its own with a field mask and shows the Record card
  (`card::record_card_body`), the body (`card::description`) or a call placeholder (C-80).
- `src/terminal.rs`: the VT/xterm emulator (`Vt`), sessions (`SessionStore::open`, the on-open
  hook `set_on_open(Box<dyn Fn(&str, &TerminalDef, Arc<SessionIo>)>)` where the Program hands a
  new session to the Backend's adapter), `Session::io()` → `SessionIo` (`write_output` bounded at
  256 KiB in flight, `wait_input` → `SessionEvent::{Input, Resize, Close, Timeout}`, `exited`,
  `close`), `Kind::Terminal`. The emulator parses into its own `Grid`, holding no lock, and
  publishes into the session's `TermShared` after a 16 KiB piece once Content took the last
  publication, and before it waits; `Session::resize` reaches it through the output queue.
- Composition parts of other crates' kinds: `components.compositions.parts.register(kind, builder)`.
- `src/editor.rs`: the code editor, `Kind::Editor`; the columns follow the caret (C-87), find
  (Ctrl+F, F3, C-90), a document opened from a granted file (`DocStore::open_file`) saved with
  Ctrl+S, guarded by the hash of what was read (C-92).
- `src/castles.rs`: custom Castles' model (`Castles`: list, status, selection, outbox; the Program
  answers with `post_list` / `post_done`) and library, `Kind::Castles` (C-89).
- `src/organ.rs`: the Organ library of Sand components, `Kind::Organ(OrganDef { sub })`; its
  outbox `OrganOp::Add` is the Program's to place (C-91).
- `src/card.rs`: descriptions as Markdown blocks (`description`, the first 4 KiB, at most 24
  blocks); `body_document` for a long body (C-88).

- `Components::install(w)`, `Components::builder(kind)`, `Components::declare(w, item, title, kind)` (binds a
  Protein Area's or Kanban's data at declaration), `Components::settings(w, item)` (what to save),
  `Components::close(w, item)`.
- State: the Todo's parity lines (`05ah`) except the ones marked "changed"; the Kanban with its
  columns' rules, a drop through Dynamics, settings and Resume; the Protein Area with Grid,
  Groups, Graph (through Dynamics), match-only filters and arrows; the Record card with its
  accordion kept per Record.
- Tests: `tests/components.rs` (the double), `tests/null_stage.rs` (the real Stage; the relation
  view also with the real Dynamics thread), `tests/dynamics.rs` (the Kanban with the real
  Dynamics thread).
- Next: the components follow the priority above (readable-only builds, measured costs).

## From Records, round 5 (28 November; additive, code only, never run)

- **A colour per card instance and per arrow** (Records' relation colour rules): `template::InstanceTint` with `World::tint_instance` (an instance's fills, root border and texts; `None` gives the template's own back), `World::set_edges_coloured` (a colour per edge, through the existing edge drawing), and `tint.rs` (`Tints`: one signal per Area, set by the component that works the colours out, read by `components::protein` where it builds a card and lists its arrows). `components::protein` also hosts the Area's own controls (`lince_component_hosts::AreaControls`).
- **Markdown's links and transclusions**: `Block::links` (targets of Markdown links, autolinks, `[[target]]`, `[[Title|target]]`, `@slug`; part of a block's identity), `BlockKind::Embed` (`![[target]]` alone in a paragraph), and two hooks found with `World::ext`: `markdown::OpenLink` (with one installed, a block with links shows a control per link under its text: Content's labels have no hit test from a point to a byte) and `markdown::BlockHook` (a host builds a transclusion, a picture or a code block itself). `md_block_update` makes a block with links again. Records installs both (`lince_records::body`).

## From Records, round 6 (28 November; additive, code only, never run)

- **Columns another component adds to an Area's cards** (Records' extension columns): `columns::Columns` (`src/columns.rs`), one signal of bindings per Area, set by the component and read by `components::protein`'s card builder, which makes one 180 px cell per binding and hands it to `lince_component_hosts::ExtensionColumn`.
- **A point to a byte of a label** (a link opened in the text itself): `TextSys::byte_at` and `World::label_byte_at` lay the label's text out again with Parley on demand (a press), as `access_runs` does, and answer the character under the point; nothing is kept per label. `markdown` gives each text of a block with links a press handler (`md_link_press`) that opens the link under the point through `markdown::OpenLink`; the control per link under the text stays as the keyboard's way.

## Made by Theme under main's one-off (28 November; Content paused; lince-content checked with `cargo check --tests`, nothing run)

- **The theme** (`src/theme.rs`, new; `src/style.rs`): a colour in a style is a literal or a
  reference to a slot of the theme (`theme::colour`, `mixed`, `faded`: constants; a `Visual`'s radius
  and border may name a number slot, `theme::length`). `Styles` keeps each style as authored
  (`v_src`, `t_src`, `l_src`) and as resolved against the theme of its scope (`v`, `t`, `l`, as
  before). `World::set_theme` resolves the tables again in place and marks the rows (drawn again;
  laid out again only when a gap, a padding or a text size changed): no tree is rebuilt.
  `World::set_item_theme` gives one item a table of its own (its rows, built or not yet, take styles
  resolved against it; template instances are moved to it when they are made).
  `World::track_theme`, `theme_number`, `theme_colour` make a computation follow the theme.
- Every authored gap, padding and text size is multiplied by the theme's ratio
  (`Theme::spacing`, `padding`, `font`; 1 by default). `Styles::intern_text_fixed` keeps a text at
  its authored size: the terminal and the code view use it (their cells are sized from the style).
- A field keeps its style by value: resolved when it is made, and again on a change of theme
  (`Styles::field_src`, `Field::set_style`, `Area::set_style`: a new colour keeps every layout, a
  new size makes the paragraphs' heights estimates again).
- Content's own defaults name the theme: the focus ring, the selection and the caret, the save
  borders, the summary cards, the picture placeholder, `default_text`. A span's colour and a
  stroke's are resolved where a prim takes them; `set_edges` resolves before the Stage.
- Read-modify-intern sites start from the authored style now (`tint_instance`, `field_visual`).
- Known: the Stage's style table is append-only, so each new border colour a theme brings takes a
  slot for good (see "Theme" in `crates/controls/HANDOFF.md`).

## Made by Stage · shell under main's one-off (28 November, the port; code only, never compiled or run)

- **A held press heard by its control** (`src/held.rs`; for the assertion view's row drag,
  `crates/boards/src/assertions/drag.rs`). `World::on_held(node, hear)`: the control hears
  `Held::Begin { point }` at the press (its own box), `Held::Move { travel }` whenever the pointer
  moved while the press lasts (the travel since the press, in the item's own units) and
  `Held::End { released }` once. The Stage already sent the motion (its implicit grab,
  `Grab::Content`); Content dropped it unless a drag out was armed. The hooks are four lines of
  `content.rs` (`pointer`: press, motion, release, cancel), one field of `rows::Handlers` (`held`),
  one of `drag::Drags`, and `encode.rs`: a control with `held` carries `hit_flags::CLICK` (it keeps
  its press in edit mode; a touch presses it) and `DRAG`.
- Known: the travel is counted from the press's point only when the control's region lies in the
  item's own space; inside a scroller it is counted from the first motion (as a drag out's 5 px
  is), so it is short by that first step. Motion arrives per pointer event, not once per turn: a
  handler should only write a signal when what it shows changes. A control that both asks for
  hover motion (`WANTS_MOTION`) and hears held presses would get the two kinds of motion mixed.
  Escape does not end a held press: the Stage owns the press.

## Made under the port, 28 November night: a face loaded on first need (the CJK face; code only, never compiled or run)

The port's line `theme/cjk.rs`. Content's side of it; the whole is in `crates/interface/HANDOFF.md`,
"The CJK face on first need".

- **`src/text/late.rs`** (new): `LateLoader`, `TextSys::set_late_loader`, `note_late` (called
  where text is first shaped: a word-cache miss in `TextSys::word`, `parley_into_scratch`,
  `Area::ensure`; one flag while no loader waits), `take_late_want`, `take_late_face` (registers
  the database's late face under `FontDb::late_id()`, appends its family as the fallback of
  `FALLBACK_FAMILIES`' scripts for it or `LATE_SCRIPTS`, drops the words and cells that hold its
  characters), `CellTable::forget_late`. `glyph_bbox` and `coverage` read faces through
  `FontDb::face`, which answers the late id.
- **`src/late_face.rs`** (new): `World::set_late_face_loader`, `late_face_poll` (one line at the
  end of `Content::turn`: the loader as a job), `late_face_arrived` (in place: labels and code
  lines lose their cached layout and are marked `MEASURE | PLACE | HIT`; fields get
  `Area::fonts_changed`, new in `text/area.rs`, then `field_rows::sync` or a `MEASURE` mark;
  items whose title holds such characters get `summary_dirty`; terminals' tables forget those
  cells and every terminal row is painted again).
- **Tests written, never run:** `text::late::tests` (the loader handed out once; a face set
  while running registered once and used as a fallback — DejaVu Sans stands in for the 16 MB
  face), `late_face::tests` (a Kana label loads the face once and loses its layout, a Latin label
  keeps its own).
- **To check when this first runs:** that Parley takes the late family for Han text set in Lato
  (the fallback list for `Hani` then holds the two symbol families before it: fontique takes
  the first family that has the character); that a list's virtual rows built after the face
  came need nothing more (they shape on demand); and the cost of the turn the face lands in on
  a canvas with many CJK labels (every one is laid out again in that turn, once per run).
