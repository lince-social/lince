# Parity lists of the time and habit components

What each component lets the user see and do, taken from today's product, as the list every rebuilt
component is checked against (`05ah` step 1). **What** a component can do comes from the product; **how** it
does it on the new core comes from the design (`crates/components/PORTING.md`, `05ah`, `05ab`,
`05ag`, `05k`). A behaviour that is not on a list is not kept by accident and not dropped by
accident: it is found now, or it is a defect later.

**Sources.** For each component: its modules in `crates/interface/src/native/` (read for *what* only),
its tests, its Laboratory rules, its labels in `crates/i18n/src/lib.rs`, its view models in
`crates/presentation-models`, the backend calls it makes, and the places that register it, save
its settings or call into it. Each section names its sources.

**Reading the lists.**

- Lines are numbered per component with a prefix, so tests can name them: **TC** the Time Castle,
  **WT** the work timer, **TL** time limits, **K** the Karma Castle, **F** the Frequency Castle,
  **TR** the Trust Castle, **I** instinct.
- A line is behaviour only: what is shown (exact labels in quotes), what the user can do, every
  limit, every message. Product strings are quoted as the product writes them.
- **changed** marks a line where the new core does something different on purpose, with the
  design's default and its source. Each component's section ends with a table of its changed lines.
  Nothing is changed silently.
