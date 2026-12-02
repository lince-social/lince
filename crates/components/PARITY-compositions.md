# User-authored compositions: parity list

The product's compositions and custom Castles, for capabilities and the saved format only
(`crates/nucleus/src/component/composition.rs`, `crates/nucleus/src/component.rs`,
`crates/interface/src/native/custom_castle*`, `component_push/composition.rs`). The design is
`05e` §9–§10 and `05s` E7. Lines are numbered CC1…; **changed** marks a line the new core does
differently on purpose, **new** a line the product does not have, **later** a line not built in
this round.

## The document

| # | Line |
| --- | --- |
| CC1 | A composition is saved as a JSON document `{ "format": "lince.custom_component", "composition": … }`; any other format, an unknown field anywhere, or malformed JSON is rejected |
| CC2 | The document is at most 256 KiB; a longer one is rejected before it is parsed |
| CC3 | A composition has a name of 1–80 characters without control characters, at least one part, and an optional origin: the stable UIDs of the Agent and the conversation it came from |
| CC4 | At most 256 parts in all, nested compositions included, and at most 8 levels of nesting |
| CC5 | A part has an id (1–80 characters, no control characters, unique among its composition's parts), a position (each coordinate within ±100,000), a size (each side 1–10,000), a component, settings and event bindings |
| CC6 | At most 32 settings per part; a setting's id is 1–80 bytes of ASCII letters, digits and hyphens; its value is a boolean, a number or a text of at most 4,096 characters |
| CC7 | At most 32 event bindings per part; an event name is 1–128 bytes without control characters; the action is an object whose `action` is a string (an ordinary engine Action) |
| CC8 | Component kinds: `record` (a Record reference of at most 256 bytes; mode full, description or call; an automatic call needs mode call, a thread and a Person), `text` (at most 4,096 characters), `karma`, `frequency`, `transfer` (a search of at most 256 bytes without control characters), `calendar`, `area` (immunity; strength 0–100,000), `button` (a label of 1–80 characters and an ordinary Action), `composition` (nested) |

## Behaviour

| # | Line |
| --- | --- |
| CC9 | An event binding acts when an event of its name reaches the part, by the scoped-event rules (`05e` §10: the emitter's scope, boundaries); its action runs as an ordinary Action, so permissions stay with the backend |
| CC10 | A button part runs its action when pressed |
| CC11 | A placed composition lives in an Area of its own (isolation immunity, attraction and changes off), 1,000 × 900 by default. **later** |
| CC12 | A custom Castle saves a selected group of up to 256 items with the Areas they link, their layout children and group members, positions relative to the group's centre, under a name of 1–80 characters, as a file in the Custom Castles directory (at most 4 MiB a file, 256 files, 32 MiB in all); it is added at the camera's centre with new ids. **later** |
| CC13 | The Organ component library lists, inspects, saves and deletes components; a contact's published packages can be browsed, received (kept private) and added to the canvas as a separate step, with license text and credits. **later** |

## On the new core

| # | Line |
| --- | --- |
| CC14 | Validated and compiled on a worker, never on the Content thread's turn; compiled to a template, exactly like a built-in card's; instantiated as real rows. **new** |
| CC15 | A text setting that starts with `=` is an expression, compiled to a small stack program: at most 4,096 steps a run, no loops (jumps only forward), reading nothing but its inputs (the composition's values, other parts' literal settings, the event's payload); a text it makes is at most 4,096 characters. **new** |
| CC16 | Composition-local actions: `composition.set` (a composition value from an expression) and `composition.emit` (a named event with a payload, heard by any listener in scope, so a composition drives other components and built-in components drive it); every other action goes to the backend as an ordinary Action with the part's Record as its argument. **new** |
| CC17 | A composition from a contact is untrusted: every limit above is checked before anything is built, a hostile document is rejected with its reason, and no document can make Content do unbounded work (expression steps, string sizes, event chains cut after 16 hops). **changed**: the product validated on the main thread |
| CC18 | A Record part resolves its reference (a Record UID) through a query of its own (`uid_eq`, C-80) and shows the Record card (full), its body (description) or a call placeholder (calls are not on the new core); until the backend answers, its reference. A binding's ordinary Action that names no Record acts on the part's Record. **new** |
