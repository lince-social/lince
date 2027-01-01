# Xeno implementation checklist

Use [the browser prototype](../facade/xeno-demo.html) to review placement and navigation before changing Rust. All boxes below are native work. The prototype runs in memory, includes sample identities, threads and evidence, and resets on reload. Pairing, transfer history, privileges, providers, voice and discovery in the browser do not contact a Cell or grant authority.

Open the HTML directly. Send a first message, open a portrait and return to the same conversation. In the cog menu, try **Scan nearby**, save an Organ, and message one of its actors to see a second Organ under **Group by**. Click **Lince** to add a local Fiote or user.

The [browser checks](../facade/xeno-smoke.cjs) use Node, Playwright Core and Chromium. With `playwright-core` on the Node module path, run `CHROMIUM="$(command -v chromium)" node facade/xeno-smoke.cjs` from the repository root. The script isolates the browser's HOME and XDG directories.

## 1. Establish the two views

- [ ] Turn the Fiote castle into **Xeno**. Update the entry, title, icon, placement menu, descriptions, search terms, translations and open actions in `crates/interface/src/{fiote,store}.rs`, `crates/fiote-castle/src/session.rs` and `crates/i18n`. Keep the word Fiote for the actor type, the companion and its services.
- [ ] Keep Threads as the launch view. Replace Settings with an accessible cog. Open Configuration on General with a persistent sidebar, a main panel and a clear return to the same thread or unsent draft. Support compact drawers, back navigation, focus restoration, keyboard shortcuts and deep links from records and messages.
- [ ] Route General → Organ → Actor and the sibling AI, Roles, Threads and Advanced pages in one navigation model. Keep page selection, search, expanded groups, draft edits and scroll positions scoped to the castle and active identity. Drop stale subscriptions and close private overlays when switching identity.
- [ ] Define the contextual plus action in one place. Threads opens a draft, General registers an external Organ and the local Organ opens a Fiote/User chooser. Hide actor creation on every external Organ and check local authority again on submit.

## 2. Share the conversation layout

- [ ] Replace the stacked form in `session/new_thread.rs` with the shell used by `session/conversation.rs`. Render the same header, source Record and Organ, recipients, editable title, call, permissions, thread menu, empty flexible timeline, controls and composer. Keep record-dependent actions disabled or deferred while unsaved.
- [ ] Split the timeline and input mounting points of `crates/boards/src/threads/mod.rs` and the `ThreadView`/`ThreadHandle` bridge in `crates/component-hosts/src/lib.rs` and `crates/interface/src/{boards,fiote}.rs`. Put the status controls **above** the message field in both states. Preserve attachments, mentions, calls, voice, send, stop, streaming, questions, permission requests and error recovery.
- [ ] Represent a draft without a thread UID. Resolve source, automatic routing, multiple recipients, chat-only and no-recipient modes, per-Fiote model, reasoning, speed, folder and access from defaults. Do not allocate a Record, create a session, send typing or add a sidebar row on open, edits, profile visits or dismissal.
- [ ] On the first valid send, recheck source and recipients, create and deliver once via the existing outbox, then attach the live thread in place. Preserve unsent text and attachments across errors and retries. Apply last-used choices only on success. Test double-submit and interrupted creation.
- [ ] In `session/{status_bar,meter,usage,quota,details}.rs` retain directory, branch, model, effort, activity, speed, usage, customisation and access. Render only the context **percentage** at rest. Hover or focus shows used, remaining and limit. Click or Enter opens a centered dialog **60% of Xeno's width and height**, measured against the castle content bounds. Scroll details internally. Support Escape, outside dismissal and focus return.
- [ ] Preserve reported versus estimated tokens, draft bytes, budget overrides and external-agent readings. Detail instructions, skills, startup, tools, calls/results, summaries, provider replay, messages, replies and draft. Handle unknown, tiny and over-budget values without leaking another thread's usage.
- [ ] Route every actor name and portrait (headers, recipients, sidebar, participants, authors, history and mentions) to the same scoped profile. Give recipient selection its own target. Support return without losing the composer.

## 3. Group and find threads

- [ ] Add stable Organ and actor Record IDs and display data to thread rows in `crates/cell-services/src/fiote/threads_view.rs` and the interface adapter. Resolve identities by source and ID. Include inaccessible, removed and unnamed fallbacks.
- [ ] Replace fixed grouping in `session/sidebar.rs` with zero to three ordered, distinct dimensions from Organ, Actor and State. Allow changing and removing each level. Disable Organ at every depth after Actor. Normalize restored settings with the same rule.
- [ ] Use Working, Ready and Checked from the existing state mapping. Group by the primary addressed actor for a single sidebar row per thread, with a fallback for unaddressed conversations. Show all participants on profiles. Keep independent collapse keys per full path, filtered counts, pinned and needs-you ordering, unread, related threads, search, Record/Protein/participant filters and pagination.
- [ ] Test flat, Organ → State, State → Actor, Organ → Actor → State and Organ → State → Actor, blocked Actor → Organ, duplicated names across Organs, state transitions, empty results and pagination during updates.

## 4. Move Organ management into General