- The design's general defaults that produce most changed lines: nothing running while idle — no
  polling, no per-frame updates (`04` principle 6); a clock's hand moved at the rate its tip
  visibly moves and its digits once a second, only while readable, nothing while hidden (`05ab`
  §3); one continuous list instead of pages (`05u` #31); edits shown at once, a refusal bringing
  the old value back with its reason (`05f` §8); data as row changes, never whole row sets compared
  again (`05f` §3); long work (previews, simulations, analyses, imports) as background requests
  with latest-only progress, a newer request dropping an older answer (`05ag`); a component built only
  while something shows it large enough, its queries paused while hidden (`05e` §11); components
  talking through named events inside a boundary (`05e` §10).
- Demeter is not here: the owner is changing it (`07` §2).

**The lists.**

| Component | Lines | Changed on the new core | Product sources (lines) |
| --- | --- | --- | --- |
| TC — the Time Castle | 106 | 19: the hand moved at its visible rate, digits once a second only while readable, nothing while hidden; one timer for the next boundary; row changes and a window that slides in place; completion shown at once; Escape for the focused clock only; named events for "Record selected" and the castles it opens; a continuous agenda; the controls reachable at every size; the query paused while hidden; cards placed by the Stage beside points of the dial; a card under the pointer found by regions, not by motion | `time_castle*` (9,872), `presentation-models/src/time_castle*` (1,209) |
| WT — the work timer | 27 | 5: digits only while shown; changes shown at once and overlapping; saves on Enter or leaving a field; a continuous list | `work_timer*` (1,243) |
| TL — time limits | 9 | 1: the Stage holds the tooltip's 10-second timer | `time_limit.rs` (280) |
| K — the Karma Castle | 144 | 36: row changes and live sources instead of polling and whole lists; rule edits shown at once; cancellable previews; continuous lists; named events for the castles it opens; a History list per rule | `karma_castle*` (10,757), `presentation-models/src/karma*` (1,214) |
| F — the Frequency Castle | 62 | 15: a continuous list; row changes, paused while hidden; a second-boundary countdown only for visible rows; saves and deletions shown at once; plain refusals; resuming after a lost connection | `frequency_castle*` (2,363), `presentation-models/src/frequency*` (525) |
| TR — the Trust Castle | 143 | 36: background jobs with progress and Stop; pushed progress instead of polling; continuous lists; named events for its entry points; choosers; a comparison view; plain refusals; recovery after a lost connection; the panel restored | `trust_castle*` (8,326) |
| I — instinct | 104 | 18: the handbook from the Program; the import as a background job with Stop; the habit helper's completion shown at once; named events for links, lessons and the castles it opens; no polling | `instinct*` (11,202) |

Where an inventory found that a part belongs to the shell, the Program or another component (a store
entry, the saved scene, the tutorial's lesson engine, the Laboratory, the tooltip's timer), the line
is kept for completeness and its owner is named in the status table (`DECISIONS.md` LF-4).

---

## TC. The Time Castle

Sources: `native/time_castle.rs`, `time_castle/{annotations,audio,chrome,events,face,keyboard,motion,palette,preparation,
render,scene,source,timing,ui,ui/details,ui/rows,wake_checks,allocation_tests,integration}.rs` (three Laboratory cases:
`wake_checks` ×2, `allocation_tests`); `presentation-models/src/time_castle.rs`, `time_castle/{layout,geometry}.rs`,
`sound.rs`, `tokens.rs`; `native/sound_cues.rs`; the backend's Schedule source (`protein/src/schedule/{mod,manual,
admitted,forecast,allocation,occurrences}.rs`, `nucleus/src/schedule*`, `nucleus/src/projection.rs`,
`engine/src/projection.rs`); `scoped_events.rs` and the listening Protein Area (`protein_area/ui.rs`); `sand_store.rs`,
`workspace.rs`, `workspace/recovery.rs`, `canvas_host/{registry,lifecycle,snapshot}.rs`, `custom_castle.rs`,
`customization.rs`, `topology/input.rs`, `physics.rs`; i18n keys `TimeCastle`, `TimeCastleHelp`; the tutorial
(`institute/trails/Lince.lingua`, `instinct/practice/work.rs`).

A canvas item that shows the work ahead as a clock. The face is "coiled" (one turn of a dial covers the aperture,
1 hour by default) or "straight" (a timeline over the same span). Scheduled work from a live Schedule query — dated
Records, outstanding work queued at the cursor, recurring occurrences, and entries forecast by the future simulation —
is drawn as bands, listed with countdowns inside the face, and floated as cards around it. Clicking an occurrence
emits "Record selected", which a listening Protein Area follows. Its controls have four tabs: "Clock" (settings),
"Agenda" (a list of the window), "Stopwatch" (the work timer, section WT) and "Sound" (blips or spoken titles at each
start). Internally the store kind is the work timer's (`SandKind::WorkTimer`); the user only ever sees "Time Castle".

**What it shows**

| # | Behaviour |
| --- | --- |
| TC1 | A canvas item, 420 × 420 by default (the "Time Castles" Width and Height tokens), drawn without a background, border or padding of its own: only the clock shows |
| TC2 | Two modes: coiled (a dial, the default) and straight (a timeline). "Untwist / Coil" switches; the dial unrolls into the line (and back) in 0.3 s |
| TC3 | The coiled face: a disc in the face colour at 96% opacity, radius 40% of the item's smaller side; a thin track circle at that radius; a thin inner circle at the ring's inner edge; 60 ticks per turn pointing inward from the track, every fifth major (major 11 px, minor 5 px, both shortened on a face under 128 px radius) |
| TC4 | One turn covers the aperture. With "Cursor moves" (default) the dial is civil time: the current moment sits where the local clock puts it (a 1-hour aperture reads like a minute hand, :00 at the top, clockwise). With "Cursor stays at top" now is always at the top and the ticks and bands turn under it |
| TC5 | Major tick labels, 10 px, in the middle of the ring, only when the face's radius is at least 128 px, each truncated to the ring; they show the time each position will next reach: 1-hour aperture "MM"; aperture of 60 s or less "SS" ("SS.mmm" under 12 s); under 12 minutes "HH:MM:SS"; a day or more "MM-DD HH:MM"; otherwise "HH:MM"; a time in a repeated (clock-change) hour adds its offset, e.g. " -03:00" |
| TC6 | The ring is as thick as its labels: the width of "00" (or "00.000") + 16 px for 1-hour and ≤ 60 s apertures, otherwise the wider of the labels at now and at now + aperture + 16 px; at most 45% of the radius. Longer labels make a thicker ring |
| TC7 | Inside the ring, centred vertically, top to bottom with 16 px gaps: the digital time; the upcoming list (TC49); the memento mori — a 28 px skull outline with the words "memento mori" (11 px, letter-spacing 2) on a half-circle arc above it |
| TC8 | The digital time: "HH:MM" in the clock's zone, "HH:MM:SS" when the aperture is 60 s or less, "--:--" if it cannot be shown; 26 px scaled by the "Text size" token (×0.8–1.25), smaller when the inner circle is small |
| TC9 | As the face shrinks the memento mori goes first, then the upcoming list (with five upcoming rows: both at 420 px, only the list at 260 px, neither at 120 px); a face under about 320 px has no tick labels; the smallest faces show only the digital time |
| TC10 | Straight mode: a line across 90% of the width through the middle, starting at now (left end) and covering the next aperture; ticks above it at a step from 1 s to 30 days chosen so they are at least 12 px apart (at most 128), labelled 23 px above the line every ≥ 85 px ("HH:MM:SS" for steps under a minute, "MM-DD HH:MM" for apertures of a day or more, else "HH:MM"); bands below it; the disc fades out; no digits, no upcoming list, no motto, no hand |
| TC11 | The hand (coiled, fully wound, controls closed): a 1.2 px line across the ring at now in the "Clock present marker" colour. Straight mode has no now marker beyond the line's start |
| TC12 | The face stays sharp as the canvas zooms (drawn at the screen's density, up to 4,096 px a side); arrows, symbols and CJK text in labels use fallback fonts |

**Time passing (today)**

| # | Behaviour |
| --- | --- |
| TC13 | The hand moves every frame (16 ms) while the clock has any entry; with no entries, just often enough that its tip moves less than about 0.03 px (between 16 ms and 1 s; at least 90 ms for a 1-hour aperture on a 360 px face). **changed** |
| TC14 | The face image (disc, track, ticks, labels, digits, motto) is redrawn on every schedule, settings, size, theme or zoom change, and as time passes: once a minute for a moving dial whose aperture is over a minute and a multiple of 12 minutes, otherwise every aperture/12 (16 ms to 1 s). **changed** |
| TC15 | Countdowns and card time labels are recomputed once a second while shown; unwinding, bands entering or leaving and card physics run at 60 Hz until they settle; a straight clock with nothing moving still wakes the interface once a second; a clock in a hidden workspace is not drawn and does not wake the interface. **changed** |
| TC16 | Work reaching now — a band starting or ending, an entry turning overdue, a scheduled item becoming a past point — changes the next time the clock is redrawn (TC13–TC15). **changed** |

**Its data**

| # | Behaviour |
| --- | --- |
| TC17 | The source, first that applies: a saved schedule source (a Cell and a Record query, TC88); else a linked Protein Area on the same canvas and workspace (only from saved settings, a custom Castle or the component API; no control sets it; "Selected Protein Area is unavailable" when it is gone); else every Record of the local Cell. In the tutorial's practice workspace the default is the practice Cell, and any other Cell gives "Choose a Protein from this practice Cell." |
| TC18 | The query is the backend's Schedule over a window in the clock's zone: from now less the history (one aperture when "Past tasks" is on, kept within 366 days; none when off), rounded down to 5 minutes, to now + aperture + 5 minutes; the source's filters apply |
| TC19 | Work order: the source's assertion orders ("#name" ascending or descending) decide priority; with none, "#task" descending; orders on other fields are dropped |
| TC20 | Entries from a Record's work fields: a start with a time → a point, or a range of its estimate; start and due → that range; a due only → a range ending at due, as long as the estimate (a point without one); dates without a time → all day; neither → only if outstanding (TC21) |
| TC21 | Outstanding work — a Record with a negative quantity that is undated, overdue or whose time has passed, or any Record with a non-zero quantity past its due date — is overdue. Overdue Records with a negative quantity are queued at the cursor in priority order (higher first, missing priorities last, equal priorities start together), each as long as its start–due span or estimate (none: a point); the queue moves with now |
| TC22 | Queued and future scheduled work form one sequence: each item starts at its own time or when the previous group ends, whichever is later; items with the same start and priority run in parallel. Work that started before now keeps its time |
| TC23 | A Record with quantity 0 is done: it leaves the clock, with its applied occurrences (projections of it stay) |
| TC24 | Recurring work: an occurrence a Karma rule applied appears at its intended time, as long as the Record's start–due span or estimate, and stays until its interval ends; occurrences the forecast predicts appear as projections; an occurrence that already made a real Record shows once, as that Record |
| TC25 | Projections: forecast quantities of existing Records, and "projection previews" — Records the forecast would create, read-only. The source's quantity filters apply to projected quantities; uid, Record, kind, slug and text filters to previews. While the forecast is updating, the previous forecast's projections show, without previews |
| TC26 | The forecast covers only a window that ends after now, within 366 days, at most 50,000 entries, and only the device's own user (a visitor's query reports it unavailable; a visitor without read access sees no schedule entries at all) |
| TC27 | Each entry is "Scheduled" (timed), "All day" or "Overdue"; only timed entries are drawn on the face and listed in the upcoming list |
| TC28 | The clock is live: a change to a Record, its work fields, its quantity, a Karma rule or a new forecast updates it; an identical answer changes nothing. **changed** |
| TC29 | As time passes the window slides: about every 5 minutes the clock asks again for the next window; the status shows "Loading schedule" meanwhile and the entries stay until the answer. **changed** |
| TC30 | Changing the source or the zone forgets the entries, the selection and the agenda page until the new answer; changing only the window keeps them |
| TC31 | A refused query ("Schedule unavailable: {message}", the backend's message), a closed connection ("Schedule connection closed") or an invalid source empties the clock; without a connection: "Connect or sign in to the schedule source"; invalid settings: "Invalid clock settings" |

**Bands**

| # | Behaviour |
| --- | --- |
| TC32 | Every timed entry within the next aperture is a band outside the rim (straight: below the line), clipped to now … now + aperture: a range as an arc (segment) of the "Clock range thickness" (default 4 px, 1–12) with round ends; a point, or a range whose end equals its start, as a 6 px mark across the track with a 2.4 px dot |
| TC33 | Overlapping entries take lanes outward (first lane 4 px out, then band width + 3 px each); a band moves smoothly between lanes as overlaps begin and end; points take lanes after the ranges active at their time; there is no limit on lanes |
| TC34 | Colours: the first entry of the answer uses "Clock events"; each next one turns the hue by 137.5° from a mix of "Clock events" and "Clock overlapping events" (saturation ≥ 55%, lightness 40–70%); the selected entry uses "Clock present marker" |
| TC35 | "Past tasks: on" (default): scheduled work that ended within the last aperture (not outstanding, not done) shows as a point at now marked " · past", at 70% opacity; an outstanding Record that is not queued shows the same way without " · past" |
| TC36 | "Past tasks: off": the queued outstanding work and the past points are hidden everywhere (face, cards, upcoming list) and the window has no history |
| TC37 | A new band falls in from 72 px outside while fading in; a band that leaves falls out and fades over 700 ms; a band whose time or lane changes blends from its old place to its new one. With "Card physics: off" all of this happens at once |
| TC38 | Bands of queued work keep their place relative to the cursor without restarting their animation as time passes |

**Floating cards**

| # | Behaviour |
| --- | --- |
| TC39 | "Cards: floating" (default), coiled face: every band within the next aperture has a card — the entry's first non-blank line ("Untitled event" if none) wrapped at about 200 px (scaled by the text size ×0.85–1.4), then its time label (TC48) with " · projected" for a projection preview and " · past" for a past point; a 2 px bar on the left in the band's colour; face-coloured, 7 px padding, 6 px corners, text at 87.5% of the text size |
| TC40 | Cards sit outside the face (at least 18 px beyond the rim) near their band's midpoint and never overlap (gap "Clock event spacing", default 8 px, 4–32); a thin curved string at 45% opacity joins each band to the nearest edge of its card. **changed** |
| TC41 | "Card physics: on" (default): after a schedule change, a move or a resize of the clock, or while a card is held, the cards push apart and settle toward their bands for 8 seconds, then rest; resting cards keep their separation and turn with the cursor (queued work, past points) or with the face ("Cursor stays at top"). With physics off, cards jump to their places. **changed** |
| TC42 | A card can be dragged away after the pointer moves 5 px (normal and spatial views) and follows the pointer while held; released, it starts from where it was dropped and settles back beside its band, on the side where it was dropped, as the cards cool (card physics on), or goes back to its place at once (card physics off) |
| TC43 | Clicking a card selects its entry (TC57). The card of a leaving band fades with it and cannot be clicked; it becomes clickable again if the entry returns. A card's accessible name is "{title} {time}" |
| TC44 | "Cards: on hover": no cards until the pointer comes within 12 px of a band; that band's card appears 16 px right of and below the pointer and goes 250 ms after the pointer leaves the band. **changed** |
| TC45 | In straight mode with "Cards: floating" no cards show (the peek, TC63, shows the selection instead); "on hover" cards work in both modes |
| TC46 | Cards move with the clock, never push it and have no physics body of their own in the workspace; they are not saved and close with the clock |

**Time labels**

| # | Behaviour |
| --- | --- |
| TC47 | A countdown reads "1h 02m 03s", "2m 03s" or "45s", rounded up to the second, never negative |
| TC48 | An entry's time label: outstanding work "Needed: {quantity without its minus}" and " · {estimate} min" when it has one; otherwise its start and " – " its end, each "HH:MM" ("HH:MM:SS" when the aperture is 60 s or less), prefixed "MM-DD " when the start is not today or the end not on the start's day, or as "MM-DD HH:MM" when the aperture is a day or more; a time in a repeated hour adds its offset; without a time, its dates "start – due"; "Invalid timezone" if the zone cannot be read |

**The upcoming list**

| # | Behaviour |
| --- | --- |
| TC49 | Inside the coiled face (when there is room, TC9): what runs now, then what starts within the next aperture, by start time (ties: work order, then id). Each row two centred lines: the title's first line, and "{time label} · {countdown}" — time left until the end for running work, until the start for upcoming work |
| TC50 | The list is as wide as its longest line + 16 px, at most 1.4 × the inner radius; longer lines are cut with "…". An empty list is hidden (no placeholder text) |
| TC51 | Rows about 44 px tall, 6 px apart, no background; the list scrolls vertically and keeps its scroll position while countdowns change; it is hidden while the controls are open |
| TC52 | Clicking a row makes it the active row and gives the clock the keyboard; the active row shows a 2 px bar in the event colour on its left while the clock has focus |

**Keyboard**

| # | Behaviour |
| --- | --- |
| TC53 | With the clock focused, the controls closed and the list shown: J or Down moves the active row down, K or Up up (repeating; not while typing in a field); the list scrolls to show it; the first row is active by default and when the active row disappears |
| TC54 | Space completes the active row (or the first): its Record's quantity is saved as 0 and the status reads "Saving quantity", or the refusal ("Workspace is suspended", "Cell storage is unavailable", "Wait for pending editors to finish", "Wait for pending edits to sync", or the Record's failed save); on a projection preview, "Projection previews are read only" and nothing changes. **changed** |
| TC55 | Space on an upcoming row reached with Tab completes that row |
| TC56 | Escape closes the controls of every Time Castle and clears every Time Castle's selection, wherever the focus is. **changed** |

**Selecting and "Record selected"**

| # | Behaviour |
| --- | --- |
| TC57 | A primary click within 12 px of a band selects the nearest band's entry (points at the same time each select their own lane); clicking a card, an agenda row or a peek row selects too. Any new selection resets the agenda page and shows the peek again |
| TC58 | Selecting one entry emits "Record selected" in the clock's event scope with its Record, the Record's Cell, the occurrence and the clock's zone; the band and card bar of the selected entry take the present colour |
| TC59 | The selection follows its occurrence through updates: a projected occurrence that becomes a real Record stays selected and "Record selected" is emitted again for the real Record |
| TC60 | A Protein Area of Record cards with "Record selected listener: on" ("Receive Time Castle selections in this event scope. Pending edits must finish before switching Records.") in the same scope — the workspace; a group or item boundary naming "Record selected" narrows it; an isolated balloon keeps it inside — switches its query to that one Record and runs it. **changed** |
| TC61 | If that Area has unsaved Record edits (an unsaved field, text being composed, saves pending, a date / time editor with changes), nothing changes and the notice "Save the current Record edits before selecting another occurrence." appears |
| TC62 | A projection preview instead opens over that Area a 480 px panel: "Projection preview · read only", then "{title}\nQuantity {quantity}\n{start} → {end}\n{origin}" (times "MM-DD HH:MM:SS ±HH:MM"), "Close preview", and for an occurrence of a local Karma rule "Open originating rule" (opens the rule in the Karma Castle); the Area's cards are hidden until the panel closes; the Area's query is kept |
| TC63 | Straight mode, an entry selected, controls closed: a peek over the middle (18% from the left, 40% from the top, 64% wide, at most 45% high, scrolling) with "Selected event" and "Close" (hides it and keeps the selection), and the entry as a button "{headline}\n{time label}" that selects it. Several selected entries would read "{N} overlapping events", 20 per page with "Previous" and "Next" (no control selects several today). **changed** |
| TC64 | An entry's origin: "Outstanding quantity on this Record", "Scheduled on this Record", "Recurring occurrence scheduled for {MM-DD HH:MM:SS ±HH:MM}" (or "Recurring occurrence"), "Projected by simulation" |

**Clock controls**

| # | Behaviour |
| --- | --- |
| TC65 | Opening them: on a coiled face, an invisible 32 px button over the skull, named "Memento mori. Clock controls", tooltip "Clock controls"; on a straight one, a round icon button "Clock controls" centred at 72% of the height. A coiled face too small for the motto has no button at all. **changed** |
| TC66 | Open: a panel over the whole clock (10 px inset, 18 px padding, 20 px corners) titled "Time Castle", with tabs "Clock", "Agenda", "Stopwatch", "Sound" (the open tab highlighted) and an icon button "Hide clock controls" at the top right. Closing it keeps every field, draft and the stopwatch; opening or closing takes the keyboard out of the clock |
| TC67 | The controls button is tinted with "Clock present marker" while the future simulation is not ready and with the ink colour once it is |

**The Clock tab**

| # | Behaviour |
| --- | --- |
| TC68 | "Untwist / Coil" (TC2), "Schedule source" (TC88), "Theme and tokens" (opens this clock's appearance in edit mode's customisation panel) |
| TC69 | "Cursor moves" and "Cursor stays at top" (TC4), the current one highlighted |
| TC70 | A field "Aperture (minutes)" (default "60"); "Cards: floating" / "Cards: on hover" (status "Floating cards enabled" / "Cards appear when hovering a point or range"); "Card physics: on" / "Card physics: off" (status "Card physics enabled" / "Card physics disabled"); "Past tasks: on" / "Past tasks: off"; a field "Timezone"; "Apply settings" |
| TC71 | "Apply settings": the aperture must be a number of minutes from one second to 366 days less 10 minutes ("Enter positive minutes within 366 days") and the zone an exact IANA name ("Enter a valid IANA timezone, such as America/Sao_Paulo"); a refusal changes nothing; success: "Clock settings saved", the fields rewritten (e.g. "120"), the horizon set to the aperture |
| TC72 | The mode, cursor and card and past toggles apply at once, without "Apply settings", and are saved |
| TC73 | "Now {MM-DD HH:MM:SS ±HH:MM} · {zone} · {source}": the saved source's name (first line, 56 characters), the linked Area's name, "Custom schedule" (the Area is gone) or "Local schedule"; " · device zone unavailable; UTC fallback" when the device's zone could not be read, until settings are applied |
| TC74 | The status line (starting "Loading schedule"; messages TC91–TC92) and "Refresh schedule" (asks again, reconnects a remote Cell; "Refreshing schedule source") |

**The Agenda tab**

| # | Behaviour |
| --- | --- |
| TC75 | "All scheduled work" (clears the selection), "Previous" and "Next" when there is more than one page, and "{N} occurrence(s) · page {p} / {P}". **changed** |
| TC76 | Without a selection: every all-day and overdue entry of the window, and the timed entries overlapping the next aperture, sorted overdue, all day, scheduled, then by start, then id, under the headings "Overdue work", "All-day work", "Future schedule"; 20 per page. **changed** |
| TC77 | Each entry a full-width button "{kind} · {headline}\n{time label}" — kind "Scheduled", "All day" or "Overdue" — plus " · projection preview (read only)" for a preview; the headline is the first non-blank line, 56 characters then "…". Clicking selects it |
| TC78 | Under each real (not preview) entry of a clock reading the local Cell: "Try another date" — opens a Simulation Castle on the current data with that Record's Schedule form and an empty scenario. **changed** |
| TC79 | With a selection: only the selected entries, each followed by its origin line (TC64) |
| TC80 | Nothing to list: "No scheduled work in this window" |

**The Sound tab**

| # | Behaviour |
| --- | --- |
| TC81 | "Sound off", "Blip", "Speak title"; a line "{mode} · volume {N}% · {voice}" — mode "Sound off", "Blip" or "Spoken titles", voice its name or "system voice" — with the last sound error on a second line; "Volume −" and "Volume +" (steps of 10, 0–100, default 60), "Next voice", "Test sound" |
| TC82 | Every entry that is not all day and not queued at the cursor has a cue at its start: a 660 Hz blip of 1/12 s, or its first non-blank line spoken ("Untitled event"), "Projected. {title}" for a projection; at the clock's volume and voice |
| TC83 | A cue plays only if it falls due while the clock is loaded and is at most 5 s late: cues already past when the clock loads are silent. Each occurrence plays once, even with several clocks, after refreshes, or when it turns from projected into a real Record; if one clock has it projected and another real, the real one plays, at the louder volume |
| TC84 | Simultaneous spoken cues play one after another in a stable order; simultaneous blips merge into one; a cue removed or moved before it plays does not play (one queued or being spoken stops) |
| TC85 | A clock in a hidden workspace keeps its cues and keeps them current; "Sound off" or closing the clock cancels them; no audio device or speech engine is opened until sound is turned on. **changed** |
| TC86 | "Next voice": the first press loads the voice list; then system voice → each voice in turn → system voice. "Test sound" plays the current mode once (a blip when off), speaking "Time Castle" |
| TC87 | Errors on the second line: "Title speech is unavailable: {reason}", "The selected voice is unavailable", "Interface sound is unavailable: {reason}", or the device's error; a failed cue is reported once |

**The schedule source**

| # | Behaviour |
| --- | --- |
| TC88 | "Schedule source" closes the controls and opens one editor (pressing again does nothing): a Protein Castle at the view's centre, above the clock and pinned in the world, named "Clock schedule", holding the current filters and the effective order (an order without assertion keys shows "#task" descending); its run button reads "Apply schedule source", it has no stop button; status "Apply to save this source to the clock and close the editor" |
| TC89 | Its extra controls: "Data source: local Cell" or "Data source: {uid}", "Use local Cell", a field "Cell organ UID" with "Use this Cell" ("Enter a Cell organ UID" when empty or over 128 bytes), and the hint "Assertion sorting sets work order: #task descending puts higher numbers first. Equal priorities run together." |
| TC90 | Applying a Record query on a valid Cell saves it ("Schedule source saved"; an Area link is dropped) and closes the editor; otherwise "Choose a valid Cell and Record query for the clock" or "Choose a Protein from this practice Cell." and the editor stays. Deleting the editor changes nothing; closing the clock closes it; it is never saved with the workspace |

**Status messages**

| # | Behaviour |
| --- | --- |
| TC91 | The future simulation, after each answer: "Future simulation ready", "Updating future simulation", "Future simulation reached its limit; shorten the window or narrow the source", "Future simulation unavailable; showing scheduled Records", "Future simulation stops at work that needs external services", "Future simulation stops at a rule error", "Only current and future work can be projected", "This source filter cannot be projected", "Future simulation cannot project this unit change". Each answer replaces the previous message |
| TC92 | Others: "Loading schedule", "Schedule unavailable: {message}", "Schedule connection closed", "Connect or sign in to the schedule source", "Invalid clock settings", "Selected Protein Area is unavailable", "Invalid clock schedule source", "Workspace missing", "Choose a Protein from this practice Cell.", and the messages of TC54, TC70, TC71, TC74, TC90 |

**Theme**

| # | Behaviour |
| --- | --- |
| TC93 | Tokens of the "Time Castles" kind: "Clock track", "Clock events", "Clock overlapping events", "Clock present marker", "Clock secondary text" (each with dark and light defaults, e.g. events 131,201,183 / 14,100,86), "Clock range thickness" (4, 1–12), "Clock event spacing" (8, 4–32), and the general background, ink, surface, border and text size; set per clock, per kind, for all Sands, or by colour scheme |

**Saving and the rest**

| # | Behaviour |
| --- | --- |
| TC94 | Saved with the workspace: aperture, horizon, zone, Area link, schedule source (Cell and query), mode, cursor, floating cards, card physics, past tasks, sound mode, volume and voice; with position, size, appearance, the stopwatch's reference and log (WT8, WT11). Not saved: the selection, the open tab or controls, the agenda page, cards, messages |
| TC95 | Invalid saved settings skip the item on restore: "Workspace restored with compatible items. Sands: 1 skipped (item {n} has invalid settings or a missing owner)"; through the component API, "Invalid Time Castle settings." or "Invalid timer state." |
| TC96 | Valid settings: aperture from 1 s to 366 days less 10 minutes; horizon from the aperture to that limit (the clock sets it to the aperture when it opens); a known zone; an Area link of 1–128 bytes; a source Cell uid of 1–128 bytes with a Record query; volume ≤ 100; a voice id ≤ 1,024 bytes |
| TC97 | A new clock uses the device's zone, or "UTC" with the fallback note (TC73), and the defaults: 1 hour, coiled, cursor moves, cards floating, physics on, past tasks on, sound off, volume 60%, system voice, the local Cell |
| TC98 | Store entry: "Time Castle", "A quiet clock for upcoming work. Unfold the timeline or open its scheduling and stopwatch controls." (Portuguese "Castelo do tempo", "Um relógio discreto para o trabalho futuro. Expanda a linha do tempo ou abra os controles de agendamento e cronômetro."), 420 × 420, a play icon; its miniature is a drawing of an empty clock face with its now marker; searching "time castle" finds it |
| TC99 | Through the component API it is kind "worktimer", named "Time Castle", with settings "time_castle" (at most 4,096 bytes, default zone the registry's), "timer" (65,536), "texts" and "appearance" |
| TC100 | A custom Castle holding a clock keeps its settings and stopwatch; a linked Area goes with it and each copy links to its own copy of the Area |
| TC101 | Closing the clock ends its query (retrying until the Cell takes the request), closes its source editor and its cards, and cancels its cues |
| TC102 | Credits: tts, speech-dispatcher bindings, ttf-parser, cpal, usvg, tiny-skia, fontdb, the symbol, DejaVu, Noto Sans Mono CJK and fontique fonts, Bevy, Chrono, Chrono-TZ, iana-time-zone, resvg, Lato |
| TC103 | In a suspended (Laboratory) canvas the clock ignores its controls, emits nothing and stops updating |
| TC104 | In the spatial (3D) view: the same face, hand, bands and cards; cards follow the clock's rotation and height |
| TC105 | Tutorial: the "Time Castle" lesson ("Start and stop a sample timer, then inspect its work log. …") uses a Time Castle in the practice workspace for its two steps (WT25) |
| TC106 | Absent: dragging a band to change a date, a band highlight on hover, a horizon control, selecting several entries, a key that opens the controls, a list of work beyond the window. **changed** (band drag: see the table) |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| TC13, TC14, TC15 | the hand redrawn every frame while the clock has any entry; the whole face re-rasterized every minute (or every aperture/12); countdowns and card labels recomputed each second; the interface woken at 60 Hz by a coiled clock with entries and once a second by a straight one | the hand and the band ends at it (the seam) are drawn again when the rim has moved half a pixel past the hand (about every 1.7 s at 420 px and one hour); a fixed cursor's dial is a node the Stage turns, with its labels upright, and is never drawn again for the time alone; disc and track drawn once; ticks and resting bands drawn again only for the schedule, a start or an end passing, a major tick, the size and the settings; digits and countdowns re-encoded once a second only while readable; cards' texts only with the schedule; nothing at all while hidden or too small | **changed** (`05ab` §3, `05g` §8; LF-6, LF-29) |
| TC16 | work reaching now changes state at the next redraw, found by recomputing everything from the clock | one timer for the next boundary (a start, an end, a due time) changes that band, card and row | **changed** (`05ab` §3) |
| TC28, TC29, TC30 | each answer is the whole row set, compared entry by entry; the query is replaced every ~5 minutes as the window slides, flashing "Loading schedule" | one live query answered with row changes: one entry's change rebuilds one band, one card and one row; the window slides by changing the query's range in place, keeping the entries, with no "Loading schedule" flash | **changed** (`05f` §3, `05ab` §2) |
| TC54 | Space shows "Saving quantity" and the entry stays until the next answer | the entry leaves the face, list and cards at once; a refusal brings it back with its reason in the status | **changed** (`05f` §8) |
| TC56 | Escape acts on every Time Castle | Escape goes to the focused clock only: it closes its controls, or else clears its selection | **changed** (`05d` §6) |
| TC60, TC62 ("Open originating rule"), TC68 ("Theme and tokens"), TC78 | the clock's code rewrites the listening Area's query; listeners are re-registered every frame; the Simulation Castle, the Karma Castle and the customisation panel are called directly | "Record selected" is an ordinary named event the Area handles itself, its listener registered once when it is created; "open what-if", "open rule" and "customise item" are named events inside the boundary | **changed** (`05e` §10) |
| TC63, TC75, TC76 | 20 rows per page with "Previous", "Next" and "page p / P" | one continuous list: only rows in view exist; the summary reads "{N} occurrence(s)" | **changed** (`05u` #31) |
| TC65 | a coiled face too small for the motto has no way to open the controls | the controls button exists at every size and is reached with Tab | **changed** (X3: every action reachable from the keyboard) |
| TC85 (and TC28 while hidden) | a clock in a hidden workspace keeps its live query and its cues current | the query pauses while the clock is not shown; cues already handed to the sound thread still play; a schedule change made while hidden reaches the cues when the clock is shown again. Owner decision: keep the query of a clock whose sound is on | **changed** (`05e` §11, `05ab` §5) |
| TC40, TC41 | the cards' settling is a spring simulation run by the component every frame for 8 s; a curved string | the Stage places the cards by arithmetic, beside the points of the dial the clock names — clear of the face and of each other, the same input giving the same places — and again only when a point, a card's size or the clock's box changes; nothing runs at rest; cards on a turned dial go round with it with no message; a string is the Stage's straight edge; cards jump to their places until the Stage honours "Card physics" as a slide | **changed** (stage DS-93; LF-30) |
| TC44 | the pointer's motion is tested against every band; the card follows the pointer, 16 px right of and below it | regions along each band hear the pointer come and go (never its motion); the card shows below the region under the pointer, on the tooltip layer, and goes 250 ms after the pointer has left the band | **changed** (`04` principle 6; LF-31) |
| TC106 | no date can be changed from the face; "Try another date" opens a what-if | `05ab` §4 adds dragging a band's end (one date edit, shown at once, confirmed by its receipt); not in the product: built only if the owner confirms | design addition, owner decision |

Cross-check with `05ab` §0 (the code wins): the horizon always equals the aperture (set when the clock opens and on
"Apply settings"; there is no horizon control); the "at most 256 stacks" rule exists in the view model but nothing draws
with it — overlaps take lanes without a limit; the window starts one aperture back (Past tasks on) rounded down to
5 minutes and ends 5 minutes after the horizon; a new clock's zone is the device's, "UTC" only as a fallback; floating
cards exist only on the coiled face; the skull exists only on a coiled face big enough for the motto; `05ab` §4's band
dragging, band highlight on hover, and "starting the stopwatch shows a countdown and schedules a cue" are not in the
product.

---

## WT. The work timer

Sources: `native/work_timer.rs`, `work_timer/{model,ui,tests}.rs`, `src/work_timer_logs.rs`; its hosts:
`time_castle/chrome.rs` (the Stopwatch tab) and `protein_area/{rows,record_layout,model}.rs` (the "Work timer" field of
Record cards); `record_binding.rs` and `cell_bridge/requests.rs` (how changes are sent); `engine/src/record_change.rs`,
`engine/src/private_work.rs` (the backend's timer and log rules); `protein-authority/src/query/record_schema.rs`;
`protein_area/history.rs` (field undo); `workspace.rs`, `canvas_host/{registry,lifecycle,snapshot}.rs`,
`custom_castle.rs`; the tutorial (`instinct/practice/{work,input}.rs`, `instinct/practice.rs`,
`institute/trails/Lince.lingua`). It has no i18n keys and no Laboratory case of its own.

A stopwatch that measures intervals of work. Standalone, it keeps its intervals with its Time Castle; given a Record,
it starts and stops that Record's timer and edits its work log. It lives in two places: the Time Castle's "Stopwatch"
tab (with a Record reference field and the list of intervals) and the "Work timer" field of a Record card (total and
"Start" / "Pause" only).

**What it shows**

| # | Behaviour |
| --- | --- |
| WT1 | In the Time Castle's "Stopwatch" tab: the caption "Stopwatch Record · optional" and a one-line field (85% wide, 32 px) with the tooltip "Optional Record slug or identity. Leave blank for a standalone stopwatch."; under them "Total HH:MM:SS" (24 px), a 112 × 32 button, a status line (12 px) and the list of intervals |
| WT2 | The field and its caption show only while the controls are open on that tab; switching tabs or closing the controls keeps the field's text, the drafts and a running stopwatch |
| WT3 | In a Record card whose layout includes it: the label "Work timer", "Total HH:MM:SS", the button and a status line (empty until something happens); no reference field and no list (the card's "Work logs" field edits the log). In automatic layouts it appears only once the Record has a work log, after the dates, 280 px wide |
| WT4 | "Total" is every completed interval plus the running one so far, "Total 00:00:00" (hours keep counting past 99) |
| WT5 | While an interval runs, the total and the running interval's duration advance once a second, whether or not they are shown. **changed** |
| WT6 | The button reads "Pause" while an interval runs, "Start" otherwise; each "Start" begins a new interval (there is no resume) |

**Standalone**

| # | Behaviour |
| --- | --- |
| WT7 | With the field blank (the default) the status reads "Standalone stopwatch"; "Start" opens an interval at now, "Pause" closes it (its end never before its start, even if the computer's clock went back); status "Saved locally" |
| WT8 | Standalone intervals are kept with the Time Castle: saved with the workspace, in custom Castles and as the component API's "timer" setting (at most 65,536 bytes); a running stopwatch keeps running across restarts |
| WT9 | Standalone rules: interval ids "work.log:…" (unique, at most 160 bytes), at most one running interval, timestamps with a zone (at most 64 bytes), an end not before its start, at most 4,096 intervals and 1 MiB; a refused change shows "Use timestamps with a timezone, an end after the start, and at most one running entry." and changes nothing |

**Bound to a Record**

| # | Behaviour |
| --- | --- |
| WT10 | A Record's slug or id typed in the field (leading "#" and "@" ignored; an "r_…" id is looked up by id, anything else by slug) is looked up on the local Cell (the practice Cell in the tutorial's workspace): "Loading Record", then "Record work log" and its intervals, or "Record not found; clear its reference for standalone timing" with the list hidden; without a connection, "Waiting for the local Organ". Each change of the text starts a new lookup (not while composing, not while a change is pending) |
| WT11 | The reference is the Time Castle's text, saved with it and looked up again on restore |
| WT12 | Bound "Start" opens an interval on the Record at the backend's current time; "Pause" closes every running interval of that Record; status "Saving", then "Saved" on its receipt, or the refusal (e.g. "This Record property is not writable", "Invalid work log identity"); while it saves, the status follows the edit's save state (e.g. "Saving locally…"). **changed** |
| WT13 | One change at a time: "Wait for the pending time change". While the field differs from the loaded Record: "Wait for the selected Record to load". After a failed lookup: "Record not found; clear its reference for standalone timing" (Start) and "Record not found; clear its reference to edit standalone time" (edits). **changed** |
| WT14 | Clearing the field returns to the standalone stopwatch with its intervals intact ("Standalone stopwatch"); a late answer for an old reference is ignored |
| WT15 | The Record's log is live: intervals changed elsewhere (another timer, a Record card, another device) show at once; a field the user is editing is not overwritten — only fields still showing their saved value follow |

**The list of intervals** (Time Castle only)

| # | Behaviour |
| --- | --- |
| WT16 | Newest first, a running interval on top; each in a box with an accent border (at most 344 px wide): its duration "HH:MM:SS" or "Current · HH:MM:SS", an icon button "Delete this time entry", and the fields "Start" and "End (blank while running)" (one line, at most 64 characters, tooltip "Timestamp with timezone, e.g. 2026-09-19T09:00:00-03:00. Enter or leave the entry to save.") |
| WT17 | Last, a "New entry" box with empty fields: Enter in either field, or leaving it, saves a new interval (a blank end makes it running); once saved the box empties |
| WT18 | An existing interval saves as soon as its fields differ from the saved values (on each edit), unless a change is pending; values already refused are not sent again; a refusal shows its reason in the status and leaves the typed text. **changed** |
| WT19 | "Delete this time entry" removes the interval (bound: from the Record's log) |
| WT20 | Refusals from the log rules: "work metadata contains an invalid timestamp", "work metadata range ends before it starts", "work metadata timestamp exceeds its byte limit", "work metadata contains an invalid log entry", "work metadata exceeds its log limit", "Invalid work log identity"; standalone adds WT9's message |
| WT21 | An interval whose stored start cannot be read shows "Current · 00:00:00" and counts nothing; one whose end cannot be read counts as running from its start (shown without "Current · "); a start in the future counts 0 |
| WT22 | Ctrl+Z (⌘+Z) undoes and Ctrl+Shift+Z redoes edits in a Start or End field, up to 256 steps; a value arriving from the Record becomes the new starting point |
| WT23 | The list scrolls; every interval has its box. **changed** |
| WT24 | The list is hidden while a reference is loading or was not found |

**The rest**

| # | Behaviour |
| --- | --- |
| WT25 | Tutorial, lesson "Time Castle": "Start a sample stopwatch" ("Start the standalone practice stopwatch. …") is done when the practice Time Castle's stopwatch runs; "Stop and inspect the stopwatch" ("Stop the sample stopwatch and inspect its completed interval. …") when it is stopped with at least one completed interval; the user must press the control |
| WT26 | Leaving the tutorial stops any practice stopwatch still running |
| WT27 | Absent: a countdown, a sound or a cue from the stopwatch, notes on an interval, events to other components |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| WT5 | the interface wakes once a second while any stopwatch runs, shown or not | the total and the running duration re-encode once a second only while shown and readable | **changed** (`05ab` §3, `05k`: "once a second, and only while shown") |
| WT12, WT13 | one change at a time ("Wait for the pending time change"); "Saving" then "Saved" | Start, Pause, an edit or a deletion shows at once (a started interval shows the local now until its receipt gives the backend's); changes may overlap; a refusal brings the old value back with its reason; the "Wait for the pending time change" refusal goes | **changed** (`05f` §8) |
| WT18 | an existing interval saves on every keystroke and shows validation errors while typing | it saves on Enter or on leaving the field, as the new-entry box does; a refusal brings back the saved value with its reason | **changed** (`05f` §8: a refusal that restores the old value cannot follow every keystroke) |
| WT23 | every interval (up to 4,096) is built | one continuous list: only intervals in view exist | **changed** (`05u` #31) |

---

## TL. Time limits

Sources: `native/time_limit.rs` (three Laboratory cases); its user `native/icons.rs` and `icons/info.rs` (tooltips,
`TooltipDuration`), `canvas_controls/ordering.rs` and `canvas_item.rs` (which tooltips are anchored or inline);
`laboratory/{workspace,isolation}.rs` (pause and resume); `effect.rs` (where it is installed). No i18n keys.

A visibility deadline: an element with a time limit hides itself a set time after it appears. In the product its only
user is the tooltip: the names of icon-only buttons in item menus (shown on hover or keyboard focus) and, when the
tooltip setting is on, the texts behind the small info marks.

**What it does**

| # | Behaviour |
| --- | --- |
| TL1 | A tooltip hides 10 seconds after it appears: icon-button names in item menus (inline tooltips, on hover or keyboard focus) and info-mark tooltips (only when the tooltip setting is on, off by default) |
| TL2 | The names of toolbar buttons (anchored tooltips) never time out; they hide when the button is pressed, the pointer or focus leaves, or the button is clipped out of view |
| TL3 | The countdown starts once the tooltip is placed and visible, and starts again each time it is shown anew (another control, another text or another place) or its limit changes; hiding it or removing its limit cancels it; frames in which nothing changes do not extend it |
| TL4 | At the deadline the element hides; if the keyboard focus was inside it, the focus is cleared |
| TL5 | An expired element stays hidden until it is shown again |
| TL6 | No checking per frame: one timer for the earliest deadline wakes the interface once; with no deadline nothing runs. **changed** |
| TL7 | The sandboxed Laboratory pauses every deadline while it is open and shifts them by the time it was open; a scoped Laboratory lets them run |
| TL8 | A control may carry its own tooltip duration (zero hides at once); nothing sets one today, so every limit is 10 seconds |
| TL9 | Absent: a visible countdown, a setting for the duration, any user other than tooltips |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| TL6 | a process-wide thread wakes the whole interface at the next deadline; the next frame hides the element | the Stage holds the 10-second timer and hides the tooltip itself; Content is not woken | **changed** (`05ac` §5) |

---

## K. Karma ("Karma Castle")

Sources: `native/karma_castle.rs`, `karma_castle/{ui,incoming,persistence,preview_ui,history_ui,tests}.rs`,
`karma_castle/ui/{list,panels,choices,readings}.rs`, `karma_castle/schedules_ui.rs` and
`schedules_ui/{form,choices,outcomes,presentation}.rs`, `karma_castle/commands_ui.rs` and
`commands_ui/presentation.rs`, `karma_castle/ailuros_ui.rs` and `ailuros_ui/{presentation,setup,tests}.rs`,
`ailuros_ui/setup/tests.rs` (10,757 lines); the view models `presentation-models/src/karma.rs` and
`karma/{suggestions,transfers,schedules}.rs`; the backend it calls (`engine/src/{karma_editor,karma_history,
karma_schedules,karma_preview,karma_execution,commands,signal_endpoints,signal_streams}.rs`,
`engine/src/actions/dispatch/karma/*`, `actions/dispatch/{signals,organ_management}.rs`,
`nucleus/src/karma/{rule_field,condition,scheduled_change}.rs`, `protein/src/karma_rules.rs`,
`protein/src/sources/frequency.rs`, `protein/src/transfers/query_context.rs`); `practice_cells.rs`,
`cell_bridge/{recovery,replies}.rs`; `edit_mode.rs` and `sand_store.rs` (store entry), `workspace.rs`,
`workspace/recovery.rs`, `canvas_host/snapshot.rs`, `component_push.rs` and `component_push/composition.rs`; the
components that open it (`demeter_castle.rs`, `time_castle/events.rs`, `transfer_castle/karma.rs`,
`instinct/habit_ui.rs`); the tutorial (`instinct/practice/{automation,commitments}.rs`,
`institute/trails/Lince.lingua`); `laboratory/{catalogue,interface}.rs`. It has no i18n keys of its own (every
label is English; the firmware setup's "Licenses and credits" is the shared key `Licenses`) and 13 Laboratory
cases (the castle's `tests.rs`); the Laboratory's interface run keeps only the execution-status case.

The castle is the product's Karma editor: a table of automation rules, each a condition (a quantity calculated
from numbers, Record quantities, Frequencies and other readings), a threshold (whether that quantity fires) and a
consequence (which Record changes, and how), edited cell by cell with suggestions, shared fields and live readings
on hover. Four header buttons open panels inside the same scroll: Scheduled changes (one change, or a start and
an end, at dates), Simulation (the unsaved rules run on copied data), Commands (saved commands and their numeric
samples) and Ailuros (device access for external Signals, with an ESP firmware setup below it). Rule history has
no control of its own: only the tutorial shows it. The castle edits rules (Karma recurrences with condition,
threshold and consequence fields); the typed Karma programs of `crates/karma` (`CreateKarmaProgram` and its
siblings) are not used by it.

**What it shows**

| # | Behaviour |
| --- | --- |
| K1 | Store entry "Karma Castle", "Condition, threshold, consequence. Reuse fields and watch live readings.", "980 × 620"; placed empty at the view's centre in the active workspace |
| K2 | A frame 980 × 620 by default. A header row: the title "Karma", the rule controls (K24, K27, K32), then at the right the panel buttons "Scheduled changes", "Commands", "Ailuros", "Simulation" (each opens and closes its panel) and a filter field with a magnifier icon (K25) |
| K3 | Under the header, the execution line, first "Checking Karma execution…" (K8) |
| K4 | Below, one area scrolling both ways: the column headings, the new-rule row and the questions (when present), the rules, then the panels in this order: Scheduled changes, Simulation, the history text, Commands, Ailuros Signals and the firmware setup. Every panel starts closed |
| K5 | A status line at the bottom, hidden while empty; requests, refusals and the Commands and Ailuros panels write to it |

**Its data**

| # | Behaviour |
| --- | --- |
| K6 | Four live lists start when the castle opens: every Karma rule; every Record of the Cell (id, slug, head, quantity, numeric extensions); every Frequency (all its fields); every Transfer (id, slug, head, parties, promises, Karma state) plus the Transfer context row (the acting Person). Each update carries the whole list again; an unchanged list changes nothing on screen. **changed** |
| K7 | Rules are listed newest first. Only rules with a condition appear; rules whose target Record is deleted, or whose target or condition inputs the Person may not read, are left out; a Transfer rule appears only when its Transfer is visible and each consequence names one of its participants |
| K8 | The execution line is checked again every 5 seconds while the castle is open: "Karma is running on this Cell."; "Karma is not running: {reason}. Check My devices and Karma authority." with the reasons "The Organ roster is expired or no longer authorized", "This Cell has no Karma execution permission in the signed Organ roster", "Karma is stopped on this Cell" (otherwise "Execution is unavailable"); after a runtime failure "Karma is retrying: {message}" or "Karma stopped: {message}"; "Could not check Karma execution: {message}" or "Could not check Karma execution." **changed** |
| K9 | Rule rows that cannot be read: "Could not read rules: {error}" in the status; the table keeps the rules it had. When rules arrive and nothing is pending, the status clears |
| K10 | A lost connection shows "The connection to this Cell stopped. Your drafts are still here."; the rule request in flight is forgotten (drafts and edits stay); a panel waiting for an answer (schedules, simulation, commands, device access) keeps waiting, its controls ignored, until the castle is reopened; the four lists are not asked for again after reconnecting. **changed** |
| K11 | A list or request that cannot be sent shows its reason in the status: "No Cell connection", "The sample Cell is disconnected.", "The Cell is busy or disconnected. Retry when it is available.", "Saving is unavailable in the Laboratory" |

**The rules table**

| # | Behaviour |
| --- | --- |
| K12 | Column headings "Name", "Slug", "Condition", "Threshold", "Consequence"; the last three each have an info button ("About Condition", "About Threshold", "About Consequence") showing a one-line tooltip |
| K13 | The tooltips: "The condition calculates a quantity from numbers, record quantities and frequencies. For example, @balance * freq(@weekly) uses the balance when the weekly frequency fires. startup(@local-cell) is 1 when this Cell starts after boot and 0 otherwise."; "The threshold decides whether the calculated quantity should trigger the consequence. Use >0 for positive values, >=10 for at least ten, !=0 for any nonzero value, or always."; "The consequence chooses the record to change. @target sets its quantity to the calculated value; @target: command("…") runs a command on that record." |
| K14 | A first column of 29 px holds the selection boxes; its heading box is "Select all rules" |
| K15 | Each column is as wide as its widest cell over the heading, the new-rule row and every rule, so all rows line up; a row fits one line. **changed** |
| K16 | Each rule is a row: a box "Select {label}", the name, the slug as "@slug" (blank without one), then the condition, threshold and consequence as written. {label} is the name, else the slug, else the rule's id |
| K17 | Every rule is in the table at once: no pages, no limit. **changed** |
| K18 | In the three field cells each "@name" token outside quotes is drawn in the accent colour and has a live hint (K45–K50) |
| K19 | Pointing at a row, or focus inside it, shows two small buttons at its top corners: a stop icon "Pause rule" (a play icon "Resume rule" for a paused rule) at the left and a close icon "Delete {label}" at the right; hidden otherwise and while a rule request is pending |
| K20 | A rule's paused state shows only in that hover button; nothing else in the row tells active from paused |
| K21 | An empty table shows only the headings: no message |

**Selecting**

| # | Behaviour |
| --- | --- |
| K22 | A row's box selects or unselects it. "Select all rules" selects every rule the filter shows, or unselects them all when all are selected; the heading box shows a check (all), a minus (some) or an empty square (none) |
| K23 | Selected rules that disappear are unselected. The selection is not saved |
| K24 | With at least one selected rule shown and no rule being created or edited, the header shows "Pause selected" (disabled when every selected rule is already paused) and "Delete selected"; both act only on selected rules the filter shows |

**Filter**

| # | Behaviour |
| --- | --- |
| K25 | The filter field (200 px, one line, at most 256 characters, named "Filter rules") keeps the rules whose "{name} {slug}" or any field's text contains the typed text, ignoring case and surrounding spaces; it never hides the new-rule row. **changed** |
| K26 | The filter is saved with the castle. A Karma Castle shown by a consequence or a composition (component state `{"kind":"karma","search":"…"}`) starts with that text, and a composition part captures it back; the habit helper's "Open Karma" opens one filtered on the previewed habit's rule slug |

**Creating a rule**

| # | Behaviour |
| --- | --- |
| K27 | A "+" button ("Create a rule") in the header, shown while no rule is being created or edited, opens an empty row above the rules and scrolls to the top; the header then shows "Create" and "Cancel" |
| K28 | The new row has five fields: "Name (optional)" and "Slug (optional)" (captions above them, 256 characters each), then Condition, Threshold and Consequence (16,384 characters each); one line each; named "Name", "Slug", "Condition", "Threshold", "Consequence" |
| K29 | While a rule is being created, no rule cell opens for editing |
| K30 | "Cancel" discards the new rule and every open edit, and clears the status |

**Editing rules**

| # | Behaviour |
| --- | --- |
| K31 | Pressing a rule's cell (name, slug or a field) opens an editor over that cell, keeping the row's size, and focuses it; the cells are buttons named "Edit {condition, threshold, consequence, name or slug} for {label}" |
| K32 | Several rules can be edited at once: pressing a cell of another rule keeps the earlier edit; only the last pressed cell shows an editor, the other edited rules show their edited text; the header shows "Save" and "Cancel" |
| K33 | An edit starts from the rule's saved name, slug and fields; a shared field (K44) stays linked until its text changes |
| K34 | Enter and Escape in a field act only on the suggestion list: saving and cancelling are by the header buttons |
| K35 | After "Rule changed. Refresh before saving." there is no refresh control: an edited row keeps showing the draft; the user cancels the edit (the row then shows the newer rule) and edits again |

**Field suggestions**

| # | Behaviour |
| --- | --- |
| K36 | A focused Condition, Threshold or Consequence editor (new or edited) shows a list under it (at least 180 px wide, at most 220 px tall, scrolling), updated as the text or the cursor changes; none for Name and Slug, none while a rule request is pending. **changed** |
| K37 | First, up to 12 "Link · {source}" entries: saved fields of the same kind, from any rule, whose text contains the text before the cursor (ignoring case), one per shared field |
| K38 | Then up to 16 elements containing the last token before the cursor (the part after a space or `(` `)` `*` `/` `+` `=` `,`). Condition: "+", "-", "*", "/", "(", ")", "1", "quantity(", "value(", "sum(", "sum_pos(", "sum_neg(", "signal(", "query_command(", "freq(", "extension(", "@slug" for every Record with a slug, `extension(@slug, "namespace", "property")` for every numeric extension, "freq(@slug)" for every Frequency with a slug; sorted, without duplicates |
| K39 | Threshold: "!=0", "always", ">0", ">=1", "<0", "<=0", "==0", matched against the whole text; choosing one replaces the whole field |
| K40 | Consequence: ": activate-fiote", `: command("")`, ": run(@command)", `: show({"kind":"record","mode":"full"})`, the same with `"mode":"description"` and `"mode":"call"`, `: show({"kind":"record","mode":"call","start_call":{"thread":"thread","person":"me","media":"audio"}})`, `: show({"kind":"text","text":"Reminder"})`, `: show({"kind":"karma","search":""})`, `: show({"kind":"frequency","search":""})`, and "@slug" for every Record |
| K41 | Then up to 16 Transfer entries, matched on their text or their label. Condition, per visible Transfer T: "transfer_revision(@T)", "transfer_active(@T)", "transfer_published(@T)", "transfer_ready(@T)", and per participant P "agreement_level(@T, @P)", "agreement_changed_at(@T, @P)", "agreement_age(@T, @P)". Consequence, only where the acting Person P takes part: "@T: agreement(@P)", "@T: agreement(@P, 0)", "… 1)", "… 2)", "@T: agreement(@P, 2, 3d)", "@T: publish(@P)", "@T: repeat(@P)", `@T: repeat(@P, "publish")`, `… "commit")`, `… "activate")`, "@T: reopen(@P)", "@T: reopen(@P, 14)" and `@T: activate(@P, @promise, "$occurrence")` per promise |
| K42 | Labels: the entry's text; an extension entry adds " · {current value}"; Transfer and Person ids are replaced by their names |
| K43 | Up and Down move the highlight (wrapping; the first starts highlighted), Enter applies it, Escape hides the list until the text or the focus changes; keys are ignored with Ctrl, Alt, Super or Shift held, while composing or pasting; pressing an entry applies it. Focus stays in the field |
| K44 | Applying an element inserts it at the cursor: a selection is replaced; a partly typed token is completed; inside an open `extension(` the call is replaced; inside an open `freq(` only the name is completed, without nesting. Applying "Link · …" makes the field shared: it shows that text and saves as a reference to that field at its revision, so a later change of the shared field reaches every rule using it; typing in a linked field, or inserting an element, turns it into a copy |

**Live readings**

| # | Behaviour |
| --- | --- |
| K45 | Each accented token has a hint built from the live lists (K46–K48); before its first update it reads "Loading reading…" |
| K46 | A Frequency token: "Next: {YYYY-MM-DD HH:MM:SS ±HH:MM}" in local time, then "In {d}d {hh}h {mm}m {ss}s" or "Due now · waiting for the scheduler"; an unscheduled one: "Frequency: {status} · no scheduled beat" ("inactive" when unknown). While pointed at, the countdown moves every second |
| K47 | A Record token: "{head}" and "Current quantity: {quantity}" ("unavailable" without one; the slug when it has no head); a token naming nothing readable: "Record unavailable or not readable" |
| K48 | A token inside a reading call (`sum(@balance, 30d)`, `extension(@x, "ns", "p")`, …): while pointed at, the whole reading is evaluated now on the Cell, at most once a second, adding "{reading}: {value}" ("No reading" without a value, or the refusal). **changed** |
| K49 | Readings follow the rule's saved bindings: a token is read from the Record the rule bound it to, and the consequence's target from the rule's resolved target Record |
| K50 | Values come from the live Record and Frequency lists, so an open hint follows changes. **changed** |

**Saving**

| # | Behaviour |
| --- | --- |
| K51 | "Create" or "Save" first checks the slug (empty, or dot-separated parts of lowercase letters, digits and hyphens, each starting with a letter or digit) and the limits (name and slug 256 bytes, fields 16,384 bytes): "Use an optional lowercase slug with letters, numbers, hyphens or dots" |
| K52 | It then saves the new rule, or else the first open edit, based on the rule's revision: "Saving…" in the status; every editor, box, cell and button of the table is disabled and every table control (also the four panel buttons) is ignored until the answer. **changed** |
| K53 | Success: that draft and its editor close and the next open edit is saved the same way, until none is left; the status clears; the table shows the saved rule when the list next arrives. Backend warnings are not shown. **changed** |
| K54 | A refusal stops the run; every draft stays open; the status shows the reason as sent, e.g. "conflict: Rule changed. Refresh before saving." **changed** |
| K55 | Backend refusals: "Use a rule name of at most 256 bytes without control characters", "Use a lowercase rule slug with letters, numbers, hyphens or dots", "Fields must contain 1–16384 bytes", "A condition is required", "A condition can contain at most 4096 bytes", "This condition is too deeply nested or has too many operations" (nesting 32, 128 operators), "Rule not found", "Rule changed. Refresh before saving.", "Shared field not found", "Shared field changed. Refresh before saving.", "Shared field is no longer in use", "Shared condition is missing", "Shared condition has conflicting bindings", "Shared consequence has conflicting targets", "A request ID is required", the threshold's and consequence's own errors (K57, K58), permission refusals ("forbidden: …") |
| K56 | A saved rule keeps its name and slug trimmed; a new rule starts active |

**What the three fields accept**

| # | Behaviour |
| --- | --- |
| K57 | Threshold: "always", "!=0" (any nonzero value), ">N", ">=N", "<N", "<=N", "==N" with a decimal N; otherwise "cannot read that condition: `{text}` is not a gate" or "cannot read that condition: `{text}` has no number" |
| K58 | Consequence: "@target" (its quantity becomes the calculated value), "@target = N" or "@target = result", "@target += N" or "+= result", `@target: command("…")` (runs that shell command), "@target: run(@command)" (runs a saved command), `@target: show({…})` (shows a component: a Record in full, description or call mode with an optional automatic call, a text, a Karma, Frequency or Transfer castle with a search, the calendar, an Area, a button or a composition), "@target: activate-fiote", the Transfer forms of K41, or a JSON object with a target and a list of consequences. Refusals: `Use @record to save the calculated quantity, or @record: command("…")`, "Choose a target Record", "Choose the same Transfer in the destination and each consequence", "Invalid component state: {detail}", `Use command("shell command")`, "Quote the command: {detail}" |
| K59 | Condition: numbers, + − * / and parentheses, "@slug" (a Record's quantity) and readings: quantity, value, sum, sum_pos and sum_neg (with a period such as 30d), signal, query_command, freq, startup, extension, the Transfer readings of K41, and readings the suggestions do not offer (promise_state, hours_since_fact, confidence, demand, projected, distance, assertion readings). Errors: "cannot read that condition: …", "no such reading: …", "nothing here is called …", "that number is too large to work with", "divided by zero", "{reading} needs a period, like 30d" |

**Pausing, resuming and deleting**

| # | Behaviour |
| --- | --- |
| K60 | A row's pause or resume button asks above the rules "Pause {label}?" or "Resume {label}?" with "Pause" or "Resume" and "Cancel" ("rule" when the rule is gone) |
| K61 | "Pause selected" asks "Pause {label}?" for one rule or "Pause {n} selected rules?", with "Pause" and "Cancel"; only selected rules that are not paused count |
| K62 | A row's delete button asks "Delete {label}?"; "Delete selected" asks "Delete {label}?" or "Delete {n} selected rules?"; with "Delete" and "Cancel" |
| K63 | Asking to delete withdraws a pause question and the reverse; opening a cell for editing or "+" withdraws both |
| K64 | Confirming pauses, resumes or deletes one rule at a time, each waiting for its answer, every table control frozen meanwhile. Pausing and resuming are based on the rule's revision; deleting has no revision check. **changed** |
| K65 | Each deleted rule leaves the table as soon as its deletion is confirmed, and its open edit closes |
| K66 | A refusal stops the run with its reason in the status: after a pause refusal the remaining pauses are dropped; after a delete refusal the delete question shows again for the rules not yet deleted. **changed** |
| K67 | Refusals: "conflict: Cancel the scheduled change to stop its remaining work. Its Rule and outcomes are kept in history." (a rule kept by a schedule), "unknown record `{id}`", a stale revision ("conflict: … recurring rule was changed by someone else"); resuming checks the rule's permissions again. A paused rule does no new automatic work; changes already made stay |

**Rule history**

| # | Behaviour |
| --- | --- |
| K68 | The castle has no history control. Only the tutorial's "Pause and inspect the Rule" step reads a rule's last 10 applications into a text below the Simulation panel: "Reading Rule history…", then per application "{at} · revision {r} · {status}", "Condition: {source}", one "{function}(@{reference}) = {value or error}" per reading, "Computed {x} · Threshold passed" (or "blocked") " · carried {y}", the reason (or "No evaluation evidence was recorded for this application"), and per consequence "Consequence {position} · attempt {n} · {status}" with its reason; applications are separated by a blank line. **changed** |
| K69 | No applications: "This Rule has no recorded applications"; no data: "No Rule history returned"; refusals as sent ("conflict: Choose 1–100 Rule applications", "forbidden: This historical evaluation has unavailable inputs") |

**Scheduled changes**

| # | Behaviour |
| --- | --- |
| K70 | "Scheduled changes" opens and closes a panel headed "Scheduled changes" with "One change", "Start and end" and "Refresh outcomes" |
| K71 | Every schedule is read when the castle opens, after each schedule save, on "Refresh outcomes", and whenever any rule, Record, Frequency or Transfer changes, also while the panel is closed; a schedule read in progress blocks the schedule controls. **changed** |
| K72 | Each schedule: "{name} · revision {r}" (" · cancelled" when cancelled), with "Edit dates and changes" and "Cancel future changes" unless cancelled |
| K73 | Under it, its latest 50 boundaries: "{once, start or end} · {date in UTC, RFC 3339, or "Unknown date"} · {status}" with " · {reason}"; statuses pending, applied, failed, blocked, retired, expired; "Open Rule" when the boundary has a rule (opens that rule's consequence for editing in the table); "Retry original occurrence" on a current failed or blocked boundary; "Showing the latest 50 boundary outcomes." when there are more. **changed** |
| K74 | "One change" or "Start and end" opens a new editor, replacing an open one without asking: "Schedule name" ("Scheduled change", 256 characters), a "Change / start" section and, for a range, an "End (the example sets the current quantity to zero)" section; "Save schedule", "Close editor"; the note "Dates and outcomes stay saved when the forecast cache is rebuilt. Cancelling future work leaves the current quantity as it is." |
| K75 | Each section: "After a duration", "Date with offset", "Local date" (how its date is given; after a duration by default); a date field named by its mode — "Duration from saving (for example 3d)" ("1d", "2d" for the end), "Date and time with UTC offset", "Local date and time" (256 characters); and "Consequence (for example @room = -1)" ("@room = -1", "@room = 0" for the end; 16,384 characters) |
| K76 | A local date adds "Timezone" ("UTC"), "Missing time: refuse" or "Missing time: shift forward" and "Repeated time: first" or "Repeated time: second" (each press toggles; refuse and first by default) and "Resolve local date" |
| K77 | "Resolve local date" asks the Cell which installed timezone rules resolve the date, showing "Saving the schedule…" meanwhile: one answer is applied ("Local date resolved with the installed timezone rules"); several show "Use {UTC date} · timezone rules {version}" buttons ("Choose the resolved date and timezone rules"); a date edited meanwhile: "The date changed; resolve it again"; none: "conflict: No installed timezone rules resolve this date with the selected gap/fold choices". **changed** |
| K78 | With an acting Person, each section offers the Transfer consequence templates of K41 as buttons labelled with names; pressing one fills that section's consequence |
| K79 | "Save schedule" checks first: "Enter a schedule name and valid fields"; durations of a number with s, m, h or d (decimals allowed) or a whole number of ms ("Use a duration such as 3d, 2h or 500ms", "Use a positive duration", "Duration is too large"); "Use a date with its UTC offset, such as 2030-01-01T09:00:00-03:00"; "Use a local date and time such as 2030-01-01T09:00"; timezone errors; consequence errors (K58) |
| K80 | Saving shows "Saving the schedule…"; success closes the editor, reads the schedules again and shows "Schedule saved; outcomes will update here"; a refusal shows its reason and keeps the editor. While any schedule request is pending, schedule controls are ignored. **changed** |
| K81 | Backend refusals (with "conflict: "): "Use a schedule name of 1–256 bytes", "Use one change or an ordered start/end pair", "The start must precede the end", "Choose a future date; overdue dates belong to recovery of saved work", "Schedule changed or was cancelled; refresh before saving", "Keep this schedule's one-change or range shape; create a new schedule to change it", "This boundary already ran or expired; inspect or retry its pending outcome, and create a new schedule for another change", "This local date does not exist; choose another date or shift forward", "This local date occurs twice; select its first or second occurrence", "Install the selected timezone artifact before saving this local date", "Scheduled Transfer consequences must name the selected target", "Schedule not found", "A new schedule has no previous revision" |
| K82 | "Edit dates and changes" loads the schedule's current boundaries into the editor (an "after" date shows as milliseconds, e.g. "86400000ms"; an unchanged boundary keeps its saved date); "Schedule boundaries are unavailable" when it cannot |
| K83 | "Cancel future changes" cancels at once, without a question, based on the schedule's revision; remaining work stops and quantities stay ("conflict: Schedule changed; refresh before cancelling") |
| K84 | "Retry original occurrence" retries a failed or blocked boundary ("Only a failed or blocked boundary can be retried", "The Rule changed or was paused after the failure; edit the schedule instead of retrying old work", "An interrupted effect has an uncertain result; inspect it before retrying", "Failed boundary has no occurrence", "Schedule changed; refresh before retrying", "Current boundary not found") |
| K85 | Each saved boundary is also an ordinary rule in the table, named "{schedule name}: {once, start or end}"; deleting it is refused (K67) |

**Simulation**

| # | Behaviour |
| --- | --- |
| K86 | "Simulation" opens and closes a framed panel "Simulate unsaved Rules" with six fields: "Simulated span (1d or 100y; a year is 365 days)" ("1d"), "Maximum Rule evaluations" ("100000"), "Real running span (for example 1m; empty = no limit)" ("1m"), "Final values: comma-separated Records (empty = Rule targets)" (empty), "Controlled inputs" ("[]", JSON over three lines, 65,536 characters), "Saved check set ID (optional)" (empty); the others one line of 2,048 characters; at most 640 px wide |
| K87 | Buttons "Run unsaved Rules", "Use Simulation checks and limits", "Open Simulation"; the note "The run uses copied data. Saving a Rule does not fire it: add an occurrence input or a quantity change when needed. Saving live edits is separate."; an output text below |
| K88 | "Run unsaved Rules" runs the new rule and every open edit (1 to 32) on a copy of the Cell's data, with the spans and limits, the inputs ("quantity", "extension", "command-response" or "occurrence" entries, each with an "after_ms" inside the span), the final-value Records (a leading "@" dropped) and the checks; nothing is saved |
| K89 | Spans are whole numbers with ms, s, m, h, d, w or y (365 days), or plain milliseconds: "Use a whole span such as 1d, 100y, 1m or 500ms"; "Enter a whole number for each Simulation limit"; "Invalid controlled inputs: {detail}"; "conflict: Use 1–32 proposed Rules and a bounded set of inputs and readings" (for instance with no rule open); "conflict: Invalid Simulation limits or input time" (evaluations 1–10,000,000, real span up to 12 h, inputs inside the span) |
| K90 | While it runs: "Simulating the captured unsaved Rules…"; one run at a time ("Simulation is still running"); a run cannot be stopped. **changed** |
| K91 | The result's first line: "{reason} at {UTC date} · {n} evaluations" (" · incomplete coverage"), the reasons being "Reached the chosen end", "Reached the Rule evaluation limit", "Reached the running time limit", "Stopped at a broken restriction", "Stopped before an unsupported action", "Stopped by request", "Stopped after a refused or failed action", "Stopped at a Simulation limit" |
| K92 | Then a line per final value, "{name} = {value}" ("Unavailable"), or for a Transfer "{name} · revision {r} · active (or inactive) · published (or unpublished) · ready (or not ready) · {Person} level {n}, …"; "First broken restriction: {check} at {virtual ms} · {detail}" with "{Record}: expected {x}, found {y}", "{Rule} was refused" or "See the restriction and contributing Rules"; cycles "Feedback cycle: …", "Feedback that settled: …", "Recurring sequence: …" (rule names joined by " → "); unsupported actions as written. Names are Record heads or rule names, else ids |
| K93 | Errors: the backend's message ("conflict: This host has not installed the Simulation service", "conflict: A Simulation cannot start another Simulation", permission refusals), "Could not read Simulation result: {detail}", "Simulation returned no report" |
| K94 | When a captured draft changes, any of the four lists changes, or the Cell's data changed during the run, the result stays, prefixed "Earlier draft or data · " |
| K95 | "Use Simulation checks and limits" needs exactly one Simulation Castle in this workspace ("Open one Simulation Castle in this workspace to choose its checks and limits"); it copies that scenario's span (as milliseconds), evaluations, real span, checks, start, checking, step and evidence limits and shows "Simulation checks and limits selected for this draft"; a scenario that cannot be read shows its error. **changed** |
| K96 | "Open Simulation" opens a new Simulation Castle on the current data at the view's centre. **changed** |
| K97 | For the tutorial a run counts as confirmed when it is current, finished, has no broken restriction, has full coverage and nothing unsupported |

**Commands**

| # | Behaviour |
| --- | --- |
| K98 | "Commands" opens and closes a panel "Commands and numeric samples" with "New command" and "Refresh results", and the note "query_command(@source) runs a fresh numeric query. signal(@source) reads its saved successful sample. @target: run(@source) runs a saved command as a consequence." |
| K99 | The list stays empty until "Refresh results" is pressed or a save or run is accepted. **changed** |
| K100 | Each command: "@{slug} · saved value {sample}" (its id without a slug, "unavailable" without a sample), "Edit command", and "Run numeric test" (a limited command) or "Run command" (no time limit); then its last 5 runs "{at} · {status} · {error, value or output}" with " · {stderr}" |
| K101 | "New command" (it also opens the panel) shows the editor: "Fixed shell script" and "Executable and arguments" (the mode), "Slug", "Name" (256 characters each), "Fixed shell script" or "Executable" (three lines, 16,384 characters), "Literal arguments as JSON (executable mode)" (16,384), "Execution Cell UID (empty selects this Cell)" (256); "Time limit: 30 seconds" or "Time limit: none" (a toggle, 30 seconds by default); "Save command", "Close editor" |
| K102 | "Edit command" fills the editor from the command: mode, script or program, arguments, host and time limit |
| K103 | "Save command": "Arguments must be a JSON list of strings: {detail}"; a command is saved as a Signal Record with its script, or its program and literal arguments, its host and its limit; refusals (with "conflict: ") "Use a nonempty command with at most 16 KiB of configuration and 128 arguments", "Choose a valid command slug and name", "No local Organ for this execution host", "Execution host needs a signed Organ roster", "Choose an enrolled execution Cell", "Command changed; refresh before saving", "Command was deleted" |
| K104 | Running a limited command is a numeric test: its output must be one number, which becomes its saved sample, and it fails after 30 seconds ("Command exceeded 30000 ms"); an unlimited command runs without a limit; refused while Karma may not run on this Cell ("forbidden: {reason}" with a reason of K8, or "forbidden: Karma execution is disabled") |
| K105 | An accepted save or run shows "Command accepted. Refresh results to inspect its outcome." and reads the list again; an accepted save closes the editor. **changed** |
| K106 | One command request at a time; command controls are ignored meanwhile; refusals show in the status. **changed** |
| K107 | Run statuses include queued, running, completed, failed and indeterminate ("Worker stopped after starting this command; inspect before retrying") |

**Ailuros: device access**

| # | Behaviour |
| --- | --- |
| K108 | "Ailuros" opens and closes the "Ailuros Signals" panel with the firmware setup below it; opening reads device access |
| K109 | "Enroll device", "Refresh access"; the note "Each device can update only its granted Signal. Access starts disabled. Use an access token or signed requests; private keys stay on the device."; "Server identity: {audience}" once known |
| K110 | Each device: "{name} · disabled (or expired, or enabled) · {n}s cooldown · {min} to {max}"; "Edit access", "Use for firmware setup", "Copy setup", "Issue token", "Copy issued token" (once a token was issued for it), "Disable" or "Enable"; "Device {id} · Signal {id} · access generation {n} · sequence {n}"; "Last accepted reading: {UTC date, or none} · expires: {UTC date}" |
| K111 | "Enroll device" or "Edit access" opens the editor: "Device name", "Optional device public key · P-256 compressed SEC1, lowercase hex", "Signal slug · existing or new" (enrolling; editing shows the "Granted Signal UID" as text), "Minimum seconds between readings (1–86400)" ("60"), "Minimum accepted value" ("0"), "Maximum accepted value" ("100"), "Access expiry · RFC3339 date and time" (now plus 90 days); 128 characters each; "Save access", "Close editor" |
| K112 | "Save access": "Cooldown must be an integer number of seconds"; an enrolled device starts disabled, and a new slug creates its Signal Record; refusals "Choose a name, a 1–86400 second cooldown, an ordered value range and an expiry within one year", "Use a compressed SEC1 P-256 public key (33 bytes)", "Use a canonical decimal string", "Choose a valid new Signal slug", "Signal endpoint enrollment limit reached" (256 devices), "Choose a local Signal", "Disable the endpoint before replacing its identity", "Endpoint changed; refresh before saving", "Create the local Organ first", "forbidden: Signal endpoint access refused". A confirmed save closes the editor; a new key starts a new access generation |
| K113 | "Enable" or "Disable" ("Renew access expiry before enabling this endpoint"). "Issue token" makes a new 64-character token, starts a new access generation and resets the sequence ("Renew access expiry before issuing a token", "Endpoint changed; refresh before issuing a token"): "Access token issued; copy it before closing this castle"; the token lives only while the castle is open |
| K114 | "Copy issued token": "Access token copied". "Copy setup" copies the device's setup JSON (audience, device, signal, key epoch, last sequence, cooldown, path "/ailuros/readings", stream path "/ailuros/streams/{signal}"): "Endpoint setup copied; add your public HTTPS server address in firmware". "Clipboard is unavailable" |
| K115 | Each request shows "Waiting for Lince to confirm device access…", then "Device access confirmed by Lince"; one at a time, device and setup controls ignored meanwhile; "Could not read device access; refresh to retry", "Device response unavailable; refresh to retry"; refusals as sent. **changed** |
| K116 | The list is read only on opening and on "Refresh access" (each answer carries the whole list). **changed** |

**Ailuros: firmware setup**

| # | Behaviour |
| --- | --- |
| K117 | "Install and connect firmware", with "USB setup, Wi-Fi video, then wall USB power. The selected Cell receives the Signal. Firmware keys stay on the ESP." |
| K118 | "Find USB devices", "Probe selected ESP", "Inspect installed firmware", "Open USB setup"; found ports as "Select {path}" buttons (up to 128) that fill "Selected serial port" |
| K119 | Fields "Selected serial port", "Editable firmware project folder", "Device name" ("ESP camera"), "Signal slug" ("esp-camera"), "Destination Cell HTTPS origin", "Wi-Fi SSID" (4,096 characters each) and "Wi-Fi password" (masked, one mark per character up to 32, never saved) |
| K120 | "Create ESP32-S3 base project" and "Create GOOUUU ESP32-S3-CAM V1.5 project" (one per built-in board profile, or the profile's error); "Choose project folder" (a folder dialog "Choose an empty or existing Lince firmware project folder"), "Load board profile", "Edit firmware" (opens main/main.c of the project in an IDE Castle), "Firmware resources" (resources.json), "Compile firmware", "Install compiled firmware". **changed** |
| K121 | "Enroll device and prepare Signal", "Prepare selected Signal", "Provision and enable", "Read device status", "Open Video Castle" |
| K122 | A selection line, first "Inspect the installed firmware, then enroll or select its device above."; "Use for firmware setup" on a device: "Selected device {id}. Inspect its firmware before provisioning." |
| K123 | "Camera, trust and workflow settings" shows or hides the note "Choose hardware through the project board.json. Confirm its wiring before provisioning. Supply CameraPins JSON with data[8], xclk, pclk, vsync, href, sda, scl, pwdn and reset. Use -1 only for absent power/reset pins. Memory and clock settings follow the board profile when compiling." and the fields "Custom CA PEM (empty uses firmware CA bundle)", "Time server" ("pool.ntp.org"), "Verified camera pin map JSON", "Frame width" ("320"), "Frame height" ("240"), "Frames per second" ("5"), "JPEG quality (10–63)" ("12"), "Workflow: camera, scalar or custom" ("camera"), "Scalar sample value" ("12.5"), "Scalar interval seconds" ("60"), "Custom workflow name" ("scalar-demo"), "Custom workflow settings JSON" (`{"value":"12.5","interval_seconds":60}`), "Custom Signal output: scalar or jpeg" ("scalar") |
| K124 | "Confirm camera wiring": "Camera pin mapping confirmed for this setup. Changing it requires confirmation again." ("Enter the verified camera pin map in workflow settings first", or the pin map's own error). Changing the port, the project or the pin map clears the confirmation; changing the port also forgets the inspected firmware, the probe and the selected device; changing the project forgets the compiled firmware; loading a profile replaces the pin map and clears both |
| K125 | A status line, announced politely, first "Choose a serial device and an empty project folder. Initial unconfigured firmware permits provisioning; later hold BOOT for two seconds while it is running, then release."; "Licenses and credits" shows or hides the firmware credits (Iroh, ESP iroh provider and DNS adapter, Rustls, RustCrypto Rustls provider, Serialport, ESP-IDF 5.5.2, ESP32 camera driver 2.1.0, ESP WebSocket Client 1.6.1, ESP JPEG 1.3.1, TJpgDec R0.03) and the general ones, 240 px tall, scrolling |
| K126 | Local operations (ports, probe, profile, folder, inspect, USB setup, project creation, compile, install, provisioning, status) run in the background, one at a time: "Local operation running; SDK preparation may take time on first use…". "Cancel local operation" asks it to stop ("Cancellation requested. A hardware write may need cable recovery."; "A Cell request is already submitted; wait for its confirmation."); every other setup control is ignored while one runs or a Cell request is pending. **changed** |
| K127 | Results: "Found {n} serial devices. Select the connected ESP; identical adapters may share a USB identifier."; "Selected {chip} · MAC {mac} · flash {n} bytes. Install writes firmware to this selected device."; "Project folder selected. Create a starter project in an empty folder, or compile an existing one."; "Board profile: {name}. Confirm camera wiring only after checking the selected hardware. {reference}"; "Firmware {firmware} · flash {n} bytes · PSRAM {n} bytes · public key {key} · USB setup open" (or "closed"); "Editable {name} project created. Review board.json and firmware source, then compile." (the workflow becomes camera or scalar); "Firmware compiled. Artifact {fingerprint}. Check the selected serial device before Install."; "Firmware write confirmed. Inspect the running firmware, then enroll its key."; "Wi-Fi connected (or disconnected) · {phase}"; a failure shows its message; a cancelled operation: "Local operation cancelled. The ESP may already have stored configuration; inspect it and review access before enabling."; a port or project changed meanwhile: "Device or project selection changed during the operation; inspect and compile again before proceeding." |
| K128 | Refusals before starting: "Inspect installed firmware before opening USB setup", "Choose an empty project folder", "Compile the selected project first", "Choose compiled workflow firmware for camera setup; device tests and transport qualification have separate installation commands", "Probe the selected ESP and check its hardware identity before installation", "Inspect installed Lince firmware first", "Enter a numeric reading interval", "Enroll or select a device first", "Inspect the connected firmware first", "The connected firmware key differs from this enrolled device", "Enter whole numbers for workflow settings", "Review the actual board wiring, enter its pin map and choose Confirm camera wiring", "Enter a valid CameraPins JSON object", "Enter a custom settings JSON object", "Choose camera, scalar or custom; edit workflow source in the exported project", "Choose a supported workflow and output type before changing the Signal", "Prepare the selected video Signal before provisioning", "Create or select an existing firmware project", "Folder selection cancelled", and the configuration's own checks |
| K129 | "Enroll device and prepare Signal" enrolls the inspected firmware's key as a disabled device (its name, Signal slug, a cooldown of the scalar interval, values −1,000,000 to 1,000,000, expiry in 90 days), selects it and prepares its Signal. "Prepare selected Signal" makes the Signal a JPEG stream (camera, or custom with jpeg output) or a plain value (scalar). Messages: "Waiting for the destination Cell to confirm…", "Signal configuration confirmed. Enter Wi-Fi settings and provision the device.", "Cell did not confirm enrollment", "Cell returned an invalid Signal configuration", "Cell did not confirm the selected workflow's Signal configuration; refresh before provisioning." |
| K130 | "Provision and enable" writes the Wi-Fi network, destination, time server, device identity and workflow to the ESP over USB, then enables the device on the Cell: "Device configuration and access confirmed. Open Video Castle; the ESP can now use wall USB power."; "Configuration stored on the ESP, but access changed during provisioning. Review access before enabling it."; "Cell did not confirm enabled device access; refresh and review access before continuing."; "Cell response was incomplete; refresh access before continuing". The password field empties after a confirmed write, unless it changed since |
| K131 | "Read device status" asks the ESP over USB; "Open Video Castle" opens a Video Castle on the selected device's Signal, 40 px right of and below the castle. **changed** |

**Opened from other components**

| # | Behaviour |
| --- | --- |
| K132 | "Open originating rule" (Time Castle), "Open Karma reminder" (Demeter) and "Edit Rule" (Transfer automation) open a new Karma Castle 40 px right of and below that component, in its workspace, whose rule opens its condition for editing once it arrives; other Karma Castles and their drafts are untouched. **changed** |
| K133 | "Configure reopening Need" and "Configure repeated Transfer" (Transfer automation) open a new Karma Castle with a prepared new rule: "Reopen Need" (condition "1", threshold "> 0", consequence "@{Transfer}: reopen(@{Person})") or "Repeat Transfer" (empty condition, "> 0", "@{Transfer}: repeat(@{Person})"); refusals "Refresh the Transfer before configuring automation", "Choose a participating Person". **changed** |
| K134 | Opened from a component on the practice Cell, it uses the practice Cell too and belongs to the practice |

**The rest**

| # | Behaviour |
| --- | --- |
| K135 | Saved with the workspace: the new rule, every open edit (up to 1,000), the filter, the open schedule editor and the whole Simulation form (its fields and any copied checks and limits), position, size, placement and appearance. Not saved: the selection, questions, open panels, the command and device editors, issued tokens, the firmware setup fields, results and statuses |
| K136 | A saved castle with invalid settings (the limits of K28, K51, K74–K76 and K86, more than 1,000 edits, a Simulation form over 1 MiB) is skipped on restore and reported as "Karma Castles: N skipped (…)" in "Workspace restored with compatible items. …" |
| K137 | A restored castle starts fresh: the lists load again, every panel closed. Closing it ends its four lists and cancels a running local operation |
| K138 | Tutorial "Karma and Rule Castle": "Preview a small Rule" opens a castle holding the new rule "Meet a practice Need" (slug "practice-rule", "@instinct-note", "<0", "@instinct-note = 0") and a Simulation form (span "1m", "100" evaluations, real span "5s", one input setting instinct-note to −2 at once) and runs it, done when the run is confirmed (K97), running it again when it goes stale; "Try the Rule in practice" saves the rule and sets the note to −2, done when the note is 0; "Pause and inspect the Rule" pauses it and reads its history (K68), done when it is paused |
| K139 | Tutorial "Commands and Signals": the castle opens with the command editor filled ("practice-number", "A fixed practice number", "printf '7\n'", "[]"); "Save the sample Command" saves it, done when it is listed; "Run and inspect a Signal" runs it and refreshes the list every 250 ms until a completed run with the value "7" appears. **changed** |
| K140 | In the Transfer commitments lesson a castle opens for the rule "practice-transfer-rule"; its pause step pauses that rule |
| K141 | In the Laboratory every request is refused with "Saving is unavailable in the Laboratory" (the four lists and the execution check too); the local hardware tools with "Local hardware and firmware tools are unavailable in an isolated Laboratory"; a suspended Laboratory workspace ignores every control |
| K142 | Refusals show the reason as sent, with their "conflict: ", "forbidden: " or "store: " prefix. **changed** |
| K143 | Fields, cells, boxes and buttons are reached with Tab and named by their caption; a row's buttons appear when focus is in the row; the main status line is not announced. **changed** |
| K144 | Closed panels stay built and keep their forms; schedules are read again while their panel is closed. **changed** |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| K6, K50, K71, K99, K116 | four whole-row-set lists (every rule, every Record of the Cell, every Frequency, every Transfer) compared whole on each update; schedules read again after any change, even hidden; commands only on "Refresh results"; device access only on opening and "Refresh access" | windowed live queries answered with row changes: rules by window; schedules with their boundaries, commands with their runs and device access as live rows; Records, Frequencies and Transfers only through the completion, reading and naming queries the shown parts need; "Refresh outcomes", "Refresh results" and "Refresh access" go | **changed** (`05f` §3, §7) |
| K8 | the execution status asked every 5 seconds | the execution status is a live row, pushed when it changes; nothing is asked while idle | **changed** (`04` principle 6) |
| K15, K17 | every rule built at once; each column fitted over every row | one virtual list: only rows in view exist; a column fits the widest row built so far and widens as wider rows scroll in (open question Q2) | **changed** (`05u` #31) |
| K52, K53, K54 | one save at a time; "Saving…"; the whole table frozen; open edits saved one after another, stopping at the first refusal; the table updates when the list next arrives | each edited rule saves on its own and its row shows the new name, slug and fields at once; other rules stay usable; a refusal puts the saved values back in that row with the reason beside it and keeps that rule's draft open; the status counts "N saved · k refused" | **changed** (`05f` §8) |
| K64, K66 | confirmed pauses and deletions run one at a time with frozen controls; a refusal stops the rest | after the question, every row changes at once (the pause icon flips, deleted rows go); each refused rule comes back with its reason in its row; the others go on | **changed** (`05f` §8) |
| K25 | the filter runs over the whole loaded list | the filter narrows the rules query (name, slug, field text, ignoring case); same matching | **changed** (`05f` §7) |
| K36 | suggestions computed in the interface from every Record, Frequency, Transfer and rule | a windowed completion query for the token at the cursor, per field kind, with the entries and caps of K37–K42 (12 links, 16 elements, 16 Transfer entries); a newer request drops the older answer | **changed** (`05f` §7, as the assertion editor's completion) |
| K45, K48, K50 | a hint per token; a reading inside a call evaluated again every second while pointed at; quantities from the whole-Cell list | one hint per field cell, shown after the pointer rests 0.35 s, listing each token's reading; each reading is a run that stays under way while the hint shows (latest-only values sent when the Cell's data changes, at most once a second; its text re-encoded only when the value changes), stopped when the hint goes; nothing while hidden; the countdown ticks once a second only while shown | **changed** (`05ag` §A; LF-25) |
| K68 | no history control; only the tutorial shows the last 10 applications as one text | each rule's row has "History": its applications as a live virtual list, newest first, with the same lines | **changed** (`05k` "Rule editor", `05ag` §A) |
| K73 | the latest 50 boundaries and "Showing the latest 50 boundary outcomes." | every boundary in one continuous list | **changed** (`05u` #31) |
| K77 | resolving a local date shows "Saving the schedule…" and blocks the panel | a query: no saving status, nothing blocked; a newer resolve drops the older answer | **changed** (`05ag` §E) |
| K80, K106, K115 | one request per panel at a time, its controls ignored meanwhile | requests overlap, each with its own receipt or refusal; "Enable"/"Disable" shows at once and reverts with the reason on refusal; issuing a token stays a request (its answer is a secret) | **changed** (`05f` §8) |
| K90 | one run at a time, no way to stop it, "Simulation is still running" | a run: "Stop" shows "Stopping…" at once and ends the work; running again, or changing a captured rule or the form, ends the run in flight and drops its answer by its id; nothing restarts by itself (Q4 settled: a run costs up to its real running span); up to four runs at once across castles | **changed** (`05ag` §A; LF-19) |
| K95, K96, K120, K131, K132, K133 | direct calls: reading the Simulation Castle's scenario, opening Simulation, IDE and Video castles; other components spawning this castle | named events inside the boundary: "simulation limits", "open Simulation", "open file", "open Signal video", "open rule", "open rule draft" | **changed** (`05e` §10) |
| K105, K139 | "Command accepted. Refresh results to inspect its outcome."; the tutorial refreshes every 250 ms | "Command accepted"; the run's outcome arrives in its row by itself; the tutorial waits for that row | **changed** (`05f` §3) |
| K126 | a finished local operation is looked for every frame | the operation's result arrives as a message; nothing runs while idle | **changed** (`04` principle 6) |
| K10 | the rule request forgotten, panel requests left waiting, the lists never asked for again | a lost connection resumes by itself; requests in flight end with the connection message; drafts stay | **changed** (`05f` §3) |
| K142 | internal prefixes in refusals | the plain reason | **changed** |
| K143 | the main status is silent | the status is a polite live status; the row's buttons stay reachable by keyboard as today | **changed** (X3) |
| K144 | closed panels stay built; schedules read while closed | a closed panel keeps no components and runs no queries; its unsaved form stays in the castle's settings | **changed** (`05e` §11) |

---

## F. The Frequency Castle

Sources: `native/frequency_castle.rs`, `frequency_castle/{ui,ui/form,ui/list,persistence,tests}.rs`;
`presentation-models/src/frequency/{model,interval}.rs`; the backend it reads and calls
(`protein/src/sources/frequency.rs`, `engine/src/actions/dispatch/karma/{frequencies,entries}.rs`,
`engine/src/karma_control.rs`, `store/src/frequency.rs`, `store/src/karma/frequencies.rs`,
`karma/src/scheduling/{frequency,simple_frequency}.rs`, `karma/src/model/reference.rs`);
`sand_store.rs` (`castle_entry`) and `edit_mode.rs` (store groups); `workspace.rs` and
`workspace/recovery.rs`; `component_push*` and `canvas_host/snapshot.rs`;
`instinct/practice/automation.rs` and the lesson in `institute/trails/Lince.lingua`;
`practice_cells.rs`, `cell_bridge/{recovery,replies}.rs`. It has no i18n keys (every label is
hard-coded English) and 13 Laboratory cases (all of its tests).

It lists the Cell's shared frequencies — the named recurring clocks (Karma Frequencies) that rules,
Signals, Programs, habits and the Calendar read — each with its schedule and a live countdown to its
next beat, as the scheduler has armed it. A simple form creates one ("every N units", optionally
moving forward to chosen weekdays, from a starting date), edits the cadence of the schedules that form
can express, renames the others without touching their schedule, and deletes a frequency nothing uses,
after a confirmation. It does not activate, pause or parameterise frequencies.

**What it shows**

| # | Behaviour |
| --- | --- |
| F1 | Store entry "Frequency Castle", "Create, edit, and delete shared frequencies.", "940 × 700", with a miniature preview, in the store's castle group beside the Karma Castle and Transfer Castle entries; it opens at the centre of the view in the active workspace, with no draft and an empty filter |
| F2 | A frame titled "Frequency" (not "Frequency Castle"), 940 × 700 by default; one header row: the title, the creation controls, and at the right a magnifier glyph and the filter field (F23) |
| F3 | Creation controls, in the header only: without a draft one "+" button named "New frequency" (tooltip, 22 px); with a draft "Create" (new) or "Save" (existing) and "Cancel" in its place. The form itself has no buttons |
| F4 | Below the header one vertical scrolling area: the draft form first, when there is one, then the list |
| F5 | A status line at the bottom (12 px), hidden while it has nothing to say |
| F6 | With no rows (none yet, none readable, none matching the filter): "No frequencies found. Use + to create one." |

**Its data**

| # | Behaviour |
| --- | --- |
| F7 | Every frequency of the Cell the viewer may read (permission "frequency:read"; frequencies whose Record is not readable are left out; deleted ones never appear), ordered by slug, then by Record id |
| F8 | For each: slug, name (the definition's purpose), status, its Record's quantity, the whole definition, its revision, and the next beat as the scheduler has armed it — an instant, plus the local wall-clock time for calendar schedules; no next beat while its schedule is not armed |
| F9 | The list is live: any change in the Cell may re-read it and every new result is shown at once; rows whose layout did not change keep their place and only their countdown text updates; the open draft is never rebuilt or overwritten by a result (except F46). **changed** |
| F10 | The first result clears the status line; until it arrives the empty message (F6) shows |
| F11 | A result it cannot read leaves the list as it was and shows "Could not read frequencies: {error}"; a refused query shows the backend's message (prefixes as F50). **changed** |
| F12 | The query keeps running while the castle is in another workspace or out of view, for as long as the castle exists. **changed** |
| F13 | A lost connection shows "The connection to this Cell stopped. Your drafts are still here." and ends a save in flight without a result; the list is not asked for again afterwards (it keeps its last rows, the countdowns run down to "Due now") until the castle is opened again. **changed** |

**A row**

| # | Behaviour |
| --- | --- |
| F14 | One line that never wraps: a 17 px circle, the name and "@slug" (17 px, cut off when long), a pencil button "Edit" and a trash button "Delete" (17 px, with tooltips) |
| F15 | The circle is filled when the frequency's Record quantity is not 0 (tooltip "Active") and hollow at 0 (tooltip "Inactive · quantity 0"); the tooltip is the only words for it. **changed** |
| F16 | Under it, in 13 px: "{schedule} \| Next: {next}" (F18–F20) |
| F17 | The status (draft, proven, shadow, active, paused, superseded, retired) is never shown, but the filter matches it |

**Schedule and countdown**

| # | Behaviour |
| --- | --- |
| F18 | A fixed interval: "Every 1 week + 2 days" — weeks, days, hours, minutes, seconds and ms joined by " + ", "1 day" singular, "ms" never plural; an interval bound to a parameter: "Every ${name}" |
| F19 | A calendar schedule: "Every 1 month + 1 day" (years, months, weeks, days, hours, minutes, seconds, ms), " · then Mon, Tue" when it moves to weekdays, then " · {time zone}" — e.g. "Every 1 month · then Mon · UTC"; one that does not compile: "Calendar · {time zone}" |
| F20 | Next: "No scheduled beat" without a next beat; "Date unavailable" for an instant out of range; otherwise the beat as "2026-09-20 09:00:00.000 -03:00" in the device's offset at that date, " · ", and the time left as "1d 02h 03m 04s" (rounded up to whole seconds), or "Due now" |
| F21 | The countdown advances once a second while at least one listed row has a next beat and the castle is in the active workspace; in another workspace it stops; out of view it still runs. **changed** |
| F22 | Time left is the scheduler's instant against the device clock; after a beat the row shows "Due now" until a live result brings the next beat |

**Filter and pages**

| # | Behaviour |
| --- | --- |
| F23 | The filter field (230 px, no visible caption, accessible name "Filter frequencies"): one line, at most 256 characters; it matches any part of "{slug} {name} {status}", case ignored, surrounding spaces ignored; it applies at each keystroke and returns to the first page |
| F24 | 20 rows per page; above 20 matches, under the list: "Previous" (from page 2), "Page n / m", "Next" (before the last page). **changed** |
| F25 | When the list shrinks below the current page, the last page shows |

**Creating**

| # | Behaviour |
| --- | --- |
| F26 | "+" opens a draft titled "New frequency": fields "Name", "Slug", "Every · e.g. 1 month + 1 day or 1 day + 10s + 100ms" (prefilled "1 minute"), the weekday choice (F35), and "Next date · date and time with offset" (prefilled with the current time in UTC with milliseconds, e.g. "2026-11-27T10:00:00.000Z") |
| F27 | One draft at a time: "+" or "Edit" while a draft is open: "Save or cancel this draft first" (the draft stays) |
| F28 | "Cancel" closes the draft unsaved and brings "+" back |
| F29 | Each field: a 13 px caption above it, one line, at most 256 characters, at least 36 px tall; its caption is its accessible name |
| F30 | "Create" checks the whole draft first; any problem (F33–F39) shows in the status line and nothing is sent |
| F31 | A new frequency with no weekdays and neither months nor years in "Every" is a fixed interval counted from "Next date"; with months, years or weekdays it is a calendar schedule in UTC |
| F32 | Every new frequency also gets fixed policies that are not shown: 10 ms timer resolution, at most 60 s late, missed beats replayed (at most 64), after an inactive gap it skips to the next anchor, rephasing keeps the anchor, overload refuses activation |

**Every, weekdays and Next date**

| # | Behaviour |
| --- | --- |
| F33 | "Every": amounts joined by "+" or " and ", case ignored — "1 month + 1 day", "1 day + 10s + 100ms"; units "ms"/"millisecond(s)", "s"/"second(s)", "m"/"minute(s)", "h"/"hour(s)", "d"/"day(s)", "w"/"week(s)", "month(s)", "y"/"year(s)" ("m" is minutes); the same unit twice adds up |
| F34 | Refusals: "Use positive whole numbers, such as 1 month + 1 day or 1s + 100ms" (0, negative, missing or above 4,294,967,295; an empty part as in "1 day +"); "Give each amount a time unit, such as 1 day + 10s + 100ms" (no unit, an unknown unit, or a fraction such as "1.5 seconds"); "Time amount is too large" (one unit's sum overflows, as "4294967295ms + 1ms") |
| F35 | "Then move forward to · no selection means any weekday" and seven buttons "Mon" … "Sun"; a chosen day reads "[Mon]" (caption, tooltip and accessible name); days are kept in week order; the move happens after all time components (every "1 month + 1 day + 10s + 100ms" from 2026-01-01T23:59:55Z moving to Mon gives 2026-02-09T00:00:05.100Z). **changed** |
| F36 | "Next date" for new and fixed-interval frequencies: date, time and offset (RFC 3339), else "Next date must include a date, time, and offset, such as 2026-09-20T09:00:00-03:00" |
| F37 | "Slug": surrounding spaces and one leading "@" dropped; dot-separated segments of lowercase letters, digits and hyphens, each starting with a letter or digit, else "invalid-input: slug must be dot-separated lowercase alphanumeric/hyphen segments" (also when empty) |
| F38 | "Name": surrounding spaces dropped; empty or with control characters: "invalid-purpose at /purpose: frequency purpose must be non-empty and contain no control characters" |
| F39 | A restored draft over its size limits (F57): "Frequency draft is too large or incomplete" |

**Editing**

| # | Behaviour |
| --- | --- |
| F40 | "Edit" opens a draft titled "Edit frequency · existing rules keep the same reference", "Name" and "Slug" filled in |
| F41 | A fixed interval: "Every" shows it (F18's words), no weekday is chosen, and "Next date · date and time with offset" holds the next beat — or the anchor when there is none — in UTC with milliseconds |
| F42 | A calendar schedule without parameters: "Every" shows its step, its weekdays are chosen, and "Next date · {time zone} local time" holds the next local beat — or the anchor — as "YYYY-MM-DDTHH:MM:SS.sss"; refusals "invalid-input: civil datetime is invalid", "invalid-input: civil datetime must use YYYY-MM-DDTHH:MM:SS.sss" |
| F43 | A parameter interval, or a calendar schedule with parameters or that does not compile: no cadence fields, only "This calendar or parameter-based schedule is kept unchanged when renaming." |
| F44 | The slug cannot change: "Keep the existing slug so linked Karma rules continue to find it" |
| F45 | Changing only the name keeps the schedule exactly (anchor, time zone, policies) and does not restart it; changing "Every", "Next date" or the weekdays rebuilds the cadence — a fixed-interval frequency as F31 keeping its other policies, a calendar one in its own time zone with its own gap and fold rules — and restarts the schedule |
| F46 | While editing, "Next date" follows the scheduler: while the field still holds the date it was given and the frequency's revision is unchanged, a new next beat replaces it; a date the user typed is never overwritten |
| F47 | An edit is based on the revision it opened; a frequency changed elsewhere meanwhile is refused: "conflict: Karma object changed; current handle revision is {n}" |

**Saving**

| # | Behaviour |
| --- | --- |
| F48 | "Create"/"Save" shows "Saving…"; until the answer every button of the castle (pages, "+", "Edit", "Delete", weekdays, "Cancel") does nothing, without a message; typing and filtering still work. **changed** |
| F49 | Success: the draft closes and the status line empties; the new or changed row appears with the next live result. A draft edited during the save stays open, now pointing at the saved frequency, with the saved values as its baseline. **changed** |
| F50 | Backend refusals are shown as sent, with internal prefixes, and the draft stays: e.g. "conflict: Editing a frequency requires its current revision", "conflict: no pinned provider is installed for tzdb {version} ({digest})", "conflict: Karma Frequency activation requires an installed runtime configuration", "store: encountered unexpected or invalid data: retired Karma Frequencies cannot be revised". **changed** |
| F51 | A change that cannot be sent: "No Cell connection"; "The Cell is busy or disconnected. Retry when it is available."; in practice "The sample Cell is disconnected."; in the Laboratory "Changes are unavailable in the Laboratory" |

**Deleting**

| # | Behaviour |
| --- | --- |
| F52 | "Delete" asks under that row: "Delete this frequency? Frequencies used by rules, Signals, or Programs cannot be deleted." with "Confirm delete" and "Keep frequency"; one row asks at a time (asking on another row moves the question) |
| F53 | "Keep frequency" closes the question; a confirmation for any row but the asking one is ignored |
| F54 | "Confirm delete": "Saving…", then "Frequency deleted"; the row goes with the next live result; its Record is deleted and its schedule paused. **changed** |
| F55 | Refusals, the question left open: "conflict: encountered unexpected or invalid data: a rule or Signal still uses that frequency", "… a rule still reads that frequency", "… a Program still reads that frequency"; "conflict: nothing here is called {id}". **changed** |

**The rest**

| # | Behaviour |
| --- | --- |
| F56 | Saved with the workspace: the draft (every field, the weekdays, the values it was opened with), the filter, position, size, placement and appearance. Not saved: the page, the delete question, a save in flight, messages. A restored draft keeps its "Next date" as it was |
| F57 | A saved castle with invalid settings (draft fields over 32,768 bytes, more than 7 weekdays, an id over 256 bytes or without a revision, a filter over 256 bytes, a non-finite or empty size) is skipped on restore and reported in "Workspace restored with compatible items. …" as "Frequency Castles: N skipped (item K has invalid settings or a missing owner)" |
| F58 | Compositions, pushed components and the shared canvas carry it as the built-in "Frequency" component with its filter text only |
| F59 | Tutorial: lesson "Frequency and Cadence", step "Save a practice clock" places one in the practice Cell with the draft "practice-clock", "A one-minute practice clock", "1 minute", next date one minute ahead; "Next" presses the same "Create"; the step is done when "practice-clock" has a next beat; "Create" performs the step, "+", "Cancel" and the weekday buttons count as supporting it. **changed** |
| F60 | Laboratory: while it suspends the castle, the castle starts no query, its countdown stops and its buttons do nothing; while it blocks changes, every request is refused "Changes are unavailable in the Laboratory" |
| F61 | Not offered: activating or pausing, parameters, tags, history, the policies of F32, another time zone for a new calendar schedule. "Advanced definition", "Apply saved defaults", "Resume last run" and "×" are gone and must stay absent (a test checks) |
| F62 | Fields and buttons are reached with Tab and named by caption or tooltip; the status line is not announced. **changed** |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| F24 | pages of 20 with "Previous", "Next" and "Page n / m" | one continuous list: only rows in view exist | **changed** (`05u` #31) |
| F9, F12 | any change in the Cell runs the query again and sends every row; the castle compares every row; the query runs in other workspaces too | row changes: only changed rows arrive and update; the query pauses while the castle is hidden and resumes with the changes since | **changed** (`05f` §3, `05e` §11) |
| F21 | the countdowns re-checked every frame and advanced once a second whenever the castle is in the active workspace, seen or not | each visible countdown advances at its next second boundary by a timer; rows out of view and hidden castles cost nothing; a new next beat arrives as a row change | **changed** (`04` principle 6) |
| F48, F49, F54 | one change at a time, "Saving…", buttons ignored; a saved or deleted row shows only with the next result | the created, renamed or deleted row shows at once, marked pending; changes overlap; a refusal brings the old row back with its reason in that row | **changed** (`05f` §8) |
| F11, F50, F55 | refusals with internal prefixes ("conflict: encountered unexpected or invalid data: …", "store: …") | the plain reason | **changed** (as O74) |
| F13 | after a lost connection the list is never asked for again | the query resumes by itself; drafts kept | **changed** (as O9) |
| F59 | the tutorial reads the castle's rows and presses its Save directly | Save is an ordinary action; the step completes on a named event "frequency saved" (or a query of the practice Cell) | **changed** (`05e` §10) |
| F15, F35, F62 | the circle's meaning only in a tooltip, a weekday's state only in brackets, the status silent | the circle and the weekdays carry a named state (toggles with a pressed state); the status line is a polite live status | **changed** (X3) |

---

## TR. The Trust Castle

Sources: `native/trust_castle.rs`,
`trust_castle/{ui,analysis,claims,profile_claims,snapshot,root_controls,serving_controls,recipe_controls,custody_controls,remote_controls,tests}.rs`;
`sand_panel.rs`, `sand_store.rs`, `edit_mode.rs`, `workspace.rs`, `custom_castle.rs`; where it is
opened from (`protein_area/rows.rs`, `organ_castle/{ui,social,social/profile_claims}.rs`,
`transfer_castle/{presentation,detail,receipts}.rs`); the backend (`engine/src/trust_analysis*`,
`engine/src/actions/dispatch.rs`, `engine/src/vocabulary.rs`, `nucleus/src/trust_analysis*`,
`nucleus/src/identity*`); `practice_cells.rs`, `cell_bridge/recovery.rs`. i18n keys `Trust` and
`TrustHelp` (the Sand's name and description, English and Portuguese); every other label is
hard-coded English. 18 Laboratory cases (all of its tests). The tutorial does not use it.

It is a Sand panel — "Trust" in the store, titled "Trust Castle" — holding one long scrolling column of
forms for one acting Person and reader: disclose signed contacts and import other people's disclosures;
recognize Person signing keys and Organ owner keys; search observed contact paths; analyse permitted
Transfer evidence about a profile under the reader's own source policy (raw quantities beside weighted
indices) and keep that policy as a private query; publish, retain and independently check profile
claims; set up reviewed automatic claim summaries; ask other Cells for original evidence through a
reviewed 15-second query; approve minimal evidence for others' queries; keep custody of others' public
evidence. There is no live data: every read is an explicit request and every result a snapshot. Every
signature is two steps — preview the exact document, then sign that review — and a review lapses when
anything it covers changes.

**Opening and the frame**

| # | Behaviour |
| --- | --- |
| TR1 | Store entry in the Sands group: "Trust", "Review signed contact disclosures and permitted paths for transfer evidence analysis." (Portuguese "Confiança", "Revise divulgações assinadas de contatos e caminhos permitidos para analisar evidências de transferências."), "520 × 540", a person icon |
| TR2 | A panel titled "Trust Castle" (20 px), 520 × 540 by default; one column of captions, fields and buttons that scrolls vertically |
| TR3 | Five other components open it; each press opens a new Trust panel at the centre of the view in the active workspace (TR4–TR8). **changed** |
| TR4 | "Trust and contact paths" in the Transfer Castle's header: an empty view. **changed** |
| TR5 | "Inspect permitted Transfer experience" on Person and Organ Record cards of the local Cell (Protein Areas), on an Organ's public profile (Organ Castle) and for each party of a Transfer (Transfer Castle details): that profile becomes the analysed subject and the contact, and "Analyze local evidence" runs by itself once the acting Person is known. **changed** |
| TR6 | "Inspect and independently check this claim" on a profile claim card (Organ Castle): the claim snapshot loads (TR114–TR118), the analysis takes the claim's checking query and runs by itself as in TR5; notice "Profile snapshot opened. Independently recognize its issuer before checking; no evidence was imported and no remote search started.". **changed** |
| TR7 | "Compare or recover Organ owner identity" (Organ Castle, the selected Organ): only the Organ owner key section (TR93–TR98) with that Organ filled in; a local analysis of that Organ also runs by itself, unseen. **changed** |
| TR8 | "Review minimal evidence sharing" on a published receipt or proof fragment (Transfer Castle receipts) and on a contact or claim document inside a Trust view: only the sharing section (TR99–TR106) with that Record, its kind and fixed sharing; from inside a Trust view it opens a second panel too. **changed** |

**Header, acting Person and reader**

| # | Behaviour |
| --- | --- |
| TR9 | Always first: "Signed contacts help explain permitted evidence paths. They do not prove reliability, independent people or physical delivery."; the notice (TR18); "Waiting for the Cell…" while a request is out; "Refresh identity choices" |
| TR10 | On opening, and after a viewer change, it asks the Cell for the identity choices: the signed-in Person, the local Organ (when readable), whether the viewer administers it, and up to 128 readable Person and Organ profiles (id, title, kind) |
| TR11 | With a Person known to the Cell: "Acting Person: {id}"; otherwise a field "Acting Person" and up to 16 buttons "Use {title}" ("Use Person" when untitled) for the Person profiles. **changed** |
| TR12 | "Use …" for another Person clears every draft, review and result, and that Person becomes the analysed profile and the path anchor when those are empty; each keystroke in the "Acting Person" field clears them too (contact, viewers, import, anchor and conditions included) |
| TR13 | Organ administrators also get "Reader: Person grants" / "Reader: Organ grants (administration)": whose grants the reads use; switching clears the result and abandons a request in flight |
| TR14 | "My retained disclosures" and "Clear private results" side by side; clearing resets every draft to its default: "Private results cleared" |
| TR15 | With the owner key or sharing section focused (TR7, TR8) only the header and that section show, with "Open full trust analysis" to show everything |
| TR16 | Otherwise, in this order: disclosing a contact, importing, searching paths with the conditions, analysis, asking around, Organ owner keys, sharing, custody, the profile snapshot, claims, recipes; the results of disclosure lists, inspected disclosures, Person-key comparisons and path searches come last, below every section |

**Requests, notices and results**

| # | Behaviour |
| --- | --- |
| TR17 | Every read and change is a request answered once; nothing updates by itself; results are snapshots ("Checked … Analyze again to refresh this local snapshot.") |
| TR18 | Notices: "Choose the Person whose evidence you want to manage." at first; "Updated from the Cell" after a result; "Reader-owned remote evidence updated" after asking around; the review prompts (TR33, TR122, TR132); the reason of a refusal |
| TR19 | One request at a time: another one is refused "Wait for the current request". **changed** |
| TR20 | A refusal clears the shown result and every pending review and shows its reason |
| TR21 | Backend refusals are shown as sent, with internal prefixes ("conflict: …", "forbidden: …", "store: encountered unexpected or invalid data: …", "unknown record `{id}`"). **changed** |
| TR22 | Any keystroke clears pending reviews; edits of analysis, claim, recipe, sharing, custody, owner-key, anchor, depth, exclusion and condition fields also clear the shown result. Every toggle, choice ("Use …", "Choose …", the activity-definition buttons), condition button, "Revise …"/"Prepare a …" button and "Clear private results" clears both; request, page, copy and open-Record buttons clear neither |
| TR23 | A reply to a request sent before any such change is dropped: "Draft changed. Refresh retained disclosures to see completed requests." (what it saved, e.g. a signature, stays saved). **changed** |
| TR24 | A viewer change (another Person signs in, or the Cell asks for a login) clears everything and asks for the identity choices again: "The viewer changed. Private drafts and results were cleared." |
| TR25 | A lost connection is not noticed: the request in flight is never answered, "Waiting for the Cell…" stays, and every request is refused "Wait for the current request" until "Clear private results", another acting Person or another reader. **changed** |
| TR26 | Refusals before sending: "No Cell connection", "The Cell is busy or disconnected. Retry when it is available.", in practice "The sample Cell is disconnected.", in the Laboratory "Changes are unavailable in the Laboratory"; for every trust request: "forbidden: Use an active Person for trust controls", "forbidden: trusted local transfer action requires an acting Person", "forbidden: authenticated transfer identity is derived from the session" |
| TR27 | Fields: a caption above, one line, at most 4,096 characters (imported documents 32,768, Organ proofs 16,384); the caption is also the accessible name and the tooltip; buttons at least 30 px tall |
| TR28 | "Copy …" buttons put the exact text on the clipboard ("Clipboard unavailable" otherwise); there is no file export |
| TR29 | "Open … Record and visibility" and "Open … Record" buttons open the full view of that Record on the local Cell |

**Disclosing a contact**

| # | Behaviour |
| --- | --- |
| TR30 | "Disclose a contact"; administrators: "Issuer: my Person" / "Issuer: this Organ"; "Contact kind: Person" / "Contact kind: Organ"; field "Contact profile Record"; up to 12 buttons "Choose {title}" ("Choose profile" when untitled) for the profiles other than the acting Person (an Organ profile sets the kind to Organ). **changed** |
| TR31 | "Publication audience: selected (private)" (default) / "Publication audience: public"; while private, a field "Other viewers: person:r_… or organ:r_… (comma separated)" and "Your acting Person is included explicitly. Record visibility remains private until separately shared." |
| TR32 | "Term in days (1–366)" (default 30), "Current issuer revision (0 for a first disclosure)" (default 0), "Statement: I know this contact" (default) / "Statement: withdraw this relationship" |
| TR33 | "Preview exact disclosure" shows the review "Issuer: {id} · Contact: {id} · revision {n} · expires {Unix seconds}", "Audience: {audience as JSON} · signing key {key id}" and "Sign and retain reviewed disclosure"; notice "Review these exact fields, audience and expiry before signing." |
| TR34 | Signing uses the acting Person's key (or the Organ's owner key, on the Cell that holds it) and keeps the disclosure as a private Record, then shows it (TR39); a review is good for 5 minutes ("conflict: This contact review changed or expired; preview it again") |
| TR35 | Refusals: "Choose 1–366 days"; "Choose the current nonnegative revision"; "Use person:r_… or organ:r_… identities"; "Use person: or organ: before each identity"; "Choose a canonical Person or Organ Record identity"; "Preview the exact disclosure first"; "forbidden: Use your own Person signing identity"; "conflict: The contact changed; inspect its current revision"; "conflict: Independently recognize a current signing identity first"; "conflict: A reviewed profile changed; preview again"; "forbidden: A contact profile is unavailable"; "forbidden: This contact is blocked"; "conflict: Choose existing readable profiles of the declared identity kind"; "forbidden: Publish only for this Organ under explicit administration"; "conflict: Use the Cell holding this Organ's owner key"; "conflict: Select the Person signing identity on your device"; "conflict: The signing authority is withheld" |

**My retained disclosures**

| # | Behaviour |
| --- | --- |
| TR36 | "My retained disclosures": up to 64 per request, newest Record first, each "{state} · {issuer id} → {contact id} · revision {n} · current visible copy: {true or false}" — state as written: recognized_signature, withheld_authority, unknown_identity, invalid_proof — with "Inspect proof" and "Prepare export"; "Older disclosures" asks for the next ones. **changed** |
| TR37 | On the current revision of one's own disclosure (or the local Organ's, for its administrators): "Revise disclosure" and "Review withdrawal" fill the disclosure form (contact and kind, issuer, revision, audience and viewers; withdrawal on for the second) |
| TR38 | Each line's ids are raw Record ids; disclosures the reader may not read are skipped silently |
| TR39 | An inspected disclosure: "Review minimal evidence sharing" (TR8), "Open disclosure Record and visibility", "Record {id} · authority at last check: {true or false}", and the whole signed document as indented JSON |
| TR40 | "Prepare export" (one's own, authorized and unexpired disclosures only: "forbidden: Export your own retained, currently authorized and unexpired disclosure") adds "Copy reviewed portable disclosure" → "Disclosure copied. Its audience and term remain binding." |

**Importing evidence and recognizing a Person key**

| # | Behaviour |
| --- | --- |
| TR41 | "Import signed evidence", field "Portable contact disclosure", "Verify and retain imported disclosure": checks the signature against an independently recognized key and the reader's access, keeps it as a private Record and shows it (TR39) |
| TR42 | Refusals: the document's own parse errors; "forbidden: This disclosure does not grant the selected reader access"; "conflict: Independently recognize the issuer profile and signing key"; "conflict: Independently recognize this signing key or its signed Organ succession before accepting the disclosure"; "conflict: This disclosure is not effective yet"; "conflict: Invalid identity-bound signature for this payload"; "conflict: The disclosed issuer kind does not match its recognized profile" |
| TR43 | While the field holds a readable disclosure from a Person: "A key inside a disclosure does not establish identity. Receive the Person profile and compare the key or fingerprint independently before recognizing it." and "Compare candidate Person signing key"; from an Organ: "Recognize Organ roots independently through normal Organ identity controls." |
| TR44 | "Compare candidate Person signing key" shows "Person signing identity: {key as JSON}" and "Compare independently: {fingerprint}"; administrators also get "Recognizing this exact key does not endorse reliability or physical delivery." and "Accept independently compared Person key". **changed** |
| TR45 | Accepting needs that fresh comparison for the exact key and an unchanged profile ("Compare a fresh identity preview for this exact imported key first", "Missing profile revision"); then "Signing identity recognized. Verify and import the disclosure separately." |
| TR46 | Editing the import field hides a shown Person-key comparison |

**Searching contact paths**

| # | Behaviour |
| --- | --- |
| TR47 | "Search my permitted contact evidence": "Anchor kind: Person" / "Anchor kind: Organ"; "Starting profile Record (does not change reader permissions)" (the acting Person by default); "Maximum contacts away (1–6)" (default 3); "Mutual disclosures only" (default) / "Include labelled unilateral paths"; "Exclude everywhere: typed profile identities" |
| TR48 | Then every condition (TR53), then "Add target inclusion", "Add target exclusion", "Add intermediary inclusion", "Add intermediary exclusion", "Add issuer inclusion", "Add issuer exclusion", "Add counterparty inclusion", "Add counterparty exclusion", "Add query endpoint inclusion", "Add query endpoint exclusion", and "Conditions combine with OR; criteria within one condition use AND. Exclusions win. Proximity is a local contact setting, separate from hops and reliability." |
| TR49 | "Find permitted observed paths" searches the reader's retained disclosures with the target and intermediary conditions (at most 1,024 identities, 5,000 disclosures, 8 MiB) |
| TR50 | The result (at the bottom): "Observed permitted paths; absence does not establish that no relationship exists."; when a bound was hit: "Partial results: a depth, identity, proof, byte or time bound was reached, or evidence is unavailable."; each path "{n} contacts away · {names joined by " → "}" then " · mutual disclosures" or " · includes unilateral evidence" (names are profile titles from the identity choices, else ids), and one "Inspect signed hop proof" per proof |
| TR51 | Refusals: "Choose depth 1–6"; "Proximity bounds must be nonnegative integers"; "Choose depth 1–6 and an identity budget of 1–1024"; the identity refusals of TR35; "conflict: Contact traversal exceeds its bounded edge budget" |
| TR52 | The search runs inside one request, the view waiting, with no progress and no Stop. **changed** |

**Conditions**

| # | Behaviour |
| --- | --- |
| TR53 | A condition: "{scope} {include or exclude} condition {n}", n counting every condition of every scope in the order added; scopes "Path target", "Path intermediary", "Original evidence issuer", "Transfer counterparty", "Remote query endpoint", "Evidence query reader", "Custody sender", "Custody reader", "Evidence forwarding peer" |
| TR54 | Each: "Typed identities (empty means any)"; "Known or unknown contacts" → "Known contacts" → "Unknown contacts"; "Minimum Organ proximity (optional)" with "Minimum included" / "Strictly above minimum"; "Maximum Organ proximity (optional)" with "Maximum included" / "Strictly below maximum"; "Remove condition" |
| TR55 | At most 64 conditions per scope (a further "Add" does nothing); at most 64 per include and exclude list together ("Choose at most 64 include/exclude conditions") and 64 distinct identities per condition ("Choose at most 64 distinct identities per condition") |
| TR56 | Every condition of every scope is listed in the search section; reader conditions are listed again under sharing; custody conditions only in the search section |

**Analyzing Transfer evidence**

| # | Behaviour |
| --- | --- |
| TR57 | "Analyze permitted Transfer evidence" and "This profile is separate from your reader identity and the contact-path anchor. Person history requires explicit attribution; Organ membership does not inherit it." |
| TR58 | "Profile Record being analyzed"; toggles, the first of each the default: "Subject: Person" / "Subject: Organ"; "Role: giving" / "Role: receiving"; "Counterparty: Organ" / "Counterparty: explicitly attributed Person"; "Use visible local evidence without a path requirement" / "Require the configured contact paths"; "Count only selected issuers or path-qualified counterparties" / "My policy counts all permitted issuers" |
| TR59 | "Select included issuers or require contact paths before counting contributions. Recognizing a signing key alone does not make its reports a source you rely on. Counting all visible issuers is an explicit local choice." |
| TR60 | With paths required: "Maximum identities in contact paths (1–1024)" (default 1024) and, from a loaded query, "Additional saved path-only exclusions: {identities}" with "Clear additional path-only exclusions"; the paths use the search section's anchor, depth, unilateral choice and target and intermediary conditions; issuer, counterparty and endpoint conditions and "Exclude everywhere" come from there too |
| TR61 | Evidence classes "Included: Need-linked receiver confirmation with settlement" (default), "Excluded: Receiver confirmation", "Excluded: Giver claim"; weights "Need-linked receiver weight (0–100)" (1), "Receiver weight (0–100)" (0.5), "Giver weight (0–100)" (0.1), "Weight retained for each additional contact hop (0–1)" (0.5) |
| TR62 | "Index cap per issuer and measurement (optional)", "Index cap per first contact and measurement (optional; requires paths)", "Reported from (e.g. 2026-10-01T00:00:00Z)", "Reported before (optional, same date format)" |
| TR63 | "Activity definitions selected: all permitted meanings, kept in separate groups" or their count; "Activity Concept identity", "Unit Concept identity (optional)", "Select exact activity and unit versions" (selects the current definition versions of both); each selected one as "Activity {concept} · Vocabulary {vocabulary} · definition v{n} / {hash} · unit {unit v{n} / {hash}, or none} · object {hash, or none}", and "Use all permitted activity definitions" |
| TR64 | "Issuer and counterparty conditions above apply to this analysis. Endpoint conditions are saved for deliberate remote searches; this local search contacts no remote node." and "Analyze local evidence" |
| TR65 | Refusals: "Choose a bounded decimal coefficient" (over 128 characters) and decimal errors; "Use a date and timezone such as 2026-10-01T00:00:00Z"; "Choose an identity budget from 1 to 1024"; "Choose a nonnegative Organ proximity"; "Choose evidence weights from 0 to 100"; "Choose a distance decay from 0 to 1"; "Choose distinct evidence levels, at most 32 measurements and a valid period"; "A first-contact cap requires an explicit contact-path policy"; "Influence caps must be nonnegative indices in each measurement basis"; "Trust query exceeds 64 KiB"; "conflict: The evidence identity budget was reached; narrow this query"; "conflict: The result byte budget was reached; narrow this query"; "conflict: Evidence or permissions changed during analysis; refresh the local view" |
| TR66 | The analysis runs inside one request: the view waits ("Waiting for the Cell…") with no progress and no Stop, and fails if evidence or permissions change meanwhile. **changed** |

**Analysis results**

| # | Behaviour |
| --- | --- |
| TR67 | "Checked {RFC 3339 date, or unavailable}. Analyze again to refresh this local snapshot.", "Raw quantities remain separate from policy-derived indices. Groups use identical meaning/unit versions, object and evidence class; there is no universal total.", "Coverage: {permitted local evidence only, or partial; some evidence or paths are unavailable} · policy {hash}" |
| TR68 | No groups: "No counted outcomes match this view. Inspect the visible reports and source choices below; missing or withheld evidence does not prove zero contribution." |
| TR69 | Each group: "{level} · raw {quantity} · weighted index {quantity} · reporting occurrences {n} · rounded {b} · capped {b} · arithmetic unavailable {…}", "Meaning {concept} revision {n} · unit {concept, or unspecified}", "Analyze only this exact activity definition" (selects it; does not run) |
| TR70 | Each report: "{level} · reported {quantity} · selected {b} · disputed {b} · withdrawn {b} · contacts away {n}", "Original issuer {id} · counterparty {id} · occurrence evidence {source}", when disclosed "Separately disclosed agreed canonical quantity: {value} (binary64 {bits}) · canonical unit {concept, or not disclosed}", "Open original evidence Record" |
| TR71 | Protocol context: "Original Need and protocol context. Canonical quantities keep their recorded binary64 precision and are not added to activity amounts. Private accounting effects do not establish physical delivery or non-delivery." then lines "Receiver-authored Need: {q}", "Canonical settled quantity: {f} (binary64 {bits})", "At that canonical settlement: settled {…}; remaining then {…}", "Cancelled canonical quantity: {q}", "Private accounting compensation was reported; this does not establish physical non-delivery", "Dispute active: {b}" or "Protocol context unavailable", each followed by " · current observed statement" or " · historical Need referenced by a report" and " · occurrence evidence {source}"; "No immutable canonical unit definition was disclosed for this protocol quantity."; "Open original protocol evidence" |
| TR72 | Withheld sources: "Some source histories contain conflicts and are withheld. Inspect the original evidence; copies do not resolve conflicts by voting.", "Withheld: {reason, or incomplete evidence}", "Inspect withheld source evidence" |
| TR73 | While an asking-around query exists, collected originals add "Inspect collected original proof" (up to 32 per line) |
| TR74 | 64 groups, reports, protocol lines and withheld sources per page, paged together: "Previous evidence page", "Next evidence page". **changed** |
| TR75 | Quantities are exact decimals ("unavailable" when missing); levels, booleans, ids and hashes as sent |

**Saved queries**

| # | Behaviour |
| --- | --- |
| TR76 | "Private saved query name" (default "My evidence analysis"), "Save this query privately" (keeps the whole reader policy as a private Record; the same policy again re-uses its Record), "My saved queries": the names as buttons, 64 per request, "More saved queries". **changed** |
| TR77 | Choosing a name loads it into every analysis control, the exclusions, the issuer, counterparty, endpoint, target and intermediary conditions, and the anchor, depth and unilateral choice; "Private reader policy loaded. It does not publish a claim or endorse any identity." and "Open saved query Record" |
| TR78 | Refusal: "forbidden: Open your own saved reader query" |

**Asking around for original evidence**

| # | Behaviour |
| --- | --- |
| TR79 | "Ask around for original evidence" and "Review the actual public questions and pinned contacts before sending. Your weights, source policy and reader identity stay local unless named in the reviewed question. Work lasts at most 15 seconds; closing or changing this view cancels it. No automatic import or Transfer effects." |
| TR80 | "Include disclosed contacts about subject: no" (default) / "Include disclosed contacts about subject: yes" |
| TR81 | "Review questions and replace prior transient query" forgets any earlier query, runs the local analysis and prepares the exact questions and recipients (pinned contacts with Ask consent that match the endpoint conditions); the local analysis shows at once (TR67–TR75); with nobody reachable, the local analysis and "No readable pinned contacts match this query's endpoint policy and Ask consent" |
| TR82 | The review as indented JSON (questions, recipients, "deadline_seconds": 15, "concurrent_requests": 4, "aggregate_bytes": 8388608) in pages of 4,096 characters ("Previous document page", "Next document page") and "Start exactly reviewed questions"; a review lasts 5 minutes. **changed** |
| TR83 | Starting needs the review unchanged: "Review the actual questions and recipients first", "The questions, reader or policy changed; preview again", "conflict: This local review expired or was consumed; preview again", "conflict: Too many pending question reviews; let an older review expire", "conflict: Keep at most four active and eight retained queries; forget finished work to continue" |
| TR84 | While a query exists: "Refresh query progress", "Cancel query and discard evidence", "Forget transient query"; progress is also asked for by itself every second while the query is queued or running. **changed** |
| TR85 | Progress: "{state} · {n} received bytes · {n} sent bytes · {n} documents/events · {n} ms · partial {b}", a line per contacted Organ "{organ} · {state} · {error}", and per collected document "{kind} · signature snapshot {…} · {checked}" with "Open original and recheck signature", 16 per page ("Previous evidence page", "Next evidence page"); the Cell's note below. **changed** |
| TR86 | An opened document: "Original signature check: {state} · {checked}", the document as JSON in 4,096-character pages, "Copy minimal original artifact", "Explicitly retain an owned evidence copy" (imports it as one's own: a contact or claim through the trust imports, a receipt through the receipt import). **changed** |
| TR87 | Once completed or expired: "Verify and analyze permitted local and collected originals": "Merged originals · checked {t} · partial {b}", "Local and collected originals are evaluated together under your reviewed source policy. Quantities and weighted indices remain separate. Refresh after permissions or evidence change.", the merged analysis (TR67–TR75), and per linked claim "Claim {id} · {state} · claimed {x} · observed {y}" |
| TR88 | Then the whole merged result as JSON, with "Original signature: {…}" for 8 originals per page, each "Open permitted local proof Record" or "Open collected original proof" ("Previous merged-proof page", "Next merged-proof page"). **changed** |
| TR89 | With new public sources or contacts found: "Review additional public proof-source and contact questions" (adds up to 32 of each to the next review, forgets the old query, prepares a new review; nothing is sent) and "This prepares a new question review and discards the old transient job. Inspect the exact public sources, identities and recipients before Start. Nothing is sent automatically."; without a verified result: "Verify collected originals first" |
| TR90 | "Review changed claim scope in a separate check" (on a claim whose scope changed) loads that claim as the profile snapshot and discards the query: "Review the newly selected claim scope and reader policy, then explicitly review and start any remote questions." |
| TR91 | The query is forgotten, on the Cell too, when the view closes, when the acting Person changes, or when anything in the view is edited; the Cell keeps at most 8 queries (4 running) for 15 minutes |
| TR92 | Refusals: "No remote query is active"; "conflict: This transient query is no longer retained"; "conflict: This transient artifact is no longer available"; "conflict: This artifact's shared term expired"; "conflict: The query was cancelled or cleared"; "conflict: A reviewed query endpoint is no longer permitted"; "conflict: This query's reader is no longer active"; "A reviewed question cannot name an identity excluded everywhere"; "Choose at most four claim series and 32 public receipt sources/contact subjects"; "Discovery questions must not repeat" |

**Organ owner keys**

| # | Behaviour |
| --- | --- |
| TR93 | "Independently recognize an Organ owner key" and "Use retained public key-control evidence and compare the full fingerprint through an independent channel. The owner's key can remain offline. Accepting an owner identity permits verification of its future signed statements and roster updates; it does not establish reliability or delivery. The local review lasts five minutes." (also in the full view, after asking around) |
| TR94 | Fields "Existing Organ Record UID" and "Public key-control proof"; "Inspect retained Organ root history", "Preview exact owner-key recognition"; administrators with the local Organ's id entered: "Issue public key-control proof on this owner device" |
| TR95 | An issued proof: "Owner key: {key} · fingerprint {fingerprint} · key-control evidence issued at {RFC 3339}" and "Copy public key-control proof" → "Public key-control proof copied. Compare the full fingerprint independently." |
| TR96 | History, and after accepting: "Original root: {key} · revoked {b}. Current root: {key} · revoked {b} · decision revision {n} · audit available {b}", "Retained revision {n} · fingerprint {fingerprint} · revoked {b}" for each, "Open private root-recognition audit Record" |
| TR97 | A preview: "Review Organ {id} · previous fingerprint {…} · revoked {b} · current decision {n} · profile revision {n}", "Compare full proposed fingerprint: {…} · key {key} · key-control evidence issued at {t}", "Accept only after the independent comparison. This saves a private signed audit Record and retains original anchors and revocations. Deleting the current decision withholds it instead of restoring an older root.", and for administrators "Accept independently compared Organ owner key". **changed** |
| TR98 | Refusals: "Choose the existing Organ's Record UID"; "This proof describes a different Organ"; "Compare this Organ's exact fresh root review first"; "The reviewing Person, Organ or proof changed; preview again"; the proof's own ("Use a canonical Ed25519 public key", "Choose an Organ, canonical public key and valid key-control evidence time") |

**Sharing minimal evidence with queries**

| # | Behaviour |
| --- | --- |
| TR99 | "Share minimal signed evidence with queries" and "The approval stays private. Share one fixed signed document, or explicitly allow a recipe's changing outputs within its reviewed meaning, audience and permit term. No included Organ conditions means private. Device and contact Answer consent and a current accepted representative roster are required. This is sharing permission, not a retention promise or physical-delivery confirmation." |
| TR100 | Focused (TR8): "Open full trust analysis"; for administrators, or while reading with Organ grants: "Source reader: Person grants" / "Source reader: Organ grants (requires current administration)" |
| TR101 | "Owned evidence Record UID" ("Owned claim recipe Record UID" for recipe sharing); "Evidence type: receipt" → "contact" → "claim" (each change returns to fixed sharing); for claims "Sharing: fixed claim document only" / "Sharing: current and future outputs of this exact recipe"; "Serving term in seconds (shortened to original expiry)" / "Serving term in seconds (limited by recipe permit)" (default 86400) |
| TR102 | Reader conditions (TR53), "Include query readers", "Exclude query readers", and "Choose organ:r_… identities and optional contact Proximity ranges. Inclusions use OR; criteria within each condition use AND; exclusions win. Person-only signed audiences never become Organ grants." |
| TR103 | "Preview exact evidence sharing": for recipe sharing "This approves changing totals, counts, dates and availability within the exact displayed recipe permit. The displayed output is an example. Each future document keeps its own expiry. Pause stops recipe sharing; revocation can serve a signed withdrawal. A new recipe, meaning, audience or signing permit requires another review."; "Original document hash {hash} · serving ends {t}"; "Exact document · page {p} of {n}" and the document in 4,096-character pages ("Previous document page", "Next document page"); "Copy original minimal document" → "Original minimal document copied; the private approval and source reference are excluded."; "Enable exactly reviewed evidence sharing". **changed** |
| TR104 | Enabling needs the fresh preview for the same source, audience and Person: "Preview the exact document and serving conditions first", "Serving source, audience or reviewing Person changed; preview again"; "Choose a positive serving term in seconds"; "Choose retained evidence, Organ audience conditions and a term of at most 366 days"; "Serving audience exceeds its 12 KiB policy limit"; "Recipe sharing is only available for generated claims"; "Recipe sharing requires an original generated claim and permit" |
| TR105 | "List my serving approvals" (64 per request, "Older serving approvals"): "Approval {id} · {fixed document, or changing recipe outputs} · current {b} · reviewed document {hash} · expires {t}" with "Inspect private serving approval", "Open private approval Record", "Stop this serving approval". **changed** |
| TR106 | "Stop this serving approval" deletes the approval Record at once, without asking; always shown: "Stopping deletes the approval Record and prevents new fetches. Earlier permissions do not reactivate; already received bytes cannot be recalled. Fixed sharing never includes future outputs. Recipe sharing stays bound to the exact reviewed permit and private recipe revision." |

**Custody of others' evidence**

| # | Behaviour |
| --- | --- |
| TR107 | "Retain public signed evidence for others", "Custody is optional and off by default. A signed acknowledgment promises retained bytes until expiry; it is not a contribution or confirmation of physical delivery. Full storage refuses new promises. Disabling serving does not erase an existing retention commitment.", "Load current custody settings" |
| TR108 | Administrators: "Proposed custody: disabled" / "Proposed custody: enabled", "Proposed evidence forwarding: disabled" / "Proposed evidence forwarding: enabled" (not while a request is out), "Forwarding covers only my existing Public evidence-serving approvals and accepted Public custody copies. Public gossip and Send consent for the chosen contacts must also be enabled. Each displayed policy authorizes at most three attempts per original and peer; reapplying it explicitly authorizes a new attempt set for failed deliveries.", "Retained payload quota (bytes, maximum 1 GiB)" (8388608), "Retained originals (maximum 4096)" (256), "Maximum retention (seconds, maximum one year)" (31536000), "Include custody sender", "Exclude custody sender", "Include custody reader", "Exclude custody reader", "Include forwarding peer", "Exclude forwarding peer", "Apply the displayed custody policy", "Clean expired custody payloads" |
| TR109 | Loading fills the toggles, numbers and the three kinds of conditions from the saved policy; applying sends the displayed policy against the loaded version ("Load current custody settings before saving") |
| TR110 | Refusals: "Choose storage quota in bytes", "Choose a positive retained-item limit", "Choose retention in seconds up to one year", "Choose bounded custody storage, item count and retention up to one year", "Choose explicit sender and reader include conditions before enabling custody", "Explicitly include forwarding peers before enabling evidence gossip" |
| TR111 | "List my retained evidence": per original "Inspect retained signed original" and "{hash} · {n} bytes · retained until {t}"; "Next retained-evidence page". **changed** |
| TR112 | "List evidence forwarding jobs": "{document} · {Queued, Sending, Custodian acknowledged retention, Waiting for permission, Failed after bounded attempts, Further sending cancelled, or Expired} · {n} bytes sent · {n} attempts · {error}", "Cancel this reviewed delivery" for queued, sending, waiting and failed jobs; "Next forwarding jobs page". **changed** |
| TR113 | An inspected original: "Original {hash} · signature status {…}", the document in 4,096-character pages ("Previous original page", "Next original page"), "Copy canonical signed original" → "Canonical signed original copied" (or "Inspect a currently permitted original first"). **changed** |

**The profile snapshot**

| # | Behaviour |
| --- | --- |
| TR114 | Shown when a claim snapshot was opened (TR6, TR90): its category, its activity definition (TR63's words), "{role} · {level} · reporting period {from} to {until}" (as written, e.g. "Giver · NeedLinkedReceiver · reporting period Some(1750000000) to None") |
| TR115 | "This snapshot withdraws the claim; it asserts no current contribution total." when withdrawn; "This profile snapshot has expired. Obtain a newer signed revision before checking current support." when expired (as of the moment it is drawn) |
| TR116 | "Profile claim snapshot: {title} · issuer {kind}:{id} · {comparator} {amount} · {metric} · revision {n}", "As of {t}; expires {t}. {provenance}. The profile does not establish its amount or identity. Retained newer withdrawals and conflicts take precedence when checked." |
| TR117 | "Inspect snapshot signing authority without importing", "Check snapshot locally using my source policy" ("Select a profile claim first" without one) |
| TR118 | The last 8 checks stay in the view (at most 8 MiB together, oldest dropped first), per acting Person, reader, document and source policy; a matching one shows "Cached independent local check at {t} for this exact document and source policy. It may be stale; explicitly check again to refresh. No remote search runs in the background." and its result |

**Profile claims**

| # | Behaviour |
| --- | --- |
| TR119 | "Profile claims and independent checking", "A signature identifies the publisher. It does not verify the amount. Claims use one exact activity definition, role, evidence class and period from the analysis controls above. The reader keeps their own source choices.", "Issuer, private/public audience, extra viewers and term use the disclosure controls above. A public signed payload does not widen its private holder Record." |
| TR120 | "Experience claim" → "Credential" → "Activity recommendation"; "Claim title" ("Contribution history claim"), "Declared amount or count", "Comparator: at least" / "Comparator: exact", "Metric: raw activity quantity" → "Metric: reporting occurrences (including zero reports)" → "Metric: occurrences with positive reported quantity", "As of (optional RFC3339; empty means now)", "Public claim identifier (empty starts a new claim)", "Expected current claim revision" (0), "This revision states a claim" / "This revision withdraws the claim" (withdrawing sets the amount to 0) |
| TR121 | A claim takes the analysis controls' subject, role, single activity definition, single evidence class, counterparty basis and period, and the disclosure controls' issuer, audience, viewers (with the acting Person) and term: "Select one exact activity definition and one evidence class in the analysis controls first", "Choose a claim term of 1–366 days", "Choose the current claim revision", "Use a date and timezone such as 2026-10-01T00:00:00Z" |
| TR122 | "Preview exact manual claim": "Publisher declares a manual claim", the activity definition, "Publisher {kind}:{id} · subject {kind}:{id} · {comparator} {amount} · {metric} · {level} · audience {JSON} · expires {t}", "Sign and retain the reviewed claim" ("Preview the exact claim before signing"); notice "Review the exact issuer, subject, amount, basis, audience and term before signing this claim." |
| TR123 | "Original signed claim to retain" and "Verify and retain claim" |
| TR124 | "My retained claims about the selected profile" (64 per request, "More retained claims"): "Publisher claims: {title} · amount {value} · authority at check {b} · current retained {b}" with "Inspect publisher statement". **changed** |
| TR125 | An inspected claim: "Review minimal evidence sharing", its provenance and activity definition, then "No current numerical claim: this signed revision withdraws the statement. An unavailable generated summary does not assert zero contribution." or "Publisher {kind}:{id} claims {comparator} {amount} · {metric} · {level}. As of {t}; expires {t}. Authority at last check: {b}"; "Check locally using my source policy", "Export original signed claim", "Open claim Record and visibility"; on one's own (or the local Organ's, for administrators) "Prepare a reviewed claim revision", "Prepare a reviewed withdrawal" (fill the forms); after an export "Copy original claim document" |
| TR126 | A generated claim's provenance: "Publisher declares a generated claim from recipe {id} revision {n} · state {state} · partial inputs {b}. This signature does not verify recipe execution." |
| TR127 | A check: "Publisher claims {x}; this reader sees support {y} · {Partial support in visible evidence, Matches visible evidence, At least this much is supported by visible evidence, Visible evidence exceeds the stated amount, The total could not be calculated safely, or Unknown: no counted evidence in this view} · partial {b}", "Missing evidence is not proof of missing activity. This check uses the permitted evidence already on this Lince, under your source choices.", and the analysis behind it (TR67–TR75). **changed** |
| TR128 | A credential check: "Issuer trusted for this exact activity: {b}. Delivery quantity added: zero." and "This checks current issuer authority, signed scope, expiry, withdrawal and your source filters. It does not verify physical delivery." |
| TR129 | A claim check runs inside one request, the view waiting, with no progress and no Stop. **changed** |

**Automatic summaries (recipes)**

| # | Behaviour |
| --- | --- |
| TR130 | "Reviewed automatic local summaries" and "Reuse the claim's activity, issuer, audience and output term above. Only publication-approved receipt evidence enters this summary. Private Transfers, accounting, contact paths and known/proximity criteria are excluded. No remote Ask around runs automatically." |
| TR131 | "Recipe identity (empty for a new recipe)", "Current recipe revision" (0), "Signing permit lifetime in days" (30), "Local refresh interval in seconds" (60), "Save paused after approval" (default) / "Start automatic updates after approval", "Review exact automatic-publication scope" |
| TR132 | The review: "Actual reviewed source policy: all-visible counting {b} · included issuers {…} · excluded issuers {…} · included counterparties {…} · excluded counterparties {…} · exclude everywhere {…}" ("none configured", "any permitted identity"), "Output {metric} · role {role} · evidence {level} · {comparator} comparator · counterparty basis {basis} · period {from} to {until}. Raw evidence is published; policy-weighted indices are not.", "Permit for {kind}:{id} to update claim {id} about {kind}:{id} until {t}. Each output lasts at most {n} seconds. Starting claim revision {n}.", the activity definition, "Approved audience: {JSON}. Public signing permit identifies Cell {id} of Organ {id}, key {key}. Private controller and input policy remain outside the generated document.", "The publisher signs a bounded calculation statement. Readers still choose their own sources and check original evidence. Unavailable inputs produce an explicit withdrawal/status rather than an invented zero.", "Sign and save this exact publication permit"; notice "Review the exact output scope, signing Cell, audience and expiry before enabling automatic publication." |
| TR133 | Refusals: "Choose a permit term of 1–366 days", "Choose the current recipe revision", "Choose a local refresh interval of 30–86400 seconds", "Review this exact publication permit first", "Choose a controller, recipe revision and local refresh interval of 30–86400 seconds", "Published automatic summaries use approved public receipts and explicit identities, without private contact paths, known/proximity criteria or network endpoints", "Publication recipe exceeds 96 KiB" |
| TR134 | "My private publication recipes" (64 per request, "More private recipes"): "{title, or Publication recipe} · {mode} · {status, or pending}" with "Inspect recipe and update status". **changed** |
| TR135 | An inspected recipe: "Current publication authority is withheld. The previous signed output remains historical evidence; a fresh authorized review is needed for publication." and "This recipe has been superseded and cannot publish new outputs." when so; "Refresh local publication status"; "Automatic summary: {mode} · {status} · checked {t} · next {t}"; "Recompute from local permitted public evidence"; unless revoked "Pause automatic publication", "Enable the reviewed automatic publication", "Revoke this recipe and withdraw its output"; with an output "Review sharing this recipe's changing outputs" (TR8, recipe sharing) and "Inspect the last signed output"; "Prepare a fresh reviewed recipe revision" (fills the forms, paused); "Open private recipe Record and visibility" |
| TR136 | An enabled recipe republishes by itself on the Cell at its refresh interval, whether or not a Trust view is open |

**The rest**

| # | Behaviour |
| --- | --- |
| TR137 | Saved with the workspace as a Sand: position, size, placement and appearance only; drafts, reviews, results and the check cache are never saved. On restore the panel comes back empty — its content is not rebuilt (the same inside a user composition). **changed** |
| TR138 | Closing the panel forgets its asking-around query on the Cell |
| TR139 | Several Trust panels are independent |
| TR140 | Laboratory: while it suspends the panel, the panel asks for no identity choices and no progress; while it blocks changes, every request, reads included, is refused "Changes are unavailable in the Laboratory" |
| TR141 | Values are shown as the backend sends them: ids, hashes, Unix seconds, JSON, and Rust names of enums ("AtLeast", "Quantity", "NeedLinkedReceiver", "Some(…)") |
| TR142 | Fields and buttons are named by caption and reached with Tab; notices and "Waiting for the Cell…" are not announced; a toggle's state is only in its caption; the sections are not landmarks. **changed** |
| TR143 | Every change of any kind redraws the whole column. **changed** |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| TR3–TR8 | each entry point calls into the Trust Castle and opens a new panel | named events inside the boundary — "inspect experience" {subject}, "check claim" {document}, "compare Organ root" {Organ}, "review sharing" {Record, kind, scope}, "open trust" — whose default handler opens a Trust view | **changed** (`05e` §10) |
| TR5–TR7 (the analysis that runs by itself), TR52, TR66, TR129, TR19 | an analysis, path search or claim check holds the view ("Waiting for the Cell…") inside one request, no progress, no Stop; any other request refused "Wait for the current request" | each runs as a background job: progress as latest-only values, Stop immediate, other requests overlap; an automatic analysis starts only when the view is first shown large enough | **changed** (`05n` §5; `05k` "background analysis with progress") |
| TR23 | a reply to any request sent before any keystroke is dropped ("Draft changed. …") | a result is dropped only when its request no longer exists (superseded by a newer request of the same kind, stopped, or its view closed); exact reviews still lapse when a field they cover changes | **changed** (`05n` §5) |
| TR84, TR85 | progress asked for every second while queued or running | progress arrives as a latest-only value; nothing is asked while idle | **changed** (`04` principle 6) |
| TR36, TR74, TR76, TR82, TR85, TR86, TR88, TR103, TR105, TR111, TR112, TR113, TR124, TR134 | lists of 64 per request with "Older …", "More …" or "Next … page"; documents in 4,096-character pages; 16 or 8 per page | continuous lists: only rows in view exist; a long document is one scrolling text where only visible lines are laid out | **changed** (`05u` #31) |
| TR11, TR30 | up to 128 profiles in one request; 16 "Use …" and 12 "Choose …" buttons | a shared chooser (dropdown with a filter) over a windowed profile query | **changed** (shared controls; `05u` #31) |
| TR44, TR97, TR127 | comparisons as lines of text | a comparison view: the claimed amount beside the observed support; the current and proposed fingerprints side by side | **changed** (`05k` "Trust: forms; a comparison view; analysis results") |
| TR21 | refusals with internal prefixes | the plain reason | **changed** (as O74) |
| TR25 | a lost connection leaves "Waiting for the Cell…" and refuses every request | the request in flight is answered with the connection's refusal; the view resumes with the connection; drafts kept | **changed** |
| TR137 | the panel restores empty | restored as a fresh Trust view of its saved size and place | **changed** (defect) |
| TR143 | every change redraws the whole column | only changed rows update | **changed** (`05f` §3–4) |
| TR142 | silent notices; state only in captions | the notice a polite live status; toggles with a pressed state; each section a named group | **changed** (X3) |

---

## I. Instinct (the handbook reader, its two helpers, and the lesson samples)

Sources: `native/instinct.rs`, `instinct/{reader,habit_ui,import_ui,persistence,tests}.rs`, `import_ui/tests.rs`,
`instinct/practice.rs` and `practice/{lessons,work,automation,tools,community,commitments,disk,local,media_practice,visual,input,cleanup,laboratory_practice,tests}.rs`;
`native/practice_cells.rs` and `practice_cells/persistence.rs`; `native/tutorial.rs`, `tutorial/highlight.rs`; the places that
call into it: `description.rs` (links), `sand_store.rs` and `edit_mode.rs` (store entry), `workspace.rs` (saving, first-run
seeding), `workspace/recovery.rs`, `canvas_host/{lifecycle,snapshot,registry}.rs`, `custom_castle.rs`, `app.rs`,
`laboratory/{catalogue,workspace}.rs`, `actions.rs`, `protein_area.rs`; the model crate `crates/practice/src/{content,handbook,practice}.rs`;
the backend it reaches: `engine/src/instinct.rs`, `engine/src/instinct_import.rs`, `engine/src/karma_habits.rs`,
`engine/src/file_sync/lingua/habits.rs`, `engine/src/actions.rs` and `actions/dispatch/{vocabulary,karma/habits}.rs`,
`karma/src/scheduling/calendar/timezone.rs`, `transport/src/protocol.rs`; the handbook `institute/trails/Lince.lingua`
(its `lince.practice` declaration and pages "Using Instinct", "Karma", "Daily habit helper", "Trail and handbook import").
It has no i18n keys: every string is English. Laboratory cases: `load_errors_are_shown_without_panicking`,
`child_records_are_ordered_indented_and_restore_their_section`, `pages_embed_records_and_navigation_is_independent_and_bounded`,
`saved_reader_restores_geometry_and_selection_without_copying_the_book` (reader);
`timeout_releases_import_controls_and_ignores_a_late_result`, `cancelling_a_preview_is_local_and_submitted_import_is_disclosed`
(import); the 17 practice cases listed in TU. The habit helper's four tests are plain unit tests.

Instinct is the store's "Instinct" ("Read Lince's guide and tutorials."): a reader of Lince's external handbook, a
publication of Records found beside the program or named by `LINCE_CONTENT`, not data in the user's Cell. It lists the
handbook's pages by chapter, shows one page at a time, and starts that page's lesson. Two helpers that write to the Cell
are built into it: the **handbook import** (at the bottom of every page) turns the handbook into ordinary Records, and the
**daily habit helper** "Daily Cleaning Room" (on the "Karma" page) creates a daily task, its Frequency and its reset Rule.
The module also holds the tutorial's lesson engine ("practice"). Its mechanism (the card, the highlight, Free and
Assisted, Next, Skip, Close, Keep, Discard, progress) is already listed as TU1–TU40 in `crates/workspace/PARITY.md`;
this list adds what TU leaves to "each component's own list": the sample Cells and files a lesson prepares, what each lesson's
"Next" performs and when a step counts as done. Today's handbook declares 65 pages in 13 chapters ("Welcome and finding
help", "Interface foundations", "Areas without Protein", "Records and meaning", "Protein and data-backed Areas", "Getting
work done", "Automation and trying outcomes", "Cells, Organs and sharing", "Transfers", "Trails and data on disk", "Local
files and developer components", "Audio, spatial and reusable components", "Inspecting and maintaining Lince"), 4 practice lessons and
65 reading lessons naming 97 operations; that is content, not behaviour, and changes without code.

| Part | Lines | Changed on the new core | Whose |
| --- | --- | --- | --- |
| The reader | I1–I30 (30) | 5: the handbook from the Program; Enter runs Find; progress as a live row; links and lesson starts as named events; nothing rebuilt per command | the reader; I1, I25–I29 shell; I16 the text renderer's; I15's start the Program's |
| The handbook import | I31–I43 (13) | 6: a background job with Stop; a virtual list; plain reasons; a polite status; named events | the reader |
| The daily habit helper | I44–I62 (19) | 4: the quantity as field patches, only while shown; Completed shown at once; no single-request lock; named events | the reader (a Karma feature by meaning) |
| Practice: lesson samples | I63–I104 (42) | 3: sample Cells, files and peers owned by the Program; no 250 ms polling | the Program's lesson engine, acting through the named components |
| **Total** | **104** | **18** | |

Scope, as `crates/boards/DECISIONS.md` B-05 to B-08 do for the boards: the page text is drawn by the shared
Record-text renderer (`description.rs`), which has its own list; the store entry, restore messages, first-run seeding,
custom Castles, scenes and credits are the shell's (marked *shell*); the lesson card, highlight, input gating, the recovery
chord and the lesson flow are TU1–TU40 (the Program and the Stage); I63–I104 are the Program's lesson engine (marked
*Program*) acting through each component, and each component's own list should carry the named event that performs its step, as
T91, O81 and OP39 already do. `tutorial::Start` (starting "area-record-actions" in Free) has no caller and no line.

### The reader (I1–I30)

**What it shows**

| # | Behaviour |
| --- | --- |
| I1 | Store entry "Instinct", "Read Lince's guide and tutorials.", "720 × 520", with a miniature of the reader, in the "Castles" group; placed at the centre of the view on the active workspace, opening on the first page. Only in builds with the handbook (the `instinct` feature). *shell* |
| I2 | A frame 720 × 520 by default, surface background, 12 px padding, content clipped. At its top "Instinct" (18 px) and "Suggested basics: Welcome → Interface → Areas → Records → Protein. Start any page freely; the remaining chapters are optional." (13 px) |
| I3 | A search row: a text field (multi-line, 22 px text, no length limit), "Find" (tooltip and accessible name "Find a page or concept") and "All" ("Show every page") |
| I4 | Below it the chapter list on the left (28 % of the width, scrolling, named "Instinct Records") and the page on the right (the rest, scrolling, named by the page's title), 16 px apart |
| I5 | At the bottom "‹" ("Previous chapter"), "{n} / {N}" and "›" ("Next chapter"); "‹" is disabled on the first entry and "›" on the last. Under them the handbook import controls (I31) |
| I6 | When the handbook cannot be loaded: only the title, the introduction, "Instinct could not be loaded." (16 px) and the error as "{file}: {message}" or "{message}" (for example "file:///content/instinct/Broken.lingua: malformed Record") |
| I7 | When no handbook is found: "No external handbook is installed. Open a content folder in the source reader, or place content beside Lince.", the search row, then "No Instinct Records are embedded." (16 px); no list, page, footer or import controls |

**Its data: the book**

| # | Behaviour |
| --- | --- |
| I8 | The handbook comes from `LINCE_CONTENT` (a folder or an address; empty means none), else a "content" folder beside the program or one level above it, else "lince/content" in the user's configuration folder; its entry is "Lince.lingua", else "Instinct.lingua", else "instinct/Instinct.lingua". It is read once per run, when the first reader opens, and shared by every reader; changes on disk show after a restart. **changed** |
| I9 | The book's Records: every Record of the publication with a (non-identity) "#instinct" assertion, plus every Record those link to, again and again. A Record without a UID gets one that stays the same when its text changes. A link that does not resolve fails the whole book ("@{slug} does not resolve"), as do a parse error and a Record with more than one identity |
| I10 | Its entries, in order: the 65 pages of the handbook's practice declaration in its order (only those found), each under its chapter's title (the chapter Record's head, else the chapter's name); then every other book Record except those whose slug starts with "step-" or "instinct-", under the chapter "Reference", ordered by their "#part-of", "#instinct" or "#position" amounts, then head, then UID. A Record without a slug is identified by its UID. Today the first entry is "learn-philosophy" |

**The chapter list**

| # | Behaviour |
| --- | --- |
| I11 | A chapter heading (16 px) before each run of entries of one chapter; each entry a full-width button with its title (tooltip and accessible name: the title), at least 32 px tall, not indented |
| I12 | The open entry is marked with a 3 px accent bar at its left and an accessible "selected" state, and is scrolled into view whenever the reader is drawn. Pressing an entry opens its page |
| I13 | "Find" keeps the entries whose "{slug or UID} {title} {chapter}" contains the field's text (trimmed, case ignored), with headings only for kept entries; an empty text keeps all; "All" empties the field and shows every entry. The filter never changes the open page; with no match the list is empty, with no message. The text survives moving between pages and is not saved |
| I14 | Enter in the search field adds a line; only "Find" applies the text (a text with a line break matches nothing). **changed** |

**A page**

| # | Behaviour |
| --- | --- |
| I15 | The page's title (26 px). On the 65 handbook pages: "Learning progress: {Visited / Practiced / Skipped / Unavailable}" (13 px) when progress is recorded under the page's name (progress is read only when a lesson starts in this run, TU36), and "Free" and "Assisted", which start the page's lesson in that mode (TU1; nothing happens if no lesson matches the page, or while the Laboratory suspends the workspaces). The start is the Program's. **changed** |
| I16 | The page's text, without surrounding `"""`, drawn by the shared Record-text renderer (formatting, links, images, diagrams, WGSL previews, embedded Records); embedded and linked Records resolve in the user's own Cell. *the renderer's list* |
| I17 | One "Earlier idea" button per earlier page this page builds on (the declaration's foundations that are in the book), its tooltip and accessible name that page's title; "Related reference" when the page names a reference page (tooltip: its title). Each opens that page |
| I18 | A link in the text to a book entry (its slug or UID, with or without "@" or "record:") opens that entry here and scrolls to it; a link to another Record opens that Record's full view from the user's Cell; an address, a ".lingua#" reference or a "#" reference opens the source view. **changed** |
| I19 | On the "Karma" page (a "Reference" entry) the daily habit helper (I44) follows the text |

**Moving around**

| # | Behaviour |
| --- | --- |
| I20 | "‹" and "›" open the previous and next entry of the whole book (pages, then "Reference"), whatever the filter; "{n} / {N}" counts every entry |
| I21 | Opening an entry shows its page from the top; the chapter list keeps its scroll position. An unknown entry is ignored |
| I22 | Several readers are independent: each has its own page, filter, import status and habit form |
| I23 | The list and the page take Tab focus; arrows scroll 28 px, Page Up and Page Down a page, Home and End to the ends; the wheel scrolls 28 px per line (pixel scrolling as given). If keyboard focus was inside the reader when it is drawn again, it moves to the open entry |
| I24 | Every command (an entry, "‹" "›", "Find", "All", an import status change, "Review text") draws the whole reader again: the page scrolls back to its top and the open entry is revealed again. **changed** |

**Saved, restored and the rest**

| # | Behaviour |
| --- | --- |
| I25 | Saved with the workspace: the open entry (slug or UID), position, size, placement and appearance. Not saved: the filter, scroll positions, import status, the habit form. *shell* |
| I26 | A saved entry no longer in the book, or none, opens the first entry. A saved entry must be 1–256 bytes without control characters, the position finite and the size finite and above 0; otherwise the reader is skipped on restore and reported as "Instincts: {n} skipped ({reason})" in "Workspace restored with compatible items. …". *shell* |
| I27 | On the first run only (no saved workspaces, no workspace error, a handbook found), a reader on the first entry is placed at the centre of workspace 1; never again once workspaces are saved, even after the user closed it. *shell* |
| I28 | A reader keeps its entry inside a custom Castle and in a saved scene (kind "instinct", setting "page", at most 256 bytes, empty for the first entry; "Invalid Instinct page." when invalid). The canvas host offers it as "Instinct", "Read an existing Instinct page. An empty page uses the existing library.", placeable, configurable and composable. *shell* |
| I29 | Its credits panel lists Noto Sans Symbols 2, DejaVu Sans, Fontique, pulldown-cmark, mermaid-rs-renderer, resvg, AccessKit, Bevy and Lato. *shell* |
| I30 | While the Laboratory suspends the workspaces, the reader's commands and its store entry do nothing |

### The handbook import (I31–I43)

**Preview**

| # | Behaviour |
| --- | --- |
| I31 | "Preview handbook import" at the bottom of every page (builds with the handbook only); pressing it while a request is under way does nothing |
| I32 | It sends a preview request: "Waiting for the Cell…" and "Cancel import". Refused before sending: "The Cell is disconnected." (also in the Laboratory), "The Cell is busy or disconnected. Preview again when it is available." |
| I33 | The Cell computes the preview from its own copy of the handbook and writes nothing. Only the local owner may ("forbidden: Handbook import requires the local owner session."), with the permission to create Records. Other refusals: "consequence: Open an external Instinct publication or place content beside Lince.", "consequence: The local Organ is unavailable." |
| I34 | A preview shows "Review the exact Records below. Cancel makes no changes.", "{created} new · {reused} reusable · {n} conflicts", then a scrolling pane "Handbook import Records" (at most 180 px): each conflict first, then per Record three lines "{head} · @{slug} · {uid}", "Quantity: {amount}[ @{unit}]" or "Quantity: No quantity", "Assertions and identity: {list}" (each "is " for the identity, "#{concept}", " → {object title}", ": {amount}", " @{unit}", joined by ", "), with "Review text" / "Hide text" showing that Record's text (one at a time); last "Lince Instinct Vocabulary: {uid}", "Concepts and units:" and one "#{name} · {uid}" per line. **changed** |
| I35 | Conflicts, any of which blocks the import: "The handbook Vocabulary has different ownership or meaning."; "Handbook concept #{name} has a different name, Vocabulary or definition."; "{head} (@{slug}): the slug belongs to another Record."; "{head} (@{slug}): this UID already has different content, quantity, identity or Assertions." ("{head}: …" without a slug). A Record already there with the same text, slug, quantity, unit, identity and Assertions, plain, not deleted and in the local Organ, is reusable |

**Import**

| # | Behaviour |
| --- | --- |
| I36 | "Import these Records" appears only with a fresh preview that has no conflicts and nothing under way. It imports exactly what was previewed: "consequence: The handbook preview changed. Preview again before importing." when the Cell's preview differs; "consequence: {the conflicts, one per line}" when conflicts appeared |
| I37 | The import is all or nothing: a private Vocabulary "Lince Instinct" owned by the local Organ; one concept per assertion name and unit (its English term preferred, the handbook's name kept as its original); the new Records as plain Records with their slugs, text, Assertions, unit and quantity (recorded as a Fact); reusable Records untouched. Identities derive from names, so they are the same on every Lince and a second import reuses them. Imported text never starts a lesson, enables a Rule or runs a Command. Result: "Imported {created} Records; reused {reused}. Reading and learning progress are separate."; the button becomes "Close import status" and every listed Record gets "Inspect Record", which opens its full view. **changed** |

**Cancel, time limits and errors**

| # | Behaviour |
| --- | --- |
| I38 | "Cancel import" removes the status, list and buttons at once and sends nothing. Once "Import these Records" was pressed, and after a successful import, the button reads "Close import status"; closing it before the import's answer (or after its time-out) also notifies (source "Instinct") "The import was submitted to the Cell. Closing this status does not cancel the atomic import. Preview again to inspect the result." **changed** |
| I39 | No answer within 30 s: a preview shows "Preview timed out. The database was not changed. Preview again when the Cell is available."; an import "The Cell has not confirmed the import. It may still finish. Preview again to check before resubmitting."; an answer arriving later is ignored. **changed** |
| I40 | The Cell's refusals are shown as sent, prefixes included ("consequence: …", "forbidden: …"); after one, a shown preview stays but cannot be imported. An answer without data is ignored, so the request waits for the time-out (I39). **changed** |
| I41 | The import status belongs to its reader: it survives moving between pages, is not saved and ends with the reader |
| I42 | The status line is plain text: a change is not announced. **changed** |
| I43 | Inside a lesson the reader works on the lesson's sample Cell and "Inspect Record" opens the Record from there; after an import the imported Records count as the lesson's samples (allowed in Assisted, kept by Keep). *Program* |

### The daily habit helper "Daily Cleaning Room" (I44–I62)

**What it shows**

| # | Behaviour |
| --- | --- |
| I44 | Shown on the "Karma" page (I19) and by the "habits" lesson (I87). "Daily Cleaning Room" (18 px) and "Each day sets one Need (-1). Completing it sets zero. Preview the Record, Frequency and Rule before importing." (14 px) |
| I45 | "Local time (HH:MM)": a one-line field of at most 5 characters, "18:00" at first; "Timezone (UTC or an IANA name)": one line, at most 255 characters, "UTC" at first. Both are trimmed when used |
| I46 | "Clock gap: shift forward" cycles through "Clock gap: skip" and "Clock gap: pause"; "Repeated time: first" toggles with "Repeated time: second" (their tooltips and accessible names stay "Clock gap" and "Repeated time") |
| I47 | "Preview daily task", "Import daily task", "☐ Cleaning Room completed" / "☑ Cleaning Room completed" (an accessible checkbox named "Cleaning Room completed", checked when the task's quantity is 0) and "Open Karma"; under them a status text (13 px) |
| I48 | The form survives moving to other pages of the same reader; it is not saved; each reader has its own |

**Preview**

| # | Behaviour |
| --- | --- |
| I49 | "Preview daily task" shows "Preparing the import preview…". Refused before sending: a timezone that is not parts separated by "/" (each non-empty, of letters, digits, "_", "-", "+", not starting with "-"; at most 255 bytes in all): "invalid-input: timezone must be a canonical IANA-style identifier"; "No Cell connection"; "The sample Cell is disconnected." (in a lesson); "The Cell is busy or disconnected. Retry when it is available."; "Importing is unavailable in the Laboratory" |
| I50 | The Cell's refusals: "conflict: Use local time as HH:MM"; "conflict: Use a valid local time from 00:00 to 23:59"; "conflict: The first local time is in a clock gap. Choose shift forward or skip before importing" (pause, when the time falls in a gap); "conflict: No installed timezone rules resolve an upcoming daily occurrence" (also an unknown zone); "conflict: A habit import requires a local Organ"; "conflict: The first habit date is out of range", "… time is out of range". It needs permission to read Records and Frequencies. An answer without data: "No import preview returned" (for an import: "No import result returned"); an unreadable one shows its decoding error |
| I51 | The preview text: "First occurrence: {local date and time, e.g. 2026-11-27T18:00:00.000} in {timezone} · {the instant in UTC, RFC 3339, or "unavailable"}": the earliest coming occurrence of that local time from two days back to three days ahead, applying the gap and repeated-time choices ("skip" passes over a day whose time falls in a gap). Then "record: Cleaning Room (@cleaning-room)", "frequency: Cleaning Room daily (@cleaning-room.daily)", "rule: Cleaning Room daily reset (@cleaning-room.daily-reset)", each ending " · exists" (with its current name and slug) or " · will be created"; then each conflict; then "Current task quantity: {q}" when known |
| I52 | Conflicts: "The imported {record / frequency / rule} was deleted; reimport preserves that decision"; "@{slug} is already in use". After an import the preview always shows the imported definition, whatever the form says: "Already imported. Existing settings, quantities and pauses are kept." and "Initial occurrence: …" |
| I53 | "The preview is out of date. Preview again before importing." when the form changed since the preview, or the task's quantity changed since (so also right after an import or a completion) |

**Import**

| # | Behaviour |
| --- | --- |
| I54 | "Import daily task" is enabled only with a preview of the current form, without conflicts, not out of date, and nothing under way (pressed otherwise, as a lesson's Next does: "Preview the current settings before importing"). It shows "Importing the daily task…" |
| I55 | The import creates in the Cell, or completes: the Record "Cleaning Room" (@cleaning-room, "Clean the room. Completing this task sets its quantity to zero.", quantity 0); the Frequency "Cleaning Room daily", every day at the chosen local time and zone from the first occurrence, missed occurrences merged, then activated; the Rule "Cleaning Room daily reset" (condition "-1 * freq(@cleaning-room.daily)", threshold "!=0", consequence: set the quantity), so each day sets the quantity to -1. Their identities are fixed per Organ; the same request twice has no second effect |
| I56 | Import refusals ("conflict: …"): "The import preview changed. Preview again before importing", "This import request ID was used for different contents", "The habit declaration must contain its Record, Frequency and Rule", "The habit declaration identities changed", "The imported habit Record needs a quantity", "The imported Frequency is unavailable", "The imported Rule is unavailable", "The imported Rule identity is unavailable", "The imported Rule is missing a field", "The import is incomplete. Review its objects before retrying", "The imported task is unavailable"; the conflicts joined one per line. It needs permission to create and update Records and Frequencies and to update Karma, and a configured Karma runtime |
| I57 | Success: "Daily task imported. Edit its ordinary Rule in Karma." and the task's quantity |

**The task**

| # | Behaviour |
| --- | --- |
| I58 | Once the Record is known (a preview that found it, or an import) its quantity is followed live: "Current task quantity: {q}" and the checkbox follow every change (the Rule's daily -1 re-enables the checkbox); a Record that disappears clears it. **changed** |
| I59 | "Cleaning Room completed" is enabled only when the Record and its quantity are known, the quantity is not 0 and nothing is under way (pressed otherwise, by a lesson: "Import the daily task first"). It sets the quantity to exactly 0: "Completing Cleaning Room…", then "Cleaning Room completed." and "☑". **changed** |
| I60 | One request at a time: while one is under way every control of the helper does nothing, the gap and time toggles and "Open Karma" included. **changed** |
| I61 | "Open Karma" opens a Karma Castle at the centre of the view on the active workspace, its search set to the Rule's slug from the last preview (empty without one). **changed** |
| I62 | Inside a lesson the helper works on the lesson's sample Cell. *Program* |

### Practice: what lessons prepare and perform (I63–I104, *Program*)

The lesson flow, card and messages are TU1–TU40. A lesson's "Next" performs its step's operation on the samples
below and waits for it to count as done (TU17–TU21); positions are canvas coordinates on the practice workspace.

**Sample Cells and files**

| # | Behaviour |
| --- | --- |
| I63 | A lesson that needs data gets a sample Cell in its own folder "instinct-practice/{id}" beside the workspace file (a temporary folder without one): its own database, Commands folder and Karma runtime; "learn-fiote" adds a Fiote host. It holds "Instinct sample 1" and "Instinct sample 2" (TU4). Every view the lesson opens works on it; pointing one at personal data refuses with "This view uses the isolated practice Cell. Close practice before choosing personal data." (source "Instinct"). **changed** |
| I64 | The sharing, transfer and disk lessons add a second sample Cell: the first is renamed "Practice personal Organ", the second "Practice shared Organ", each with its own keys. For contacts, organ-sync, devices, mail, discovery, conversations, calls and blob-sync both also serve local network peers (local reach, unknown peers accepted); for organ-sync, mail, discovery, conversations, calls and blob-sync they are also paired with each other and the shared note (I93) is chosen for the peer. Up to 30 s, then "Preparing the local peer timed out. Skip or Close remains available."; any failure makes the step unavailable with its reason |
| I65 | Files a lesson writes in its folder: "practice-project" with "note.txt" ("A practice file."), "main.rs" and "practice.pdf" (ide, language-components, documents, terminal, external-files; "Preparing the local files timed out. Skip or Close remains available."); "recordings/instinct-demo.wav", 0.1 s at 440 Hz (recorder, area-sound; "Preparing the sound sample timed out."); "simulation-runs"; "record-files"; "blobs" and "blob-sample.txt"; the two Persons' keys |
| I66 | Preparation refusals, shown as the step's status: "Waiting for the isolated practice Cell.", "Wait for the isolated Cell, then Retry.", "The prepared Record is missing.", "The Cell runtime is unavailable.", "The sample action timed out. Retry, Skip or Close." (30 s), "The Cell did not confirm the sample Record.", "The Cell did not project the sample.", "The Cell did not confirm the concept.", "This example is unavailable. Skip or Close to keep reading.", "Wait for the sample view, then Retry.", "This practice session closed.", "Invalid practice source.", "The practice directory must be an ordinary directory.", and each fixture's own ("The shared note was not confirmed.", "The prepared Person was not confirmed.", …) |
| I67 | The practice note: "My practice note", "Today I tried Lince.", slug "instinct-note", quantity -1, created in the sample Cell the first time a lesson needs it; its full Record view opens (not in the work and shader lessons) |
| I68 | Close tells every sample Cell to stop: Karma runtime off, Commands shut down, file sync off, peers closed, Fiotes stopped, offered or accepted file copies stopped, every active Rule paused and every active Frequency paused, sound stopped (TU29–TU30's "stopping" state, at most 30 s: "Stopping the sample timed out.") |
| I69 | Keep writes the sample Cell and its Records into "retained.json" in its folder (TU32); Discard closes the Cell and deletes its folder (TU31) |
| I70 | Kept examples reopen at the next start: each kept folder's Cell opens again with its keys and sound library. A broken one: "A kept example could not be restored: {id}: {error}. Its files were preserved." (source "Instinct practice"); all at once: "Kept examples could not be restored: {error}" (after 30 s: "Restoring retained practice timed out."). Checked: ordinary folders and files, no links ("A retained practice file is not an ordinary file.", "Retained practice metadata is not a file."), metadata at most 1 MiB ("Retained practice metadata is too large.") naming its own folder ("Retained practice identities do not match their directory.") |
| I71 | A practice's property Areas act only on its own sample Records; a kept practice's stay disarmed (TU32) |

**What each lesson prepares and what "Next" performs** (· separates steps; "done" is when the step counts as done)

| # | Behaviour |
| --- | --- |
| I72 | "sands" (practice lesson): open Edit mode (done when open; also "edit-mode") · a Square at (0, 0) and a Plain text at (240, 0), unless the user placed them in this step (the first of each is adopted; done when both exist) · the Square moved to (120, 80), sized 280 × 200 and pinned (done when so) · both unpinned, grouped, the Square a fixed-size row holding the text (done when grouped in a row) |
| I73 | "castles": the pair placed at once; compose as in I72 · ungroup and detach ("The sample composition is missing. Retry or Skip.", "The sample text is missing. Retry or Skip."; done when neither is grouped and the text has no layout parent) |
| I74 | "workspaces": the workspace "Instinct example" made once, then back to the practice workspace ("The example workspace could not be created."; done when it exists and the practice workspace shows). "canvas": the pair, zoom 80 %, recentred (done at centre (0, 0) and 80 %) |
| I75 | "text-sands": the Plain text set to "My practice note" and an Editable text "Today I tried Lince." at (0, 240) (done when both). "appearance": the Square's Surface colour set to rgb(44, 106, 90) · removed (done when set, then absent). "shortcuts": Edit mode's Shortcuts opened (done when shown) |
| I76 | "areas-of-influence" (practice lesson; "learn-areas-of-influence" starts it, "area-forces" starts at its second step with the Area placed at once): the pair and a square Area 320 × 320 at (360, 0) ("The sample Area could not be placed."; done when it exists) · attract · repel: physics on for the practice workspace, Edit mode → Areas → the Area selected, attraction on, the direction set, strength 100, the Square moved to (420, 0) (done when the Square feels a force from the Area in that direction). With the sample Cell ready, the Square carries "Instinct sample 1"'s values and the Area matches that title |
| I77 | "area-effects": the Area scaled to 1.5 and the Square moved to (360, 0) (done when the Square's scale is 1.5) · scale 1 and the Area disabled (done when so). "area-inspection": Edit mode → Areas → the Area selected (done when selected) |
| I78 | "protein" (practice lesson; "protein-presentation" starts at its third step): an Area at (360, 0) with a Protein of the sample Cell listing the first sample with "head" and "body" (other lessons: both samples, and "quantity"), 2 columns (done when it has a Protein) · the query editor opened, set to both samples and run ("The query editor is unavailable. Skip or Close."; done when both rows show) · only "head" and "quantity" kept (done when exactly those). "protein-arrangement": one column (done with 2 rows in 1 column) |
| I79 | "area-record-actions" (practice lesson; its sample Protein Area made at once): an Area at (900, 0) matching the title "Instinct sample 1", setting quantity 1 on entering and 0 on leaving (done when armed and the first sample placed) · the first sample moved to its centre · then out to its right, its width plus 400 from its centre ("Prepare the sample matching Area first.", "Wait for the property Area to be ready, then Retry.", "The sample Sand is missing. Retry its Protein setup."; done when the Cell confirms the entry, then the exit, and the sample shows 1, then 0) |
| I80 | "learn-record": the note gets the unit "practice-session" (a new concept) (done when prepared and its view open; the same for "learn-assertion", "facts" and "record-castles"). "learn-assertion": concepts "note", "practice-note" (a kind of note) and "related"; the note tagged and identified as "practice-note" and "related" to "Instinct sample 1". "facts": the note at 0, start 2026-10-04, due 2026-10-05, estimate 30, its timer started and stopped; its view shows its last 5 Facts |
| I81 | "learn-ontology": as "learn-assertion", plus the names "nota-de-pratica" (pt) for practice-note and "sample-kind" (en) for both concepts ("The Vocabulary example was not confirmed."); an Ontology Sand at (700, 0) inspecting the sample, labelled "nota-de-pratica → practice-note" and "sample-kind → choose note or practice-note" (done when it shows the sample; O81). "record-castles": as "learn-assertion"; an Assertion Castle at (600, 0) on the note, a Relation Castle on the note and "Instinct sample 1", and that sample's full view |
| I82 | "todo": a Todo Sand at (900, 0) on the note; complete · undo, through its own control (done when the note's saved quantity is 0, then -1). "kanban": the note tagged "task" and "todo"; a Kanban at (900, 0) limited to the note; its card moved to the third column (done when the Cell confirms it entered that column's Area). "time": a Work Timer; start · stop (done when running; stopped with a log entry) |
| I83 | "calendar": the note gets start 2026-10-04 and due 2026-10-05; a Calendar at (900, 0) on October 2026 over the sample Area limited to the note; the note opened from it (done when its view is bound to the Calendar). "operation": an Operation Sand holding "@instinct-note", submitted (done when its saved change shows; OP39) |
| I84 | "notifications": the notice "The prepared sample action was confirmed." (source "Instinct practice {session}") and the panel opened (done when open with it) · the notice deleted ("Open the sample feedback first, or Skip.", "The sample feedback is unavailable."; done when gone). Close deletes it and closes the panel if the lesson opened it |
| I85 | "frequency": a Frequency Castle at (460, 0) with "practice-clock", "A one-minute practice clock", "1 minute", starting a minute from now; saved (done when its next occurrence shows) |
| I86 | "learn-karma": once the note exists ("Wait for the prepared note."), a Karma Castle at (800, 0) with the Rule draft "Meet a practice Need" (practice-rule: "@instinct-note", "<0", "@instinct-note = 0"), previewed with the note at -2 · previewed, again when needed (done when previewed) · saved, then the note set to -2 so the Rule meets it (done when the note reads 0) · paused and its history opened ("Save the sample Rule first, or Skip."; done when paused) |
| I87 | "habits": the helper (I44) in a Square 650 × 600 at (480, 0); its own Preview · Import · Completed controls pressed (done when previewed without conflicts; imported; quantity 0) |
| I88 | "commands": the sample Cell's effect worker started; a Karma Castle at (650, 0) with the shell Command "practice-number", "A fixed practice number", `printf '7\n'`; saved · run ("Save the prepared Command first, or Skip."), its runs refreshed every 250 ms until "7" shows (done then). **changed** |
| I89 | "simulation": a Simulation Castle at (580, 0) writing to "simulation-runs" ("Wait for the practice directory."); next event · stop (done when stepped; stopped). Close stops it |
| I90 | "learn-fiote": the note with a thread "Prepared suggestion" and the message "Prepared example: a Fiote could suggest organizing this task before you approve a change. This message was written for practice; no AI provider was called." ("The example thread was not confirmed."); the note's view becomes a Fiote view; its connections opened ("Wait for the prepared Fiote view, then Retry."; done when shown) |
| I91 | "learn-organ": an Organ Sand of the sample Cell at (800, 0) on "Local settings" (done when shown with its settings loaded) · a second one at (1560, 0) for "Practice shared Organ" (done when shown). "devices": "My devices" (done when the roster shows). "mail": an outgoing envelope for the shared note prepared; "Mail" and its outbound mailbox (done when that envelope is listed). "backup": a Configuration Sand; its storage inspected (done when shown) |
| I92 | "contacts": the Organ Sand prepared with the peer's invitation ("Practice shared Organ"); pairing submitted (done when the contact "o-{peer}" is listed). "access-control": a Role "practice-reader" with "record:read", a user "practice-reader" ("Practice reader") and a Record "Practice reader's sample" visible to it; an Access Control Sand; the user inspected and its authority on that Record previewed (done when both show) |
| I93 | "organ-sync": a note "A shared practice note" ("Only this prepared note is selected for sharing.") chosen for the peer; the contact selected, sending on and receiving off, "sync now", then the note's view from the peer Cell (done when the peer shows it) |
| I94 | "discovery": the peer runs a directory and mailbox with a published "Practice bicycle help" ("A prepared Contribution. No real announcement leaves this computer."), saved as "Prepared local discovery service"; the Organ's "Discovery"; a search for "bicycle" · a draft "My practice Contribution" (a contribution, "This draft stays in the isolated practice Cell.") · an open request "Hello from the prepared practice Cell." (done when results, a draft Record, a conversation or Record return). The prepared service has no other destination ("This prepared service has no external destinations.") |
| I95 | "conversations": a conversation "Practice conversation" with the peer, opened by "Practice peer" with "Welcome to this disposable conversation.", its view open; "Hello from Instinct practice." typed and sent (done when shown; T91). "calls": the same conversation (done when its thread shows; counts as read) |
| I96 | "learn-transfer": Persons "Practice giver" and "Practice receiver" with their own keys, "Practice tokens" (10, "A promise is different from a confirmed change."), a proposal "Prepared token donation" (instinct-transfer) promising -1 token, accepted by the receiver at agreement 2; a Transfer Castle at (780, 0) as the giver; agreement 1 · agreement 2 · the promise activated (done at level 1 or more; at 2; with an occurrence). "transfer-automation": also a Rule "Publish a prepared proposal" (practice-transfer-rule: "@practice-stock", "< 0", "@instinct-transfer: publish(@practice-giver)") in a Karma Castle at (1950, 0); paused (done when paused) |
| I97 | "instinct-import": the sample Cell holds "A deliberately conflicting practice Record" (slug "protein", "Cancel this preview; importing must not replace this Record."); a reader at (800, 0) on it; preview (done with conflicts) · cancel (done when the status is gone) · a second reader at (1580, 0) on the empty peer Cell, preview (done without conflicts) · import (done when imported) |
| I98 | "learn-sync": "Practice disk note" (practice-disk-note, 1, "This note was exported from the disposable practice Cell.") and a saved Protein "practice-file-selection" ("Only the practice disk note"); a Sync Sand with "Apply the example file edit"; the folder sync to "record-files" saved (done when "Practice disk note.md" exists) · the edit writes "I edited the exported practice file." into that file ("The prepared export changed. Retry the lesson in a fresh sample." if it changed, is a link or is over 1 MiB) and the note's view opens (done when the note's text is the edit) · the folder sync stopped (done when off). The files and the note are checked every 250 ms. **changed** |
| I99 | "blob-sync": file stores for both Cells and "blob-sample.txt" ("A bundled practice file. These bytes are separate from Record text."); Sync Sands for both Cells at (800, 0) and (1580, 0); the copy sent (done when the peer sees it offered) · accepted on the peer ("The prepared receiving view is unavailable."; done when completed) |
| I100 | "ide": an IDE at (800, 0) with "practice-project" in its explorer and "note.txt" open (done when ready) · its text set to "An edited practice file." and saved (done when saved). "language-tools": the IDE on "main.rs", its language tools shown. "documents": a document viewer on "practice.pdf", next page (done on page 2). "terminal": a Terminal Sand of the sample Cell (done when its controls show). "external-files": the file chooser prepared with "practice.pdf" (done when ready) · cancelled (done when cancelled) ("The file choice is unavailable.", "This local-file lesson is unavailable.") |
| I101 | "recorder": a Recorder Castle at (800, 0) with the sample selected; play (done when playback succeeded; a failed playback counts as read) · stop (done when stopped). "area-sound": an Area, Edit mode → Areas → selected; sound enabled · the sample assigned to entering · previewed (done accordingly; "This sound lesson is unavailable.") |
| I102 | "shaders": the note; a Shader Castle at (800, 0) on "instinct-note" in the sample Cell; the example added (done when shown; without a GPU it counts as read). "topology": 3D and recentred · back to 2D (done in 3D; in 2D); Close restores the view if still as left. "custom-castles": the pair selected, Edit mode → Store; the example custom Castle saved, in the sample folder · added (done when saved; added); removed on Close |
| I103 | "inspection": a "Pin sample" button (180 × 60 at (440, 0)) that pins the Square; Edit mode → General, that control inspected (done when inspected with its connections shown). "information": the Information panel opened (done when shown in Edit mode) · an IDE at (800, 0), its credits shown (done when shown). "laboratory": TU38 (done when the Laboratory closes after showing its captured Sand resources). "This visual lesson is unavailable." for anything else |
| I104 | Reading only: "learn-philosophy", "learn-installation", "instinct", "freedoom", and every step without an operation; "Next" moves on (TU16) |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| I8, I6, I7 | the interface process reads the publication files itself, once per run, and projects the Records; the Cell reads the same files again for the import | the Program reads the handbook on a worker (it already does for lessons, P-51) and gives the reader rows: entry, title, chapter, text, UID, reference, foundations, or the load error; the reader does no file I/O; same texts and order | **changed** (`05x`; P-51; nothing outside the Program touches files) |
| I14 | a multi-line search field; Enter adds a line | a one-line filter field; Enter runs "Find" | **changed** (X3: every action reachable from the keyboard) |
| I15 | progress read from "instinct-progress.json" only when a lesson starts in this run, and redrawn only with the reader | a row from the Program's lesson engine, read at start: shown from the first frame and updating as a lesson records progress | **changed** (`05f` §3) |
| I15 ("Free", "Assisted"), I18, I37 ("Inspect Record"), I61 | direct calls start the lesson, open the Record view, open the source view, spawn the Karma Castle | named events inside the boundary: "start lesson" (page, mode; the Program's `TutorialOp::Start`), "open Record", "open reference", "open Karma" (search) | **changed** (`05e` §10) |
| I24, I12, I23 | every command rebuilds the whole reader: the page scrolls back to its top, the open entry is revealed and focused again | only what changed updates: opening an entry swaps the page's text (shown from the top) and moves the mark; the list is a virtual list (only rows in view exist); an import status change or "Review text" leaves the page's scroll alone | **changed** (`05f` §3–4) |
| I34 | a 180 px pane rebuilt with every Record of the preview | a virtual list of preview rows (only rows in view exist), the counts above it; "Review text" expands one row in place | **changed** (`05u` #31) |
| I38, I39 (and I32's "Waiting for the Cell…", I36) | a request with "Waiting for the Cell…", a 30 s guess at a time-out, a late answer ignored; "Cancel import" only forgets locally | a background job with progress as latest-only values ("Reading the handbook", "{n} of {N} Records checked"); "Stop" is immediate: a preview's result is dropped, an import not yet committed is abandoned and one already committed reports as done; a result for a reader that closed is dropped; no time-out guess | **changed** (`05ag` §C, §E; `05n` §5) |
| I40 (and the prefixes quoted in I33, I36, I50, I56) | refusals shown with internal prefixes ("consequence: ", "forbidden: ", "conflict: ", "invalid-input: ") | the plain reason | **changed** (as O74) |
| I42 | the import status and the helper's status are plain text | a polite live status, announced on change | **changed** (X3) |
| I58 | whole result sets for the task's quantity; the subscription stays open, and the helper re-reads its fields and redraws every frame, as long as its reader exists, even when the "Karma" page is no longer shown | a revisioned watch of that Record's quantity (field patches), open only while the helper is shown and paused while hidden; nothing runs while idle | **changed** (`05f` §3; `04` principle 6; `05e` §11) |
| I59 | "Completing Cleaning Room…", the controls locked until the receipt | the quantity written as a field edit: "☑" at once, back to "☐" with the reason if refused | **changed** (`05f` §8) |
| I60 | one request at a time: every control ignored while one is under way | the form, toggles and "Open Karma" stay usable; a newer preview drops an older answer; an answer for an older form is marked out of date (I53) | **changed** (`05f` §8; `05ag` §E) |
| I22, I41, I48 | a reader off screen keeps its whole tree, its import status and form | a reader is built only while shown large enough; its filter, import status and habit form are view state kept by the shell while it is not built, so nothing the user sees is lost | **changed** (`05e` §11) |
| I63–I71 | the interface process opens sample engines from database files, writes folders and files, starts network peers and effect workers, and keeps kept examples | the Program creates, keeps, reopens and discards sample Cells as Cells of their own; lesson files only under the practice folder, through file grants; the Cell's command host runs the sample Command | **changed** (`05x`; P-50) |
| I88, I98, and the engine as a whole | the lesson engine checks every frame while a lesson runs; Command runs refreshed and the file export checked every 250 ms | a step counts as done from the named event or row change that reports it; the Program's jobs report their state; nothing polls | **changed** (`04` principle 6) |

---

# Appendix: the backend data each component uses today

What each old component reads and writes, with the backend's names, as the inventories found it: the
contracts the Program's adapter (`crates/interface/src/adapter/life.rs`) has to answer for the new components.
The new components never call these themselves (`05x`); they subscribe to typed queries and send typed
actions (`src/queries.rs`, `src/actions.rs`) that the adapter translates.

## Backend contracts (TC, WT, TL)

### TC — the Time Castle

**Reads**

- **The schedule** — one live subscription: `cell::ClientMessage::Subscribe { id: nucleus::new_uid("clock"), protein }`
  with `protein = protein::schedule::query(window, filter)` (`protein/src/schedule/mod.rs:27`, the calendar query with
  `source = protein::Source::Schedule` and one `Predicate::ProjectionWindow`) and `protein.order = selection.order`
  (built `native/time_castle.rs:476-478`, sent `:545-552` through `protein_area::auxiliary_sender(world, source)` —
  the local `CellBridge.outgoing` or the remote Organ's session, `protein_area.rs:716`). `window:
  nucleus::projection::Window { from_ms, until_ms, timezone }` from `Settings::window`
  (`presentation-models/src/time_castle.rs:268`). `filter`/`order` from the saved `ScheduleSource { cell:
  records::Source, draft: queries::ProteinDraft }` (`draft.compile()`), or the linked Area's
  `protein_area::Config::query()`, or nothing; order defaults to `Order::Desc("#task")` (`time_castle.rs:251`).
- **Answer rows** — `ServerMessage::Snapshot { id, rows }` / `ServerMessage::Update { id, rows }` (`time_castle.rs:285`),
  each the whole result: rows with `kind == "schedule-entry"` deserialized as `lince_presentation_models::time_castle::Entry`:
  `uid`, `record_uid`, `head`, `quantity` (decimal text), `category` ("timed" | "all-day" | "overdue"), `time`
  (`TimeRange { from_ms, until_ms }`), `origin` (`kind`: "manual" | "need" | "projection"; `occurrence`:
  `nucleus::projection::OccurrenceLink`; `cause`: `nucleus::simulation::Cause` with `RuleOccurrence { rule_uid,
  revision, event_id, frequency, intended_at_ms }`; `allocation`: `{ cursor_offset_ms, duration_ms }`;
  `allocation_order`: `[release, position]`), `preview`, `start_date`, `due_date`, `estimate_min` (also `record_kind`,
  `slug`, `organ`); one row `kind == "projection-status"` with `status: nucleus::projection::Status` (`Updating {}` |
  `Ready { base_ms, expires_ms }` | `Incomplete { base_ms, reason: Incomplete }`, reasons `Budget`, `ExternalEffects`,
  `RuleFailure`, `UnavailableRuntime`, `PastWindow`, `UnsupportedFilter`, `UnsupportedUnit`) and `timezone`.
  `ServerMessage::Error { id, message }` for the subscription or the connection (`time_castle.rs:370`).
- **What the backend computes** (`protein/src/schedule/mod.rs:33-110`): manual entries from Records (fields `uid`,
  `kind`, `organ`, `head`, `slug`, `quantity`, `start_date`, `due_date`, `estimate_min`; the "work" extension's
  `projection_occurrence` links via `store::records::all_extensions(.., "work")`) in `schedule/manual.rs`; applied
  Karma occurrences (tables `karma_rule_application` status 'applied' ⋈ `recurrence` ⋈ `record_extension` work) in
  `schedule/admitted.rs`; the forecast from the projection cache (`store::projection::read_schedule`, or
  `previous_schedule` while updating) in `schedule/forecast.rs`; the work-order allocation
  (`nucleus::schedule::allocation::allocate`, priorities from `assertion_order::values` for the `#` order fields, base
  = the forecast's `base_ms` or now) in `schedule/allocation.rs`; sorted by start, allocation order, uid; at most
  `nucleus::projection::MAX_SPANS` (50,000), else `Incomplete::Budget`; access-filtered per actor.
- **The forecast** — the transport session calls `engine::Engine::request_projection(protein::calendar::context(..))`
  before executing any query for which `protein::depends_on_forecast` holds (`transport/src/session/subscriptions.rs:
  759-765`); the engine computes it on a task, publishes it (`store::projection::publish_schedule`) and arms an expiry
  (`engine/src/projection.rs:161-169, 254`, expiry = base + 1 day or the next scheduled change), each raising
  `query_changed` → `transport::SyncEvent::Projection` → `refresh_inner(SubscriptionChange::Projection)`
  (`transport/src/session.rs:572-575`).
- **Re-reads**: the Cell re-runs the query and re-sends the whole row set on every fact and every forecast publication
  or expiry. The clock opens a new subscription (unsubscribing the old: `ClientMessage::Unsubscribe { id }`,
  `time_castle.rs:587`, or `protein_area::auxiliary_unsubscribe` for an Organ, `:582`) whenever the window no longer
  covers now + horizon (about every 5 minutes), the source, zone or settings change, the connection closes, or
  "Refresh schedule" (`ui.rs:677-683`, which also calls `protein_area::reconnect_auxiliary` for an Organ). Everything
  derived (categories at now, lanes, labels, countdowns) is recomputed on the clock's own redraws (TC13–TC16).

**Writes and actions**

- **Completion (Space)**: `engine::record_change::Request { id: nucleus::new_uid("op"), record_uid, mutation:
  engine::record_change::Mutation::Quantity { value: "0".into() } }` via `crate::native::record_binding::submit`
  (`time_castle/keyboard.rs:137-145`), journaled per Record and sent as `ClientMessage::Act { id: request.id, action:
  engine::actions::Action::ChangeRecord { request } }` (`cell_bridge/requests.rs:97-102`) on the clock's source
  (`protein_area::editor_sender` → `auxiliary_sender` for Records the clock shows, `protein_area.rs:1378-1379`).
- Settings, source and sound are item state (no backend). "Try another date" opens
  `simulation_castle::open_appointment(world, root, record_uid)` (`ui.rs:42`, a what-if on the current data, no write);
  "Open originating rule" calls `karma_castle::open_rule(world, owner, rule_uid)` (`events.rs:63`); the source editor
  is a `protein_castle::spawn` draft (`source.rs:79`); cues go to the local sound thread
  (`sound_cues::Native::{schedule, cancel, preview, catalog}`, `audio.rs:76-119, 183`).

**Events**

- Emits "Record selected" (`lince_presentation_models::time_castle::RECORD_SELECTED`) with `time_castle::Selection { record_uid,
  source, entry, timezone }` through `crate::native::scoped_events::emit` (`ui.rs:715`), on every single selection and
  again when the selected occurrence's Record changes (`time_castle.rs:335-337`).
- Listens to nothing itself. The listener side: Protein Areas whose `Config.listen_record_selection` (and
  `record_cards`) is on get `EventListener(["Record selected"])` (re-checked every frame, `events.rs:67-101`); the
  observer `events::selected` (`events.rs:125`) refuses with `notifications::report(world, "interface::time-castle",
  "Save the current Record edits before selecting another occurrence.")`, opens the preview panel for a projection, or
  replaces the Area's source and query with `full_record::config(record_uid, source)` (`events.rs:223-231`).

**In the new Program's adapter** (`crates/interface/src/adapter/boards.rs`)

- `BoardQuery::Calendar { from, until, zone, area }` is answered by `calendar()` (`boards.rs:238-286`): it takes an
  Area's Protein JSON, sets `source: "calendar"` with one `projection_window` of whole months, calls
  `engine.request_projection(protein::calendar::context(..))`, runs `protein::execute`, maps rows to `uid`, `head`,
  `start_date`, `due_date`, `origin` (the kind as text), `amount`, `source_record`, plus a status row (`uid`
  "projection-status", `head` = the status object, `origin` "status"); it is re-run on `Event::Data` and
  `Event::Projection` (`concerns`, `boards.rs:70-77`; `Projection` comes from `transport::SyncEvent::Projection`,
  `adapter/mod.rs:1296-1297`), and results leave as row snapshots and deltas through `nucleus::rows::Feed` (an
  unchanged result sends nothing).
- **Can serve the Time Castle** with a new variant (e.g. `BoardQuery::Schedule { from_ms, until_ms, zone, filter,
  order }`): the Schedule query is the same calendar query with `source: "schedule"` (`protein::schedule::query`), on
  the same engine path. Missing today: millisecond windows (`calendar()` refuses anything but whole months, "the
  calendar shows whole months"); the order (the `#` keys that drive allocation); the schedule fields in the Program's
  catalogue (`interface/src/fields.rs` has none of `record_uid`, `category`, `time`/`from_ms`/`until_ms`, `preview`,
  `estimate_min`, the allocation, cause and occurrence fields, the status object); remote Organ sources (the adapter
  answers from the local engine only); and a re-run as time passes — the answer depends on now (queued work's base,
  expired and overdue categories, done filtering), which today only the 5-minute window slide and the forecast's expiry
  refresh.
- The completion write already exists: the adapter maps `fields::QUANTITY` to `Mutation::Quantity`
  (`adapter/mod.rs:253`), so Space is `w.mutate(record, quantity, 0)`.

### WT — the work timer

**Reads**

- **Reference lookup** (Time Castle host): `ClientMessage::Subscribe { id: nucleus::new_uid("timer"), protein:
  {"source":"record","where":[{"uid_eq":ref}] or [{"slug_eq":ref}],"fields":["uid","work_logs"],"limit":1} }`
  (`work_timer.rs:483`) through `practice_cells::sender` (the local Cell, or the practice Cell); the previous one
  unsubscribed first (`ClientMessage::Unsubscribe`, `:474-476`, `:490`). Answer: `ServerMessage::Snapshot`/`Update`
  first row `uid` and `work_logs` (`[{ id: "work.log:…", start, end }]`, the "work" extension's logs)
  (`work_timer.rs:356-381`); `ServerMessage::Error` for the subscription (`:400-409`).
- **Record card host**: no query of its own; the card's Protein asks for `work_logs`, `spent_seconds`, `running_since`
  when a "work_timer" field is shown (`protein_area/model.rs:244-250`) and passes the row to `work_timer::refresh`
  (`protein_area/rows.rs:1103`).
- **Standalone**: no backend; `LocalTimer { logs: Vec<Entry { id, start, end }> }` kept in the item (setting "timer").
- **Re-reads**: the one-row subscription is live (re-sent on every fact touching the Record); a new subscription per
  reference change. The display ticks on a 1-second wake while any interval runs (`work_timer.rs:553-565`).

**Writes and actions**

- `engine::record_change::Mutation::Timer { running: bool }` (`work_timer.rs:322-327`) and
  `Mutation::WorkLog { log_id: "work.log:…", value: Option<serde_json::Value { start, end }> }` (`:265-273`) in a
  `Request { id: nucleus::new_uid("op"), record_uid, mutation }` via `record_binding::submit` (`:241`) →
  `ClientMessage::Act { id, action: engine::actions::Action::ChangeRecord { request } }`
  (`cell_bridge/requests.rs:97-102`); receipts `ServerMessage::ActionOk { id }` / `ServerMessage::Error { id, message }`
  matched by the request id (`work_timer.rs:383-409`).
- Backend semantics: `Timer { running: true }` writes `work.log:{request id}` = `{ start: now, end: null }`;
  `running: false` ends every running log at now; a no-op is a receipt with `changed: false`
  (`engine/src/record_change.rs:798-823`); `WorkLog` ids must start "work.log:" and be ≤ 160 bytes ("Invalid work log
  identity", `:757-762`); both need write permission on the work logs ("This Record property is not writable",
  `:632-652`); log rules `engine::private_work::WorkMetadata::{validate, validate_log}` (`MAX_WORK_LOGS` 4,096,
  `MAX_WORK_BYTES` 1 MiB, `MAX_WORK_TIMESTAMP_BYTES` 64).

**Events**: none emitted or heard. Tutorial operations `practice::Operation::StartTimer` / `StopTimer`
(`work_timer.rs:305-310`), checked by `instinct/practice/work.rs:160-165`.

**In the new Program's adapter**: nothing yet. Needed: `work_logs` (and `spent_seconds`, `running_since`) in the
catalogue (`interface/src/fields.rs`), and a way to send `Mutation::Timer` and `Mutation::WorkLog` — the adapter's
`mutation()` refuses other fields ("this field cannot be edited here yet", `adapter/mod.rs:242-272`) and its action
allowlist has only "create-record" and "sand-package" (`adapter/actions.rs`).

### TL — time limits

No backend. A `TimeLimit(Duration)` on an element (default 10 s, `time_limit.rs:21-29`); the deadlines live in one
resource, the earliest one armed on a single `visibility-time-limit` thread that rings the interface's wake signal
(`time_limit.rs:34-71, 102-160`). Its user: tooltips get `TimeLimit(TooltipDuration)` when shown unless anchored
(`icons.rs:560-571`). `time_limit::pause` / `resume(elapsed)` from the sandboxed Laboratory
(`laboratory/workspace.rs:340, 464`). No events.

## Backend contracts (K)

The castle talks to the Cell through `cell::ClientMessage` (= `transport::protocol::ClientMessage`) on the
interface's Cell bridge (`practice_cells::send`, which picks the practice Cell when the castle belongs to the
practice). Replies are `ServerMessage::{Snapshot, Update}` for the lists and `ServerMessage::{ActionOk { created,
data, warnings }, Error { message, code }}` for actions; `warnings` are never shown. Every send passes
`karma_castle.rs:360` (`send`): refused in the Laboratory, then `practice_cells::send`
(`practice_cells.rs:123`).

### Live lists (old-style `ClientMessage::Subscribe`, whole row sets)

Sent at `karma_castle.rs:566–572` (`maintain`, once per castle; queries built at `karma_castle.rs:454–474`);
`ClientMessage::Unsubscribe` at `karma_castle.rs:505` when the castle is gone. Every `Snapshot`/`Update` carries
the whole result again (`karma_castle.rs:686–770`).

| # | Protein | Fields the castle uses | Used for | Backend |
| --- | --- | --- | --- | --- |
| 0 | `{"source":"karma_rule"}` (no limit) | `uid`, `name`, `slug`, `revision`, `state` ("active"/"paused"), `record` (resolved target uid), `bindings` (`nucleus::karma::ConditionBinding`: `authored`, `target`, `reading`), `fields[]` (`uid`, `kind` condition/threshold/consequence, `source`, `revision`) | the table, edits, shared-field suggestions, readings, Simulation names | `protein/src/karma_rules.rs:19` (recurrences with a condition, newest first, readable only) |
| 1 | `{"source":"record","fields":["uid","slug","head","quantity","numeric_extensions"],"include":{"numeric_extensions":true}}` | `uid`, `slug`, `head`, `quantity`, `numeric_extensions[]` (`namespace`, `property`, `value`) | "@slug" and extension suggestions, Record hints, Simulation names | `protein/src/execution/mod.rs:91` |
| 2 | `{"source":"frequency"}` (all fields) | `uid`, `slug`, `next_at_ms`, `status` | "freq(@slug)" suggestions, Frequency hints | `protein/src/sources/frequency.rs:20` |
| 3 | `{"source":"transfer","fields":["uid","slug","head","parties","promises","karma_state"]}` | `uid`, `head`, `parties[]` (`actor`, `actor_head`), `promises[]` (`uid`), `karma_state` (`nucleus::transfer::karma::Snapshot`), and the context row `kind:"transfer_context"`, `acting_person` | Transfer suggestions and schedule templates, names in labels | `protein/src/execution/mod.rs:107`, context row `protein/src/transfers/query_context.rs:47` |

### Requests that read (`ClientMessage::Act`, answered once)

| Engine action | Answer used | When | Sent at | Backend |
| --- | --- | --- | --- | --- |
| `engine::actions::Action::RosterStatus` | `data.karma.{executing, reason, runtime_failure.{message, retrying}}` | every 5 s per castle, when none is outstanding | `karma_castle.rs:542–547` | `actions/dispatch/organ_management.rs:223` → `karma_execution.rs:36` (`karma_device_execution`) |
| `Action::PreviewKarmaReading { source }` | `data.value` (string or null) | at most once a second per hovered reading inside a call | `karma_castle/ui.rs:1426–1434` | `actions/dispatch/karma/rules.rs:16` → `karma_editor.rs:35` |
| `Action::InspectKarmaRuleHistory { rule, limit: 10 }` | `data.applications[]` (`at`, `revision`, `status`, `reason`/`unavailable`, `evidence.{source, evaluation.{readings[], computed, gate_passed, carried}}`, `effects[].{position, attempt, status, reason}`) | the tutorial's pause step only | `karma_castle/history_ui.rs:48–57` | `rules.rs:26` → `karma_history.rs:154` |
| `Action::InspectKarmaSchedules { schedule: None }` | `data[]` (`uid`, `name`, `revision`, `cancelled`, `boundaries[].{uid, input.{purpose, date, target, consequences}, intended_at_ms, status, reason, rule, current}`) | castle opens; after a schedule save; "Refresh outcomes"; any change of the four lists (even with the panel closed) | `karma_castle/schedules_ui.rs:440–445` (`submit` at 151) | `actions/dispatch/karma/schedules.rs` → `karma_schedules.rs:108` |
| `Action::PreviewKarmaScheduleDates { date, timezone, gap, fold }` | `data[]` (`date` as `DateInput`, `at_ms`, `rules` version) | "Resolve local date" | `karma_castle/schedules_ui.rs:324–334` | `karma_schedules.rs:54` |
| `Action::PreviewKarmaProposal { request: engine::karma_preview::Request }` | `data` = `engine::karma_preview::Report` | "Run unsaved Rules" | `karma_castle/preview_ui.rs:454–461` | intercepted at `engine/src/actions.rs:2223` → `karma_preview.rs:238` (the installed Simulation runner; the dispatch path refuses it) |
| `Action::InspectKarmaCommands` | `data.commands[]` (`uid`, `slug`, `head`, `revision`, `configuration.{kind, script or program, arguments}`, `host`, `unlimited`, `sample`, `history[]` up to 20 with `at`, `status`, `stdout`, `stderr`, `value`, `error`) | "Refresh results"; after an accepted save or run | `karma_castle/commands_ui.rs:205–210`, `349–354` | `actions/dispatch/karma/commands.rs:95` → `commands.rs:817` |
| `Action::SignalEndpoints { request: engine::signal_endpoints::Request::Inspect }` | `data.{audience, endpoints[] (store::signal_endpoints::Endpoint), streams[], saved, issued_token.{endpoint, token, path}}` | opening the Ailuros panel; "Refresh access" (every other `SignalEndpoints` answer carries the same data) | `karma_castle/ailuros_ui.rs:275` (`submit` at 179–197) | `actions/dispatch/signals.rs:17` → `signal_endpoints.rs:213` |

### Writes and actions

| Engine action | Fields sent | Revision guard | Sent at | Backend |
| --- | --- | --- | --- | --- |
| `Action::SaveKarmaRule` | `identity: Some(RuleIdentity { name, slug })`, `rule: Option<uid>`, `expected_revision`, `fields: [nucleus::karma::rule_field::RuleFieldInput; 3]` (`Text { source }` or `Reference { uid, revision }` for a linked shared field), `request_id` | rule revision; shared field revisions | `karma_castle.rs:395–412` (`save`) | `actions/dispatch/karma/rules.rs:32` → `karma_editor.rs:55` (`save_karma_rule`) |
| `Action::SetRecurrencePaused { recurrence, expected_revision, request_id, paused }` | rule uid and revision | rule revision | `karma_castle/ui.rs:494–507` | `actions/dispatch/karma/recurrences.rs:211` |
| `Action::DeleteRecurrence { recurrence }` | rule uid | none | `karma_castle.rs:434–442` (`delete_next`) | `recurrences.rs:191` |
| `Action::SaveKarmaSchedule { schedule, expected_revision, name, boundaries: Vec<nucleus::karma::scheduled_change::BoundaryInput>, request_id }` | boundaries built in the interface (purpose, `DateInput` After/Instant/Local with tzdb, gap, fold, target, consequences) | schedule revision | `karma_castle/schedules_ui.rs:213–230` | `actions/dispatch/karma/schedules.rs` → `karma_schedules.rs:198` |
| `Action::CancelKarmaSchedule { schedule, expected_revision, request_id }` | — | schedule revision | `schedules_ui.rs:232–243` | `karma_schedules.rs:522` |
| `Action::RetryKarmaSchedule { schedule, expected_revision, boundary, request_id }` | boundary uid | schedule revision | `schedules_ui.rs:245–257` | `karma_schedules.rs:572` |
| `Action::SaveKarmaCommand { target, expected_revision, slug, head, configuration: nucleus::command::Command::{Shell{script}, Process{program, arguments}}, host, unlimited }` | — | command revision | `karma_castle/commands_ui.rs:259–292` | `actions/dispatch/karma/commands.rs:63` → `commands.rs:186` |
| `Action::RunKarmaCommand { command, request_id, numeric }` | `numeric` = not unlimited (decided in the interface) | request identity | `commands_ui.rs:294–308` | `actions/dispatch/karma/commands.rs:86` → `commands.rs:356` |
| `Action::SignalEndpoints { request: Request::Save { endpoint, expected_revision, name, public_key, signal_slug, enabled, cooldown_seconds, minimum, maximum, expires_at } }` | from the access editor | endpoint revision | `karma_castle/ailuros_ui.rs:325–348` | `signal_endpoints.rs:213` |
| `Request::SetEnabled { endpoint, expected_revision, enabled }` | — | endpoint revision | `ailuros_ui.rs:278–288`; after provisioning `ailuros_ui/setup.rs:1158–1170` | same |
| `Request::IssueToken { endpoint, expected_revision }` | answer holds the secret token | endpoint revision | `ailuros_ui.rs:210–219` | same |
| `Request::Save` (enrollment from the setup: disabled, −1,000,000 to 1,000,000, 90 days) | public key from the inspected firmware | — | `ailuros_ui/setup.rs:732–757` (sent through `backend` at 498–516) | same |
| `Request::ConfigureStream { signal, value_type: Some("jpeg") or None, source_url: "", expected_revision }` | — | stream revision | `setup.rs:518–548` | `signal_endpoints.rs:213` → `signal_streams.rs:503` |

Clipboard writes (no backend): the issued token (`ailuros_ui.rs:221–243`) and the setup JSON (`ailuros_ui.rs:245–272`).

### Local work in the interface process (not the backend)

The firmware setup runs `lince_ailuros` on a thread of the interface (`setup.rs:550–578`), its completion checked
every frame (`setup.rs:1001–1190`): `serial::ports` (642), `project::probe` with the Nix toolchain (645),
`project::board` (648, 692), `rfd::FileDialog::pick_folder` (652), `serial::Session::open(..).identity` (669),
`begin_setup` (681), `project::export_for_board` (691), `project::compile` (696), `project::flash` (720),
`Session::configure` with the Wi-Fi password (782), `Session::status` (794). It opens other components directly:
`simulation_castle::open_current` (`preview_ui.rs:378`), a query of every `SimulationCastle` in the workspace
(`preview_ui.rs:395–403`), `video_castle::open_signal` (`setup.rs:822–830`), `ide::spawn` (`setup.rs:845`). Other
components call in: `karma_castle::open_rule` / `open_draft` (`karma_castle.rs:146–190`) from `demeter_castle.rs:586`,
`time_castle/events.rs:63`, `transfer_castle/karma.rs:55, 87`; `spawn` from `instinct/habit_ui.rs:377`,
`component_push.rs:221`, `instinct/practice/{automation,commitments}.rs`.

### How often it reads again

| Data | Today |
| --- | --- |
| rules, Records, Frequencies, Transfers | pushed whole on every change of their results, for as long as the castle exists (open or not) |
| execution status | `RosterStatus` every 5 s per castle |
| live readings | `PreviewKarmaReading` at most once a second per hovered reading inside a call; a 1-second wake while a countdown or such a reading is hovered (`ui.rs:1472–1484`) |
| schedules | on open, after a save, on "Refresh outcomes", and on every change of any of the four lists, also while the panel is closed |
| commands | on "Refresh results", after an accepted save or run (the tutorial: every 250 ms) |
| device access | on opening the panel, on "Refresh access", and in every `SignalEndpoints` answer |
| simulation, history, date resolution | only on request |

### Validation and evaluation: interface today vs backend

In the interface today:

- Rule drafts: the slug check (`nucleus::valid_slug`) and `Draft::valid` limits (`karma_castle.rs:384`); the
  choice between `RuleFieldInput::Text` and `Reference` (`presentation-models/src/karma.rs:79–91`).
- The Karma DSL is read in the interface for display and suggestions: `fragments` tokenizes "@name" outside
  quotes (`karma.rs:228`); `reading_at` finds the enclosing reading with
  `nucleus::karma::rule_field::check_condition_source` and `nucleus::karma::Condition::parse` (`karma.rs:267–312`);
  `bound_reading` maps authored tokens to bound targets with `Condition::parse` and
  `nucleus::expr::{binding_reading, assertion_binding, HAS_ASSERTION}` (`karma.rs:33–71`); `element_label` parses
  extension readings (`karma.rs:141–162`); `insert_at`/`insert_element` edit the text (`karma.rs:165–226`); the
  suggestion catalogue is built from every rule, Record and Frequency (`karma/suggestions.rs`) and the Transfer
  readings and templates from validated `nucleus::transfer::karma::Snapshot`s (`karma/transfers.rs`).
- Frequency countdowns are computed from `next_at_ms` and the local offset (`karma.rs:314–407`).
- Schedules: dates are parsed and boundaries built in the interface (`karma/schedules.rs:60–188`: RFC 3339,
  `nucleus::parse_duration`, `CivilDateTime::from_naive`, `TimeZoneId::new`, consequences with
  `RuleConsequence::parse`); the default tzdb revision comes from `nucleus::karma::simple_frequency::utc_provider()`
  (`schedules.rs:11–23`); drafts are rebuilt from rows with `RuleConsequence::as_text` (`schedules.rs:202–240`).
- Simulation: the `engine::karma_preview::Request` is built, validated (`Request::validate`) and fingerprinted
  (`Request::fingerprint`) in the interface (`preview_ui.rs:314–367`, 452, 516, 545) to refuse early and to mark
  stale results; spans are parsed there (`preview_ui.rs:284–305`); the report's text is composed there
  (`preview_ui.rs:604–719`), as is the history's (`history_ui.rs:100–169`).
- Commands: `nucleus::command::Command` is built and the arguments JSON parsed in the interface
  (`commands_ui.rs:259–281`); `numeric` is decided there (`commands_ui.rs:295–297`).
- Ailuros: the cooldown is parsed (`ailuros_ui.rs:327`), the expiry default computed (`ailuros_ui.rs:96`); the
  firmware `lince_ailuros::configuration::Configuration` (with the Wi-Fi password) is built and validated
  (`setup.rs:436–496`), `CameraPins::validate` (`setup.rs:808–810`), and the device identity compared with the
  enrolled key (`setup.rs:430`); the enable after provisioning is guarded by the device's revision in the interface
  (`setup.rs:1158–1170`).
- The execution status is interpreted from `RosterStatus` data (`karma_castle.rs:627–660`).

In the backend: the canonical condition, binding resolution, threshold (`Gate::parse`) and consequence parsing,
target resolution and authorization, automatic-rule validation and every revision check of a rule save
(`karma_editor.rs:55–233`, `319–431`); condition evaluation for readings (`karma_editor.rs:35–53`); rule
listing visibility (`protein/src/karma_rules.rs`); schedule date resolution against installed tzdb artifacts and
every schedule rule (`karma_schedules.rs`); the simulation itself (`karma_preview.rs`, the installed runner);
command definitions, queueing and running (`commands.rs`, `commands/runner.rs`: the 30-second limit); endpoint
access and tokens (`signal_endpoints.rs`). Permissions: rule saves `frequency:create`/`frequency:update`, delete
`frequency:delete`, pause `frequency:update`; readings, previews and history `record:read` (+ `frequency:read`);
schedules `frequency:read`/`create`/`update`; commands `organ:update` (+ `record:create` for a new one);
`SignalEndpoints` `permission:assign` and more; `RosterStatus` `organ:read`.

### What the new Program's adapter answers

None of it. `crates/interface/src/adapter/actions.rs` allowlists only `create-record` and `sand-package`, and Boards'
typed `outbox::Action`s; no Karma action (`SaveKarmaRule`, `SetRecurrencePaused`, `DeleteRecurrence`,
`PreviewKarmaReading`, `InspectKarmaRuleHistory`, the five schedule actions, `PreviewKarmaProposal`, the three
command actions, `SignalEndpoints`, `RosterStatus`) is mapped; any other action JSON is refused ("this action is
not one the Program knows"). `boards.rs` answers only Boards' typed queries (notices, assertions, completions,
calendar, threads, messages, Linguas, concepts). `mod.rs:486–512` would pass the four Protein queries through as a
revisioned `ClientMessage::Watch`, but `rows.rs:130–144` keeps only the field names of `crates/interface/src/fields.rs`
and drops the rest: a rule row would keep `name`, `slug` and `revision` and lose `fields`, `state`, `bindings` and
`record`; Frequency rows lose `next_at_ms` and `status`; Records lose `numeric_extensions`; Transfers lose
`parties`, `promises` and `karma_state`. Schedules, commands, device access, the execution status and history are
action answers today, not queries, so there is nothing to watch. Rules are not Records (they are recurrences with
shared field rows), so `Request::Mutate`/`Change` field writes do not apply to them.

### Open questions (K)

- **Q1 — The unit of an edit.** A rule is a recurrence plus three shared field rows and an identity; a save
  compiles all three together on the backend (bindings, target) and a shared field can change several rules at
  once. "Shown at once, reverted on refusal" needs a rule-level overlay keyed by rule uid and revision, and typed
  Karma actions and queries (like Boards' `BoardQuery`/`outbox::Action`) with field ids the catalogue lacks.
- **Q2 — Column widths in a virtual list.** Today's columns fit every row; with only rows in view, the default
  above (widen as wider rows appear) can make columns jump while scrolling.
- **Q3 — Where the DSL is read.** Accent tokens, binding-aware hints, extension labels, insertion rules and
  schedule dates are parsed in the interface today with `nucleus` code; the new core needs either a shared
  "Karma expression field" control that embeds that code, or backend queries for tokens, completions and readings.
- **Q4 — Simulation as a cancellable background query.** The backend has no cancel for `PreviewKarmaProposal` (a
  run may last up to 12 h); whether a changed draft restarts the run by itself (`05ag` §A) or waits for "Run" is
  open, given its cost.
- **Q5 — The firmware setup and secrets.** USB, compile, flash and file dialogs run in the interface process
  today; on the new core they belong to the Program or a backend worker, with the Wi-Fi password and issued tokens
  kept out of rows, history and the saved scene, and the enroll → prepare → provision → enable sequence guarded by
  receipts and revisions rather than shown at once.

## Backend contracts (F, TR)

### F — the Frequency Castle

**Reads**

| Data | How | Old code |
| --- | --- | --- |
| Every readable frequency | `transport::ClientMessage::Subscribe { id: "frequency-castle-{entity}", protein: {"source":"frequency"} }` — the whole-row subscription: one `ServerMessage::Snapshot`, then a `ServerMessage::Update` with the **whole** row set whenever the result changed; `ClientMessage::Unsubscribe` when the castle is gone | `frequency_castle.rs:334-341` (subscribe, in `maintain`), `:312` (unsubscribe), `:371-461` (receive) |
| The source | `protein::Source::Frequency` → `protein/src/sources/frequency.rs::execute_frequency`: `store::frequency::all` (ordered by slug, uid), per row `store::records::quantity`, `store::karma::frequencies::{get_handle, get_revision, get_activation}`, `store::karma::schedules::list_cursors` (next beat only for Armed or Leased cursors); permission "frequency:read" (`protein/src/execution/access.rs:95`) | — |
| Row fields sent | `kind` ("frequency"), `uid`, `slug`, `head` (purpose), `quantity` (exact decimal), `every`, `anchor_at`, `created_at`, `next_at_ms`, `next_local`, `handle_revision`, `head_revision_hash`, `active_revision_hash`, `last_run_revision_hash`, `last_run_parameters`, `definition` (`karma::FrequencyAst` JSON), `source` (canonical DSL), `status` | — |
| Row fields used | decoded into `presentation-models::frequency::model::Frequency`: uid, slug, status, quantity, handle_revision, the three revision hashes, last_run_parameters, definition, next_at_ms, next_local (`head`, `every`, `anchor_at`, `created_at`, `source` ignored) | `frequency_castle.rs:427-437` |

How often: the frequency source's footprint is opaque (`protein/src/dependencies.rs:214-220`: only Record queries are analysed), so **every** committed change in the Cell re-runs the query, which re-reads every frequency with several store reads per row; when the result differs the whole row set is resent and the castle compares it again (`view.rows.values == rows`, then `Frequency::same_layout` per row). Schedule cursor moves (a beat) change `next_at_ms`. No polling; the subscription is never paused except by a suspended Laboratory, and is not renewed after a reconnect.

**Writes and actions**

| Action | Rust name | Old code | Backend |
| --- | --- | --- | --- |
| Create and save | `engine::actions::Action::SaveKarmaFrequency { request_id: "frequency-edit-…", frequency_uid: Option<String>, expected_handle_revision: Option<u64>, frequency: nucleus::karma::FrequencyAst, restart: bool }` inside `ClientMessage::Act { id: "frequency-castle-…", action }` | `frequency_castle.rs:280-291` (`save`), `:248-255` (`submit`) | `engine/src/actions/dispatch/karma/frequencies.rs:17` → `Engine::save_karma_frequency` (`engine/src/karma_control.rs:30`): revision pairing check, compile, calendar-provider admission, `store::karma::frequencies::{create_with_schedule, revise_with_schedule}` (stale → "Karma object changed; current handle revision is {n}"), then publishes the definition; permission "karma:update" (`actions.rs:4751`) |
| Delete | `engine::actions::Action::DeleteFrequency { frequency: uid }` | `frequency_castle/ui.rs:137-145` | `engine/src/actions/dispatch/karma/entries.rs:123` → `store::frequency::{resolve, delete}` (refused when a rule or Signal binds it, a rule condition reads `freq` of it, or a Program trigger reads it; soft-deletes the Record and pauses the schedule); permission "frequency:delete" (`actions.rs:4650`) |
| Receipts | `ServerMessage::ActionOk { created }` (the frequency's Record uid) or `ServerMessage::Error { message }` (`EngineError` display, prefixes included) | `frequency_castle.rs:462-497` | `transport/src/session.rs:673-688` |
| Tutorial | presses the same Save; reads the castle's rows for "practice-clock"'s `next_at_ms` | `instinct/practice/automation.rs:186-188`, `:245-247`; `frequency_castle.rs:362-369` | — |

**Computed in the interface today** (the backend recomputes the definition's validity, but the form logic exists only here):

- Parsing "Every" into `karma::CadenceStep` and describing steps and intervals
  (`presentation-models/src/frequency/interval.rs`).
- Building the whole `FrequencyAst` (`Draft::definition`, `presentation-models/src/frequency/model.rs:160-268`):
  slug validation (`karma::Slug::new`), `karma::simple_frequency::frequency_from_cadence` for new
  frequencies (elapsed vs. UTC calendar, the fixed policies of F32), the edit-merge rules (rename keeps
  the definition; cadence edits keep the policies, a calendar edit keeps time zone, tzdb, gap and fold),
  and `FrequencyAst::compile` before sending (`model.rs:265`).
- Compiling calendar definitions to describe them and fill the edit form (`model::schedule`, `Draft::edit`,
  `model::edit_date`); deciding `restart` (`frequency_castle.rs:285-289`); following the scheduler's next
  beat in an untouched "Next date" (`ui.rs:386-429`).
- The countdown: `model::Next` from `next_at_ms` and the device clock, with the local offset, re-checked
  every frame and advanced once a second by a wake (`frequency_castle/ui.rs:469-522`).
- In the backend only: the next beat (`next_at_ms`, `next_local` from schedule cursors), admission, revision
  checks, in-use checks, scheduling itself.

**What the new Program's adapter answers:** nothing typed. `boards::answered` (`crates/interface/src/adapter/boards.rs:64-66`)
lists no frequency query, and `adapter/actions.rs:34-41` allows only `create-record` and `sand-package`, so
`SaveKarmaFrequency` would be refused "this action is not one the Program knows" (`adapter/mod.rs:603-605`).
Partly by accident: a raw `{"source":"frequency"}` subscription would pass through as a revisioned
`ClientMessage::Watch` (`adapter/mod.rs:500-512`), but `adapter::rows::row` keeps only catalogued fields
(`crates/interface/src/fields.rs`): `kind`, `head`, `quantity`, `slug`, `created_at`, `source` (the DSL text,
under the notice log's field name) and `definition` (flattened to JSON text); it drops `status`,
`next_at_ms`, `next_local`, `handle_revision` and the hashes, so neither the countdown nor an edit could
work. `Request::Delete` → `Action::DeleteRecord` (`adapter/mod.rs:568-575`) already works for a frequency's
Record: the engine routes it to the same guarded `store::frequency::delete`
(`engine/src/actions/dispatch/records/editing.rs:105-119`), under the Record-delete permission instead of
"frequency:delete".

### TR — the Trust Castle

**Reads and actions** — there are no subscriptions: every read is an action answered once, its result in
`ServerMessage::ActionOk { data }` (`data.trust`, `data.identity` or `data.measurement`), refusals in
`ServerMessage::Error { message }`. All go through `ClientMessage::Act` in `send_action`
(`trust_castle.rs:586-607`), one at a time per view; `request` wraps a command in `TrustAnalysis`
(`trust_castle.rs:572-584`).

| Purpose | Rust name | Old code | Result kinds |
| --- | --- | --- | --- |
| Identity choices | `engine::actions::Action::TrustAnalysis { person, request_id: "trust-ui-…", request: nucleus::trust_analysis::commands::Command::Context }` | `trust_castle.rs:719`, sent by itself at `:1066-1080` | `contact_context` (person, organ, up to 128 `{uid, head, kind}` profiles, partial, organ_admin) |
| Contacts | `Command::{PreviewContact { draft: ContactDraft }, PublishContact { review: ContactReview, expected_review }, ImportContact { document, as_organ }, ListContacts { before, as_organ }, InspectContact { record, as_organ }, ExportContact { record, as_organ }}` | `trust_castle.rs:720-746` | `contact_review` (review + hash), `contact_document`, `contact_list` (64, `next` cursor) |
| Paths | `Command::ContactPaths { policy: nucleus::trust_analysis::paths::Policy, as_organ }` | `trust_castle.rs:747-752` | `contact_paths` (paths, proofs, proof_records, partial) |
| Analysis and saved queries | `Command::{AnalyzeQuery { query: query::Query, as_organ }, SaveQuery { name, query }, LoadQuery { record }, ListQueries { before }}` | `trust_castle.rs:701-718` | `query_analysis` (groups, rows, protocol, withheld, policy, partial, checked_at), `saved_query`, `query_list` |
| Claims | `Command::Claims { request: nucleus::trust_analysis::claims::commands::Command::{Preview, Publish, Import, List, Inspect, Export, Check, InspectDocument, CheckDocument} }` | `trust_castle/claims.rs:170-241` | `claim_review`, `claim_document`, `claim_list`, `claim_check`, `credential_check` |
| Recipes | `Command::Claims { request: Recipes { request: claims::recipes::commands::Command::{Preview, Save, List, Inspect, Recompute, Control} } }` | `trust_castle/recipe_controls.rs:98-145` | `recipe_review`, `recipe_document`, `recipe_list` |
| Serving | `Command::Serving { request: nucleus::trust_analysis::serving::Command::{Preview, Publish, List, Inspect} }` | `trust_castle/serving_controls.rs:136-169`, `:220-224` | `serving_preview`, `serving_permission`, `serving_inspection`, `serving_list` |
| Custody | `Command::Custody { request: nucleus::trust_analysis::custody::Command::{InspectPolicy, SetPolicy, Inventory, Outbox, CancelDelivery, InspectOriginal, Cleanup} }` | `trust_castle/custody_controls.rs:86-138`, `:184-188` | `custody_policy`, `custody_inventory`, `custody_outbox`, `custody_delivery`, `custody_original` |
| Asking around | `Command::Remote { request: nucleus::trust_analysis::remote::Command::{Preview, Start, Poll, Verify, Cancel, Forget, Inspect} }` | `trust_castle/remote_controls.rs:144-182`, `:515-534`; `Poll` every second `:271-344`; `Forget` through the original connection on close, edit or Person change `:286-299`, `:386-397` | `remote_review`, `remote_unavailable`, `remote_started`, `remote_progress`, `remote_artifact`, `remote_cancelled`, `remote_verified` |
| Keys and Organ roots | `engine::actions::Action::Identity { request: nucleus::identity::Command::{PreviewPersonKey, AcceptPersonKey, OrganRoots, ExportOrganRoot, PreviewOrganRoot, AcceptOrganRoot} }` | `trust_castle.rs:656-698`; `trust_castle/root_controls.rs:77-125`, `:155-157` | `identity`: person_key_preview, person_key_accepted, organ_root_proof, organ_roots, organ_root_preview, organ_root_accepted |
| Activity definitions | `engine::actions::Action::Vocabulary { request: nucleus::vocabulary::Command::InspectMeasurement { concept, unit } }` | `trust_castle.rs:642-655` | `measurement` (`nucleus::transfer::receipt::Measurement`) |
| Retaining a collected receipt | `engine::actions::Action::TransferReceipt { person, request_id, request: nucleus::transfer::receipt::Command::Import { document } }` (contacts and claims go through `ImportContact` and `Claims::Import`) | `trust_castle/remote_controls.rs:475-506` | — |
| Stopping a serving approval | `engine::actions::Action::DeleteRecord { target }` | `trust_castle/serving_controls.rs:463-476` | — |
| Opening Records | `crate::native::full_record::open(world, root, record, Source::Local)` (no backend request of its own) | `trust_castle.rs:789-797` | — |

Engine entry points: `Action::Identity` → `Engine::identity_command_with_authorship`, `Action::TrustAnalysis` →
`Engine::trust_analysis_command` (`engine/src/actions/dispatch.rs:68-92`, `engine/src/trust_analysis/commands.rs:120`;
queries in `trust_analysis/queries.rs:176`, listings in `trust_analysis/loading.rs:125`, remote jobs in
`trust_analysis/remote/commands.rs`); Person signing for previews and publications in
`trust_analysis::prepare_contact_action`. Permissions per command: `nucleus::trust_analysis::commands::Command::permission`
("record:read", "record:create", "record:update", "organ:update").

**Backend data behind it:** Person and Organ profile Records (`uid`, `head`, `kind`; a Protein with limit 129),
the local Organ (`store::organs::local`), Record revisions; contact disclosures (`store::contact_disclosures`),
trust queries (`store::trust_queries`), profile claims (`profile_claim_record`), recipes
(`profile_claim_recipe_*`), serving approvals (`record_evidence_serving`), custody policy, commitments and
payloads (`evidence_custody_*`), transfer receipts (`transfer_receipt_record`), identity keys and Organ roots
(`identity_key`, `store::identity_roots`, `identity_succession`, `identity_revocation`) — each kept as a private
Record where the product says so. Asking-around reviews and jobs live in engine memory only (`trust_remote`:
reviews 5 minutes, at most 32; jobs 15 minutes, at most 8, 4 running; 15-second deadline; at most 32 peers).

**How often it reads:** only when a button is pressed; the identity choices once on opening and after a
viewer change (`ServerMessage::SessionAuthenticated`, `ServerMessage::LiveHello { login_required: true }`,
`trust_castle.rs:1090-1096`); the asking-around progress every second while queued or running. Nothing it
shows is live.

**Computed in the interface today:**

- Building and validating every request with nucleus types: the analysis `Query` (`analysis::build` →
  `Query::validate`), the path `Policy` (`path_policy` → `Policy::validate`), `ContactDraft`, claim `Draft` and
  `Descriptor`, recipe `Draft`, serving `Request` (`validate`), custody `Policy` (`validate`), the remote `Draft`
  (`questions()`); parsing typed identities, decimals and RFC 3339 dates; loading a saved query, a claim or a
  recipe back into the forms (`analysis::load`).
- Re-checking that a review still matches before signing (`review.hash()` for serving, remote and Organ roots;
  the Person-key preview against the imported key); parsing pasted documents to decide which buttons show
  (`contacts::Document::parse`, `identity::roots::Proof::parse`).
- The claim-check cache (`claims::Document::id`, `Query::id`, `nucleus::json::encoded_len`, 8 entries, 8 MiB),
  snapshot expiry against the clock, paging pretty-printed JSON by 4,096 characters, naming path identities from
  the profile list, the one-second progress polling.
- In the backend only: path traversal (`contact_path_evaluation`), evidence loading, weighting and grouping
  (`evaluate_trust_query`, synchronous inside the action, refused when facts change meanwhile), signatures and
  authenticity, permission and audience checks, the remote worker and its network work, claim support,
  recipe summaries (the Cell's runtime re-runs enabled recipes at their refresh interval), custody forwarding.

**What the new Program's adapter answers:** nothing. No Board query covers any of it
(`crates/interface/src/adapter/boards.rs:64-66`); `TrustAnalysis`, `Identity`, `Vocabulary`/`InspectMeasurement` and
`TransferReceipt` are not in `adapter/actions.rs`'s allowlist (refused at `adapter/mod.rs:603-605`); and the
adapter's receipts (`MutationOk { record_rev, warnings, created }`) carry no `data`, so even an allowed action
could not return a review, an analysis or a list. Only `Request::Delete` → `Action::DeleteRecord`
(`adapter/mod.rs:568-575`) would stop a serving approval, if Content knew the approval Record's id.

## Backend contracts (I)

**What it reads**

| Data | Where it comes from today | Fields used | When |
| --- | --- | --- | --- |
| The book | not the Cell: `engine::instinct::records()` (`engine/src/instinct.rs:184`) called in the interface process at `instinct.rs:172` (the reader), `practice.rs:268` (lesson titles and texts) and `import_ui.rs:407`; it loads `lince_practice::content::publication()` (`practice/src/content.rs`) and projects each document with `lingua::ensure_uids`, `parse`, `project` | `BundledRecord`: `slug`, `head`, `body`, `projection.uid` (assertions and quantity only for the import) | once per run (a `OnceLock`) |
| The practice declaration | `lince_practice::handbook::pages()` (`instinct.rs:181`, `:213`; `reader.rs:333`, `:391`; `practice.rs:1950`, `:1986`), `handbook::foundations()` (`reader.rs:374`; `practice.rs:1310`, `:1836`), `practice::lessons()` and `handbook::reading()` (`practice.rs:442–444`), `content::start()` (`practice.rs:441`) | `Page { slug, chapter, reference }`, foundations by subject, `Lesson { subject, prerequisites, steps[{ slug, subject, operation }] }`, starts | once per run |
| Learning progress | the file "instinct-progress.json" beside the workspace file, read at `practice.rs:480` | `LearningProgress` (step or subject slug → `Visited` / `Practiced` / `Skipped` / `Unavailable`) | when a lesson starts |
| The habit task | `transport::ClientMessage::Subscribe { id: "habit-task-{entity}", protein }` (`habit_ui.rs:657`), `protein::Protein { source: Record, filter: [UidEq(record)], fields: ["uid","quantity"], limit: 1 }` (`habit_ui.rs:645–653`); answers `ServerMessage::Snapshot` and `ServerMessage::Update` (whole row sets); `ClientMessage::Unsubscribe` when the reader is gone (`habit_ui.rs:694`) | `rows[0]["quantity"]` (text or number, read with `DecimalValue::parse_inferred`) | subscribed once per helper; every update |
| The habit preview | the answer `ServerMessage::ActionOk { data }` to `PreviewKarmaHabit` | `karma_habits::Preview`: `fingerprint`, `input.timezone`, `first_local`, `first_at_ms`, `objects[{ kind, uid, name, slug, exists }]`, `imported`, `current_quantity`, `conflicts` (not `frequency`); after import `Imported { tutorial, objects, quantity_at_import }` and `ActionOk.created` | per request |
| The import preview | the answer to `PreviewInstinct` | `instinct_import::Preview`: `fingerprint`, `created`, `reused`, `conflicts`, `records[]` (`head`, `slug`, `body`, `projection.uid`, `projection.assertions[{ predicate, identity, object.title, quantity, unit }]`, `projection.quantity` as `[amount, unit]`), `vocabulary`, `concepts` (name → UID); not `states`. The import's answer: `created`, `reused` (no `fingerprint`) | per request |
| Practice samples | direct reads of the in-process sample engines: `store::records::get` (`lessons.rs:312`, `disk.rs:164`), `store::concepts::{resolve, list_all, add_name}` and raw SQL on `concept_name` (`lessons.rs:377`, `:463`, `:483–492`, `:502`), `store::assertions::subjects_pointing_to` (`lessons.rs:379`), `protein::execute_for` (`practice.rs:679`, `lessons.rs:468`: uid, slug, head, body, quantity, unit, assertions, start_date, due_date, estimate_min, work_logs, last 5 facts), `store::organs::local`, `store::records::get_extension("lince.file_sync")` (`disk.rs:141–145`), `store::contact_share::picked` (`community.rs:320`), `store::transfers::{get, invitations_for_transfer}` (`commitments.rs:76–104`), `store::recurrence::all`, `store::karma::frequencies::list_handles` (`cleanup.rs:155`, `:175`) | as listed | per step; the disk worker every 250 ms |

**What it writes and the actions it sends**

| Request | Sent at | Backend | Notes |
| --- | --- | --- | --- |
| `engine::actions::Action::PreviewInstinct` | built `import_ui.rs:107`, sent as `ClientMessage::Act { id: "instinct-import-request_…", action }` at `import_ui.rs:125` | `actions/dispatch/vocabulary.rs:167` → `Engine::preview_instinct` (`instinct_import.rs:300`): a write transaction rolled back | local owner only (actor `None`) and `record:create`; classified reading |
| `Action::ImportInstinct { fingerprint }` | `import_ui.rs:115`, sent at `:125` | `vocabulary.rs:172` → `Engine::import_instinct` (`instinct_import.rs:308`): one transaction (lingua "Lince Instinct", concepts, `lingua_concept`, `concept_source`, terms, sync ops, Records via `store::records::create_with_uid_on`, assertions, unit, quantity Facts), then `publish_committed_fact`, `notify_query_changed` | `record:create`; the engine re-reads the handbook files itself (`instinct_import.rs:92`) |
| `Action::PreviewKarmaHabit { input: engine::karma_habits::Input { time, timezone, gap, fold } }` | `habit_ui.rs:288`, sent as `ClientMessage::Act { id: "habit-ui…" }` at `habit_ui.rs:234` | `actions/dispatch/karma/habits.rs:17` → `Engine::preview_karma_habit` (`file_sync/lingua/habits.rs:355`) | `frequency:read` (and `record:read`); classified reading |
| `Action::ImportKarmaHabit { input, expected_preview, request_id: "habit-import…" }` | `habit_ui.rs:303` | `karma/habits.rs:26` → `Engine::import_karma_habit` (`habits.rs:375`): tables `karma_habit_import`, `karma_habit_object`, `karma_habit_request` (idempotent by request), then it acts `CreateRecordDraft`, applies the lingua Frequency and Rule, `SaveKarmaRule` (naming), `ActivateKarmaFrequency` | `record:create`, plus `record:update`, `frequency:create`, `frequency:update`, `karma:update` |
| `Action::SetQuantityExact { target, amount: "0" }` | `habit_ui.rs:321` | the ordinary quantity action | `record:update` |
| Answers | `ServerMessage::ActionOk { id, data, created }`, `ServerMessage::Error { id, message }`, matched by id (`habit_ui.rs:523–613`, `import_ui.rs:361–454`) | | one request per helper at a time |
| Practice actions, not through the transport | `Engine::act` on in-process sample engines: `CreateRecordDraft` (`practice.rs:668`, `lessons.rs:317`, `community.rs:282`, `:431`), `CreateRecord` (`community.rs:462`, `commitments.rs:26`, `:50`, `disk.rs:82`), `SetUnit` (`lessons.rs:325`), `SetQuantityExact` (`lessons.rs:336`), `ChangeRecord` with `record_change::Mutation::{Work, Timer}` (`lessons.rs:350`, `:364`; `work.rs:212`), `CreateThread`, `CreateMessage` (`lessons.rs:389`, `:400`), `CreateConcept` (`lessons.rs:507`), `AssertRecord`, `SetIdentity` (`lessons.rs:431–453`; `work.rs:192`), `SaveProtein` (`disk.rs:95`), `EditRecordText` (`community.rs:539`), `SetSyncPolicy` (`community.rs:298`, `:325`, `:329`), `SetContactShare` (`:310`), `Social { request }` (`:364–376`), `CreateRole`, `GrantPermission`, `CreateUser`, `GrantVisibility` (`:389–447`), `AcceptTransferInvitation`, `SetTransferAgreementLevel`, `SaveKarmaRule` and a `create-transfer-draft` action (`commitments.rs:68–132`), `SetCellConfig { namespace: "lince.karma-runtime", running: false }`, `SetFileSyncEnabled`, `SetRecurrencePaused`, `PauseKarmaFrequency` (`cleanup.rs:118–183`); engine calls `start_effect_worker` (`automation.rs:47`), `start_conversation`, `send_message`, `prepare_outgoing_mail`, `ops_after`, `start_loopback_peer`, `create_organ_identity`, `renew_local_roster`, signer and key setters, `initialize_blob_sync`, `stop_blob_copy`, `attach_social_network`, `social_publish_once` (`community.rs`, `commitments.rs`); and `record_binding::submit` with `Mutation::Quantity { value: "-2" }` (`automation.rs:339`) | the sample engines | the components a lesson drives send their own actions through their own controls |

**Subscriptions and re-reading.** The book and declaration are read once per run and never again. The habit helper
subscribes once (whole row sets) and its `habit_ui::tick` runs every frame while any reader has a helper state, capturing
fields and scanning every Cell message; an `Unsubscribe` is retried every frame until sent. `import_ui::receive` scans
every frame while a request is out, and a 30 s timer wakes the loop for the time-out. While a lesson runs,
`practice::update` runs every frame (setup channels polled, `prepare` of every lesson family, transition events), the
input check every frame, the highlight is re-placed every frame, Command runs are refreshed every 250 ms, the disk worker
ticks every 250 ms, and the stop at Close polls the sound shutdown every 10 ms.

**Computed in the interface today, and in the backend.** In the interface: the handbook projection (lingua parsing, UID
minting, selection, ordering), the book (pages, "Reference", chapter titles), the filter, every preview's formatting, the
habit's timezone check, whether "Import" and "Completed" are enabled and whether a preview is out of date, the lesson
runner (`lince_practice::practice::Runner`), progress aggregation and its file, and every sample fixture. In the backend:
the import's comparison, fingerprint and atomic write; the habit's first occurrence (installed timezone rules), Frequency
compilation, conflicts, idempotency and import steps; the quantity write.

**File-system and process access that must move to the backend or the Program.**

| Access | Today | On the new core |
| --- | --- | --- |
| The handbook files, and its library catalogue and cache under `$XDG_CONFIG_HOME/lince` (else `~/.config/lince`) unless a root is set | the interface process (`content.rs`) and the Cell (`instinct_import.rs:92`) | the Program, on a worker (P-51 already sets the source and library root); the Cell's import must read the same source |
| "instinct-progress.json" beside the workspace file | read `practice.rs:480`, written (temporary file, then rename) `practice.rs:1561–1566` | the Program's lesson worker (already: `interface/src/lesson.rs`, `PROGRESS_FILE`) |
| Sample Cells: "instinct-practice/{id}/" with "cell.db", "commands/", "fiote/", "network.key", "root.key", "sealing.json", Person keys, "retained.json"; deleted with `remove_dir_all` | `practice.rs:590–718`, `practice_cells/persistence.rs:59–336`, `community.rs:181–503` | Program-owned Cells |
| Lesson files: "practice-project/…", "record-files/…", "recordings/instinct-demo.wav", "simulation-runs/", "blobs/", "blob-sample.txt" | `local.rs:76–100`, `disk.rs:63`, `:100`, `media_practice.rs:95–105`, `community.rs:473–477` | file grants limited to the practice folder |
| Processes and network: an effect worker running the shell Command `printf '7\n'`, loopback peers, blob-sync workers, a Fiote host, the file-sync worker, sound playback | `automation.rs:47`, `community.rs:551–574`, `:480–481`, `practice.rs:683`, `disk.rs:135–182` | the backend's command host and network, under the Program's control |

**What the Program's adapter already answers** (`crates/interface/src/adapter/*.rs`). The habit task's quantity: Content's
`Request::Subscribe` with that Protein becomes a revisioned `ClientMessage::Watch` (`adapter/mod.rs:486–511`), answered
with field patches. "Cleaning Room completed": a `Request::Mutate` of `fields::QUANTITY` becomes a journaled
`record_change::Mutation::Quantity` (`adapter/mod.rs:243–262`, `:543`), which can replace `SetQuantityExact`. Nothing
else: `PreviewInstinct`, `ImportInstinct`, `PreviewKarmaHabit` and `ImportKarmaHabit` are not on the allowlist
(`adapter/actions.rs:32–40` maps only "create-record" and "sand-package"; anything else gets "this action is not one the
Program knows", `adapter/mod.rs:607`); the book is not rows; progress is not rows; there are no sample Cells. Outside the
adapter, the Program already loads the handbook for lessons (`interface/src/lesson.rs:129`: page titles and texts by slug,
pages with their references, lessons, starts; no chapters, UIDs, "Reference" entries or load error), reads and writes the
progress file, and creates, keeps and discards the "Instinct practice" workspace; it performs no operation yet ("This
sample action is not on the new core yet. Skip records it as unavailable; Close is always available.", `lesson.rs:54`).

---

## Status (round 4, 28 November: the port to completion; TR and I moved to `crates/trust` and `crates/instinct`)

What the protocol tests check (the stage double; the real Stage where noted), what is built but not yet
checked, and what is not built. The last column names lines that belong to the shell, the Program, the
backend or another component's crate (`DECISIONS.md` LF-4); they are listed so nothing is lost, and checked where
their owner builds them.

| Component | Checked by tests | Built, not yet checked | Not built (remaining) | Shell, Program, backend or another component |
| --- | --- | --- | --- | --- |
| TC | TC3, TC4 (both cursors; the fixed one's dial turned by the Stage, LF-29, also through the real Stage), TC5, TC6, TC8, TC10, TC11, TC13–TC15 changed (a tick re-runs only the countdowns with either cursor; the dial and its labels are told to the Stage once; on the real Stage a frozen second composes nothing and a changed one composes once), TC18, TC21–TC22, TC29 changed, TC32 (a running band stays drawn while the hand moves: round 1's defect), TC33 changed, TC34, TC35, TC39–TC40 and TC43 (floating cards: who, what they say, their points and strings; also placed and pressed through the real Stage), TC41 changed (nothing sent or encoded for a card as seconds pass; only what goes with the cursor is told again, at the seam's steps), TC44 changed and TC45 (hover cards on both faces; no floating cards on a straight face), TC46, TC47–TC49, TC51, TC54 changed, TC56 changed, TC57–TC58 (also through the real Stage, and on a turned dial), TC63 changed (the peek), TC65 changed, TC66, TC67 (the tint), TC71, TC72, TC73, TC76 changed, TC81, TC91, TC94 | TC2 (no unwind animation, LF-9), TC7, TC9, TC12, TC16, TC17, TC19, TC28, TC30, TC31, TC36, TC38 (queued work drawn with the seam; unit-tested only), TC42 (a card dragged aside: the Stage's move and the side it keeps, stage DS-93), TC50, TC52, TC53, TC55, TC59, TC64, TC68–TC70, TC74, TC75 changed, TC77–TC80, TC86, TC92, TC96, TC97 | TC37 (animations, LF-9; cards jump until the Stage honours `slide`), TC82–TC85, TC87 (cues: the core's audio, LF-9), TC106 (band drag: the owner's decision) | TC20–TC27 (what the backend's Schedule computes), TC60–TC62 (the listening Protein Area), TC88–TC90 (the source editor: a Protein Castle), TC93 (theme tokens: the customisation panel), TC95, TC98–TC102 (store entry, restore, component API, custom Castles, credits: the Program), TC103 (the Laboratory), TC104 (3D: the Stage), TC105 (the tutorial) |
| WT | WT1, WT4, WT5 changed, WT6, WT7, WT8, WT9 | WT2, WT10–WT21 (bound to a Record: the adapter answers the `work log` query and the Timer and WorkLog actions since a79f0bf0), WT23 changed, WT24 | WT22 (undo in the Start and End fields: Content's fields) | WT3 (the Record view hosts `Life::work_timer_row`, LF-14), WT25–WT26 (the tutorial) |
| TL | TL1–TL6: the Stage's tooltip timer (`TOOLTIP_NS`, lince-workspace TT12–TT13, `dialogs.rs`) | — | — | TL1–TL6 the Stage; TL7 the Laboratory; TL8–TL9 absent from the product (LF-5) |
| K | as round 3 (the rule table, the Simulation, the readings), run before round 4's changes | **Round 4, written and compiled, never run:** K3, K8 changed (the execution line, a live row); K12–K13 (the info marks); K33, K36–K44 (suggestions and shared fields; `tests/karma_panels.rs`); K45–K50 (a hint names its tokens with one question and reads only calls; the keyboard's way; `tests/karma.rs` rewritten for it); K68–K69 changed (History on each row); K70–K85 (scheduled changes); K98–K107 (commands); K108–K116 (Ailuros device access); K117–K131 (the firmware setup: every step a question to the Program); K132–K133 changed ("open-rule", "open-rule-draft"); K135 (the new rule, open edits and the schedule editor saved); K138 (the operations "save a rule", "pause a rule" reported) | K9–K11 (connection notes: the adapter's refusals show as they come); K78 beyond 24 templates per section; K125's general credits (the Program's credits panel); K134, K139–K141 (practice Cells, the tutorial's steps, the Laboratory: the Program) | the store entry, saved scene, recovery, tutorial and Laboratory lines (the Program); the Simulation Castle that answers K95 and opens for K96; the folder chooser, the editor and the Video Castle that answer K120 and K131's events (not Life's) |
| F | — | **Round 4, written and compiled, never run** (`tests/frequency.rs`): F2–F11, F14–F23, F24 changed (one list), F26–F47, F48–F55 changed (a deletion shown at once; a draft closes when its receipt accepts it; plain refusals), F56 (the filter and the draft saved), F59 changed (the operation "save a frequency" and the event "frequency-saved"), F61, F62 changed | F12–F13 (pausing while hidden and resuming after a lost connection are the core's), F52 changed (the question shows above the list, LF-42), F57 changed (a bad saved filter or draft comes back as a new castle's), F58 (compositions: the Program), F60 (the Laboratory) | the store entry ("Frequency Castle", 940 × 700, `life.frequency`), saved scene and tutorial lines (the Program) |
| TR | — | — | TR1–TR143 | the store entry, saved scene and the castles that open it (the Program) |
| I | — | — | I1–I62 | I63–I104: the Program's lesson engine acting through each component (lince-workspace TU1–TU40) |
