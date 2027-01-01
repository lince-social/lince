# Xeno thread refinements

This is the pending native Lince work. The [interactive preview](../facade/xeno-preview.html) and [side-by-side comparison](../facade/xeno-layouts.html) run locally. Use the example selector to change participants. Click Lynx to switch poses. Routing, account setup and messages are simulated in memory.

## Shared controls and sidebar

- [ ] Audit line icons across Lince in `crates/controls/src/icon_art.rs` and the shared drawing helpers. At a 24-unit view box the current plus and minus use 2.4-wide strokes and extra filled circles, search uses 2 and the chevrons use 1.8. Match the apparent weight of the small search and chevron icons at their rendered sizes. The preview uses 1.45 units at 16 px, about one physical pixel at 1×.
- [ ] Use the theme's muted foreground for idle utility icons, with distinct hover, pressed, focus and disabled states. Preserve semantic colors, keyboard focus and generous hit areas. Check filled assets and icons drawn without SVG separately.
- [ ] In `crates/fiote-castle/src/session/sidebar.rs` and configuration search rows, remove visible search placeholders. Keep the search glyph, accessible name and conditional clear button inside the field. Place grouping and add buttons beside it with a small gap, matching heights, no border and a subtle control fill. Preserve each page's action and permissions.
- [ ] Restyle Group by with a subdued surface, thin clear-all icon at the upper right and accessible label “Clear grouping”. Leave a gap below the heading. Center each row vertically, keep the grip and label on the left, align actions at the right and separate selected levels from available ones.
- [ ] Retain drag and keyboard reordering, per-level removal, clear, disabled states, persistence, three unique levels at most and no Organ inside Actor. Keep hover on the whole thread row and keep row and check tooltips off.

## Thread header and participants

- [ ] Share the header between drafts and existing threads in `session/new_thread.rs`, `session/conversation.rs` and `session/participants.rs`. Remove the person/count button and the duplicate Fiote and directory subtitle. Keep the title and thread actions.
- [ ] Immediately left of the title, overlap up to three real Actor portraits. Use the profile fallback when a photo is absent, a +N badge for additional people and an add affordance when empty. Hover or keyboard focus shows all names, including overflow. Clicking the stack toggles the right panel. Announce its expanded state and restore focus on close.
- [ ] In the panel, show a blank search field, text-only Automatic toggle, current participants, then available Actors grouped by Organ. Keep both lists searchable by Actor and Organ. Exclude duplicates and the sender. Names and portraits open profiles. Add and remove stay on the right.
- [ ] Explain Automatic on hover and focus with “Lince chooses which Fiote replies. Set this in Configuration → Threads.” Preserve the hierarchy and local-model choices in `session/settings/threads.rs`. Show the resolved Actor when known. Never use Automatic as an Actor identity for writes.
- [ ] Use slightly raised, borderless participant cards and borderless Always / When mentioned selectors for Fiotes. Preserve reply modes, access checks and unavailable-Actor handling. Keep draft edits local until first send. Limit live edits to the open thread.

## Composer and empty thread

- [ ] In `crates/boards/src/threads/composer.rs` and the draft composer, start with one empty line and no placeholder. Put attachment and send controls inside the right edge, in that order, without outlines or accent fill. Only grow for wrapping or explicit line breaks. Preserve mentions, links, file chips, stop, private messaging, drafts, IME, Enter and Shift+Enter.
- [ ] Use the actual Lynx rig from `crates/components/src/lynx/` in an empty thread. Hold a seated or lying pose with a sideways gaze. The preview uses the White mesh from `lynx_facets.blend` at frames 375 and 261 with a head turn. Avoid walking or spawning a floating companion. Remove the empty state when history appears.
- [ ] Remove provider setup instructions from idle drafts and empty conversations. At send, check only Fiotes due to reply, including explicit mentions and resolved Automatic routing. If a provider is missing, identify the affected Fiote and offer targeted setup. Retain text, files, links and choices. Dismiss or fix and explicitly retry once. Avoid duplicate threads, messages or provider calls. People-only sends must work without a provider.

## Per-Fiote controls

- [ ] In `session/status_bar.rs`, keep common thread controls in fixed order at the left above the input. Only render the right-aligned AI controls when a Fiote participates. Drop them immediately after the last Fiote leaves. Keep customization under Configuration → Threads.
- [ ] Use a portrait/name selector to choose which participating Fiote to inspect. Support changing its model, effort, working directory and branch in place. Scope overrides by thread and Fiote, including draft promotion. Respect provider offerings, local and remote permissions, account identity and persisted defaults. Switching targets must never change who replies.
- [ ] Bind context percentage, hover breakdown, 60% modal, plan and speed to that Fiote's actual reports. Respect hidden fields and missing reports. Keep important controls reachable from the selector on narrow screens. If the target leaves, select a remaining Fiote and clear stale context and provider errors.

## Acceptance checks

- [ ] Exercise drafts and live threads with zero, one, two and more than three participants, humans only, mixed Organs, Automatic, mention-only routing, absent providers and permission restrictions. Verify that changing one Fiote leaves other Fiotes and other threads untouched.
- [ ] Cover the interactions in existing native session and composer tests. Update interface cases and captures for controls that moved or disappeared. Check long localized names, keyboard navigation, scroll position, narrow panels, theme contrast, high DPI and reduced motion. Use scratch HOME and XDG directories.
- [ ] Compare the native result with both previews. Remove this checklist after native implementation and verification.