- [ ] Reuse `crates/sync/src/organ/{navigation,overview,address,pairing,identity,pages,forms}.rs` and `crates/interface/src/adapter/sync/organ.rs`. Show one pinned local **Lince** on a clean install. Additional saved cards represent external Organs. Persist pin state per identity, sort pinned first and preserve order within groups.
- [ ] Put Nearby last. Start closed when empty, open on discovery, shrink to populated rows and cap at **three card rows** with internal scrolling. Respect manual collapse. Share one sidebar query over both grids by name, UID, key and address. Handle discovery expiry, duplicates and contacts becoming saved.
- [ ] General + supports registration by name/address without pairing and known contact pairing by full code, QR image or camera. Reuse `crates/engine/src/pairing.rs` and existing Cell commands. Review node, owner identity, addresses and fingerprints before trusting. Permit connection by UID and distinguish a standalone public key from a routable pairing code, mailbox invite, device code or private material.
- [ ] Provide the same actions from ellipsis, right-click and keyboard menu. Pin/unpin, copy the shareable public key or complete pairing code, and confirm removal of an external address/contact. Protect the local Organ and remote data. Revalidate expected revisions, handle concurrent edits and offer reload or retry.
- [ ] Open the detail page on card click. Show identity, key, contact label, connection, trust/block, reachability, login grant, current identity, sign in/out, switch and return. Support address updates, verification and roster audit. Put default Role above Fiotes, then Users. Separate inherited and direct grants.
- [ ] Local settings cover first-run identity creation/join, device naming, enrolment, roster, removal, root-key export/detach and recovery, Karma execution, proximity and service health. Keep secrets out of logs and persisted UI state.
- [ ] Contact settings cover incoming/outgoing sync, Protein filter, field limits, refused/hidden Records, recipient inspection, File Sync, conflicts, delivery choice, shared workspaces and conversations. Preserve mailbox invitations, carriers, copies, pickup points, retained deliveries, recovery and manual send/collect.
- [ ] Move discovery and social workflows from `organ/{discovery,answers}.rs` into the relevant Organ and user pages. Preserve server selection, hosting/privacy controls, public profile editing, search, announcements, saved filters, notifications, gossip and query consent, private requests, replies, contact invitations, blocking, moderation and reports. Link conversations to Threads.

## 5. Compose profiles from Record, Actor and type

- [ ] Define the scoped Record → Actor → User or Fiote projection across `crates/records`, `crates/cell-services/src/fiote/{profiles,pictures,assignments}.rs`, sync and the UI adapters. Share stable UID, photo, name, description/instructions, assertions, origin, standing, direct and inherited Roles, effective authority and permitted threads. Honor field visibility before constructing the view.
- [ ] Build distinct creation forms. For a Fiote collect name, picture, prompt, provider/account, model and defaults. For a user collect name, picture, username, password, description and initial Role. Validate uniqueness and credentials. Avoid orphan Records on partial failure.
- [ ] Reuse `session/settings/{fiotes,fiote}.rs` on Fiote profiles. Edit identity, enabled state, inheritance, provider/model, speed, thinking, prompt, context, folder, skills, startup, tools, canvas, assigned work, retry/stop and activation. Preserve last-Fiote, parent and busy deletion guards.
- [ ] User profiles include local credential updates, Organ-granted logins without password fields, standing note, soft delete and restore. External profiles expose only authorized data and local relationships. Do not make a remote identity editable through a local Role.
- [ ] Bind user discovery to public fields and signed snapshots. Show permitted Transfer history with counterparties, dates, quantities, receipts, disputes and settlement. Link to `crates/trust/src/{form,sections,results}.rs` for key comparison, issuer and path policy, evidence provenance, freshness, independent verification and disclosure. Keep private evidence and withheld data separate from public claims.

## 6. Consolidate configuration and enforcement

- [ ] **AI** is one scrolling page with Providers, MCP and Voice sections. Reuse `session/settings/{providers,mcp}.rs`, `session/{agent,voice}.rs` and voice submodules. Preserve sign-in, custom endpoints, provider checks, model catalog, defaults, external programs, scoped agent pairing, private configuration export, activity, revocation, device tests, dictation, model downloads, wake reference and spoken replies.
- [ ] **Roles** absorbs `crates/sync/src/access.rs`. Preserve create, rename and guarded delete, permission catalog, read selectors, operation grants, editable properties, assertion rules, Protein selection, JSON policy validation, assignments and effective authority preview by Record. Keep standing and credential operations on profiles.
- [ ] Implement optional Organ defaults plus direct actor Roles in the authority service. Compute effective grants for current and future actors, explain their sources, invalidate on changes or revocation, enforce inactive/blocked status, protect owner access and prevent privilege escalation. Test policy changes against actual reads and writes, independent of UI gating.
- [ ] **Threads** retains include defaults, automatic routing, model reuse, typing visibility, status toggles and local usage history. Keep existing conversations intact when changing defaults.
- [ ] **Advanced** includes permission review/revoke, external connections, diagnostics, installed programs, appearance, credits and stop-all. Preserve support for outstanding tool and voice approvals.

## 7. Retire the old entrances after parity

- [ ] Redirect Store, workspace examples, launch commands, links, automation, Geist routes, help and tests to Xeno sections. Remove the standalone Organ and Access Control entries, `sync.organs` and `sync.access` mounts and obsolete navigation in `crates/interface/src/{sync,store}.rs` and `crates/sync/src`. Retain needed services, shared controls, the Organ component, Sync, Transfer and Trust functionality.
- [ ] Verify keyboard and pointer parity, focus, localization, contrast, reduced motion, compact and large castles. Test new and existing identities, missing providers, failed connections, offline edits, reauthentication, denied operations and concurrent changes.
- [ ] Run targeted native tests in the Nix environment and use manual GitHub Actions debug builds for heavy suites. Keep build and test output under `target/`, use isolated HOME/XDG for captures and wait for all CI tests started. Review screenshots against the prototype before removing the old entry points.
