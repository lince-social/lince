# Decisions taken while building `lince-av`

Media on the new interface core: moving pictures and sound for native content. What media does
for the user comes from the product (`01` §7.5, the old modules read for behaviour only); how
it is built follows the design (`05l` §2, §3, §11; `02d` §8.2 "Media and embedded content";
`04c` C7 point 3; `02f` §13–14; `05n` §1–2). Every place where the code fills a gap the design
leaves, departs from it or chooses between readings is listed here. **gap**: the design does
not cover it; **deviation**: done differently; **interim**: stands in until another
workstream's part lands; **reading**: a choice between possible readings.

## The crate

- **MD-1 — The crate is `crates/av`, package `lince-av`** (gap: `05x` names no media crate).
  `lince-media` is the backend's (desktop capture and peer media, `crates/media`), which stays
  the source side of calls. This crate holds the producers of frames and sound for native
  content and depends on `lince-wire` only among the workspace's crates: no engine, no GPU
  binding, no async runtime. `lince-stage` appears only as a test dependency.

## The exchange

- **MD-2 — The exchange lives here until the Stage's side lands** (interim). `src/exchange.rs`
  is written as `lince_wire::media` will be (it uses only the wire crate's `Wake` and `Ns`, the
  standard library and `rtrb`), and moves to `crates/wire/src/media.rs` unchanged with slice 2:
  editing the contract crate rebuilds every workstream, so it goes there once, when it is
  stable. `ShellRequest::Stream { slot, source }` carries the consumer's end to the Stage.
- **MD-3 — The media clock is one atomic word, at rate 1** (gap: the design says "the audio
  clock" and names no representation). Playing, the word holds `media − monotonic`; paused,
  the position. Any thread may store it and every reader is one load, so the Stage reads it at
  the latch without a lock, a retry or a second word to tear. The audio callback stores it for
  the voice it plays with every buffer (which also absorbs the device's drift); a source with
  no sound stores it once from the monotonic clock. A playback speed would need a rate beside
  the offset and a way to read both together; the product has none, so it is left out.
- **MD-4 — A frame's memory holds the whole picture; its damage names what changed** (gap).
  The latch may pass frames over, so a frame cannot rely on what the frame before left in the
  texture. The producer therefore fills every memory completely and says which rectangle
  differs from the frame published before; the consumer copies and redraws only that. When
  frames are passed over, their damage is carried into the frame that is taken
  (`StreamSource::latch`), and a frame latched but never copied hands its damage on
  (`carry_damage`). The first frame after a seek or a new layout carries the whole picture
  whatever its producer says.
- **MD-5 — Three memories per stream, the consumer's, moving by ownership** (reading of `02f`
  §14.3 "the decoder and three frames"). One is being filled, one is queued, one is read by the
  frame in flight; a producer with none at home sleeps, which is the whole of the back-pressure.
  The consumer makes the memory (mapped upload memory on a GPU host, so the pipe is read
  straight into what the copy command reads; plain memory on the null host), and a memory is a
  `Box<dyn FrameMemory>` that moves through the rings, so exactly one thread can touch it at a
  time and neither crate needs `unsafe` for it. A memory that no longer serves the layout
  (too small, or more than twice too large) returns to the consumer to be released.
- **MD-6 — Seeks and layouts are generations, not messages** (gap). The producer bumps an
  epoch word at a seek and a generation inside the layout word at a new size; frames carry
  both, and the consumer drops what is older when it next looks. Nothing has to be acknowledged
  and no ring has to be drained in step.
