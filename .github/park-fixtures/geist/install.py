"""Prepare an instrumented test build in a disposable Actions checkout only."""
import hashlib
import os
from pathlib import Path

if os.environ.get("GITHUB_ACTIONS") != "true" or Path(os.environ["GITHUB_WORKSPACE"]).resolve() != Path.cwd():
    raise SystemExit("This setup only runs inside the Actions checkout")

fixtures = Path(__file__).resolve().parent
ui = Path("crates/interface/src")
stage = Path("crates/stage/src/stage")
runtime = Path("crates/laboratory/src/geist/runtime")
media = ui / "geist/media"
driver = ui / "driver"
view = driver / "geist/view"


def replace(path, old, new, n=1):
    text = path.read_text()
    if text.count(old) != n:
        raise SystemExit(f"{path} no longer matches the instrumentation site {old!r}")
    path.write_text(text.replace(old, new))


def append(path, body):
    path.write_text(path.read_text() + "\n" + body + "\n")


def instrument(module, *files):
    # The Rust cache snapshots tracked sources. Include new file hashes there too.
    data = b"\n".join((fixtures / file).read_bytes() for file in files)
    module.mkdir(parents=True, exist_ok=True)
    with (module / "display.rs").open("xb") as target:
        target.write(data)
    append(module.with_suffix(".rs"), f"// {hashlib.sha256(data).hexdigest()}\npub(crate) mod display;")


instrument(driver / "run", "driver.rs", "workflow.rs")
instrument(view, "timeline.rs")
instrument(media, "media.rs")
replace(ui / "geist/events.rs", "                        let value = emitter.deliver(&engine,event).await", """
                        let pulse = crate::driver::run::display::pulse_before(&event);
                        let value = emitter.deliver(&engine,event).await""")
replace(ui / "geist/events.rs", "                        if !value.as_array().is_some_and(Vec::is_empty) {", """
                        crate::driver::run::display::pulse_after(pulse,&value);
                        if !value.as_array().is_some_and(Vec::is_empty) {""")
append(driver / "geist.rs", "pub(crate) use view::display;")
(view / "display").mkdir()
for part in ("live", "playback"):
    body = (fixtures / f"{part}.rs").read_bytes()
    (view / "display" / f"{part}.rs").write_bytes(body)
    append(view.with_suffix(".rs"), f"// {part} {hashlib.sha256(body).hexdigest()}")
performance = runtime.parent / "learning/performance"
append(performance / "shared.rs", (fixtures / "hinge.rs").read_text())
append(performance.with_suffix(".rs"), "pub use shared::VisibleHinges;")

replace(driver / "suite.rs", "    let picture = o.host == DriveHost::Headless && !native;", """
    if experiment && case.name.starts_with("ws110_geist_") {
        crate::driver::run::display::ENABLED.store(true,std::sync::atomic::Ordering::Release);
    }
    let picture = o.host == DriveHost::Headless && !native;""")
replace(driver / "suite.rs", '            record["drive"]["ws110_host"] = json!', """
            record["drive"]["process_memory"] = crate::driver::run::display::process_memory();
            record["drive"]["ws110_host"] = json!""")
replace(driver / "run.rs", "            Step::Place(name) => self.place(name),", """
            Step::Place(name) if name.starts_with("display/") => self.display(name),
            Step::Place(name) => self.place(name),""")
# Reuse the driver's own headless RGB crop. Never read pixels from a
# compositor, and never save a full frame as evidence of a legible label.
replace(driver / "run.rs", "        if standing_out >= needed {", """
        if standing_out >= needed {
            if display::ENABLED.load(Ordering::Acquire)
                && self.r.picture
                && std::env::var("GEIST_PRIVATE_CROPS").as_deref()==Ok("headless-synthetic")
                && matches!(std::env::var("GEIST_HOST").as_deref(), Ok("software" | "intel"))
                && std::env::var("LINCE_GEIST_DISPLAY").as_deref()==Ok("requirements")
                && std::env::var_os("LINCE_WS110_PARK").is_none()
                && std::env::var_os("WAYLAND_DISPLAY").is_none()
                && std::env::var_os("DISPLAY").is_none()
            {
                let label: &str = &seen.found.name;
                if !matches!(label, "Add a condition"|"Text contains"|"Kind"|"Record kind"|"Title"
                    |"Done editing"|"General"|"Rules and models"|"Behavior status"|"Filter by Records"
                    |"Selected item"|"Area and group selectors"|"Behavior draft") {
                    return Err("Unexpected label in synthetic UI capture".into());
                }
                static SEQUENCE: std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(0);
                let n=SEQUENCE.fetch_add(1, Ordering::Relaxed);
                let path=self.write_png(&format!("fixture-label-{n}"),x1-x0,y1-y0,&crop)?;
                return Ok(Some(json!({"pixels":standing_out,"background":background,
                    "crop":path,"label":label,"size":[x1-x0,y1-y0]})));
            }""")
replace(ui / "window.rs", "    let stage_wake = stage_ends.wake.clone();", """
    let _ = crate::driver::run::display::WAKES.set((content_ends.wake.clone(),stage_ends.wake.clone()));
    let stage_wake = stage_ends.wake.clone();""")
replace(runtime.with_suffix(".rs"), "#[cfg(test)]\nmod idle;", "pub mod idle;")
append(runtime / "idle.rs", (fixtures / "idle.rs").read_text())

# This instrumented executable is also the Laboratory's child process. The
# normal launcher already forwards LD_LIBRARY_PATH. NixOS also needs the
# interpreter selected in the private runner. Never inherit the full env.
replace(Path("crates/worker/src/launcher.rs"), '            command.env("LD_LIBRARY_PATH", path);', """
            command.env("LD_LIBRARY_PATH", path);
            if std::env::var("LINCE_WS110_PARK").as_deref()==Ok("private-1080") {
                for key in ["NIX_LD","NIX_LD_LIBRARY_PATH"] {
                    if let Some(value)=std::env::var_os(key) { command.env(key,value); }
                }
            }""")

# Keep only the most recent 8192 records. One process carries one display trial.
replace(stage / "mod.rs", "Ring::new(524288)", "Ring::new(8192)", 2)
# Sum concurrent live allocations instead of adding peaks that may never
# coexist. Shared-block slack and driver-owned memory are separate samples.
ledger = Path("crates/stage/src/gpu/ledger.rs")
append(ledger, """
pub static DISPLAY_LIVE: AtomicU64 = AtomicU64::new(0);
pub static DISPLAY_PEAK: AtomicU64 = AtomicU64::new(0);""")
replace(ledger, "        Counted { owner, bytes }", """
        if owner.on_stage_device() {
            let active=DISPLAY_LIVE.fetch_add(bytes,Ordering::Relaxed)+bytes;
            DISPLAY_PEAK.fetch_max(active, Ordering::Relaxed);
        }
        Counted { owner, bytes }""")
replace(ledger, "        LEDGER.bytes[i].fetch_sub(self.bytes, Ordering::Relaxed);", """
        if self.owner.on_stage_device() {
            DISPLAY_LIVE.fetch_sub(self.bytes, Ordering::Relaxed);
        }
        LEDGER.bytes[i].fetch_sub(self.bytes, Ordering::Relaxed);""")
replace(stage / "mod.rs", "            host: self.host.stats(),", """
            host: {
                let mut info = self.host.stats();
                info["display_device"] = serde_json::json!(self.gfx.gpu().map(|gpu|gpu.info()));
                info["display_allocations"] = serde_json::json!(crate::gpu::ledger::snapshot());
                let read = |i:usize| DISPLAY_MEDIA[i].load(std::sync::atomic::Ordering::Relaxed);
                info["display_media"] = serde_json::json!({
                    "peak_upload_bytes":read(0), "peak_queued":read(1),
                    "texture_payload_bytes":read(2), "row_bytes":read(3),
                    "upload_bytes_after_release":self.status.stream_bytes.load(std::sync::atomic::Ordering::Relaxed),
                });
                info
            },""")
replace(Path("crates/stage/src/input/latency.rs"), "pub const TRACES: usize = 262144;",
        "pub const TRACES: usize = 8192;")
append(stage / "mod.rs", """
pub static DISPLAY_SUBMISSIONS: [std::sync::atomic::AtomicU64;8192] =
    [const { std::sync::atomic::AtomicU64::new(0) };8192];
pub static DISPLAY_COUNTS: [std::sync::atomic::AtomicUsize;8192] =
    [const { std::sync::atomic::AtomicUsize::new(0) };8192];
pub static DISPLAY_PRESENTED_TURN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static DISPLAY_REJECTED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static DISPLAY_MEDIA: [std::sync::atomic::AtomicUsize;4] =
    [const { std::sync::atomic::AtomicUsize::new(0) };4];""")
# Only a presented camera submission can release a paused Next step.
# Pointer acknowledgements and overlay-only flips cannot advance playback.
replace(stage / "mod.rs", "            rec.t_presented = ts;", """
            rec.t_presented = ts;
            if o == 0 && serial != 0 && rec.t_flip != 0 && ts >= rec.t_flip && rec.n.passes > 0
                && DISPLAY_SUBMISSIONS[(serial as usize)%8192].load(Ordering::Relaxed) == serial
            {
                DISPLAY_PRESENTED_TURN.fetch_max(rec.covers_turn, Ordering::Release);
            }""")
replace(stage / "media.rs", "        let layout = s.source.poll(&mut |m| unused.push(m));", """
        let layout = s.source.poll(&mut |m| unused.push(m));
        super::DISPLAY_MEDIA[1].fetch_max(s.source.queued(),Ordering::Relaxed);""")
replace(stage / "media.rs", "            s.alive += 1;", """
            s.alive += 1;
            super::DISPLAY_MEDIA[0].fetch_max(
                self.status.stream_bytes.load(Ordering::Relaxed) as usize,Ordering::Relaxed);
            super::DISPLAY_MEDIA[2].fetch_max(layout.bytes(),Ordering::Relaxed);
            super::DISPLAY_MEDIA[3].fetch_max(layout.row_bytes(),Ordering::Relaxed);""")
append(stage / "spatial/scale.rs", "pub const DISPLAY_LIMIT: usize = CAP[2] as usize;")
append(stage / "spatial.rs", "pub use scale::DISPLAY_LIMIT;")
replace(stage / "spatial/scale.rs", "            self.counters.requests_ignored += 1;", """
            if view.instances.len() > DISPLAY_LIMIT {
                crate::stage::DISPLAY_REJECTED.store(view.instances.len(),std::sync::atomic::Ordering::Release);
            }
            self.counters.requests_ignored += 1;""")
replace(stage / "spatial/scale.rs", "                e.submitted = Some(e.target.clone());", """
                if e.target.size == [720,384] {
                    crate::stage::DISPLAY_COUNTS[(serial as usize)%8192]
                        .store(e.target.instances.len(),std::sync::atomic::Ordering::Relaxed);
                    crate::stage::DISPLAY_SUBMISSIONS[(serial as usize)%8192]
                        .store(serial,std::sync::atomic::Ordering::Relaxed);
                }
                e.submitted = Some(e.target.clone());""")
replace(ui / "window/measure/press.rs", "f.covers_input,f.t_gpu_done]", """f.covers_input,f.t_gpu_done,
                f.covers_turn,f.gpu_total_ns,f.gpu_throttled,
                lince_stage::stage::DISPLAY_SUBMISSIONS[(f.serial as usize)%8192]
                    .load(std::sync::atomic::Ordering::Relaxed)==f.serial,
                lince_stage::stage::DISPLAY_COUNTS[(f.serial as usize)%8192]
                    .load(std::sync::atomic::Ordering::Relaxed)]""")
append(Path("crates/content/src/lib.rs"), """
pub static DISPLAY_TURN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);""")
replace(Path("crates/content/src/content.rs"), "        self.turn += 1;", """
        self.turn += 1;
        crate::DISPLAY_TURN.store(self.turn,std::sync::atomic::Ordering::Relaxed);""")
replace(driver / "geist.rs", "                        w.set(header, Arc::from(headline));", """
                        if headline.starts_with("Kept ") && !headline.contains("unchanged") {
                            crate::driver::run::display::ADOPTION.store(
                                lince_content::DISPLAY_TURN.load(std::sync::atomic::Ordering::Relaxed),
                                std::sync::atomic::Ordering::Release);
                        }
                        w.set(header, Arc::from(headline));""")
replace(view.with_suffix(".rs"), "(!timeline.frames.is_empty()).then(|| Arc::new(timeline))",
        "(!timeline.frames.is_empty()).then(|| Arc::new(display::expand(timeline,capture)))")
replace(view.with_suffix(".rs"), "            let layer = w.scale_layer(body, SIZE);", """
            let layer = w.scale_layer(body, SIZE);
            display::attach(w,layer,position,alternate,timeline.clone());""")
replace(view.with_suffix(".rs"), "                w.update_scale_view(layer, Arc::clone(view));", """
                let picture = display::picture(w, Arc::clone(view));
                w.update_scale_view(layer, picture);""")
replace(view.with_suffix(".rs"), "                    text.frames[i].caption.clone()",
        "                    display::caption(w,text.frames[i].caption.clone())")
replace(view.with_suffix(".rs"), "                    w.set(position, (before + delta).clamp(0., last as f64));", """
                    display::pressed(w,delta);
                    w.set(position, (before + delta).clamp(0., last as f64));""")

# Compare both sides at one camera size. The panel pads its body by 12
# logical pixels on each side. Preserve its actual controls, layout and clips.
replace(ui / "store.rs", "            e.size,\n            e.name,",
        """            if !crate::driver::run::display::ENABLED.load(std::sync::atomic::Ordering::Acquire) {
                e.size
            } else if kind == crate::sands::SQUARE {
                [1920.,1080.]
            } else if kind == crate::driver::panel::KIND {
                [744.,1000.]
            } else {
                e.size
            },
            e.name,""")
replace(media / "pipeline.rs", "    video_out: Pool,", """
    pub(super) video_out: Pool,
    pub(super) display_peak: [usize;4],""")
replace(media / "pipeline.rs", "        let mut pipeline = Self {", """
        let mut pipeline = Self {
            display_peak:[0;4],""")
# With synchronous processing the high-water point is inside the processor,
# while both inputs and the output destinations are held. The queued preview
# is replaced only once the processor returns. Count one output destination
# per successful write before the replacement allows old storage to retire.
replace(media / "pipeline.rs", "        self.stats.passes += 1;", """
        self.stats.passes += 1;
        let [vi,vo,ai,ao] = self.display_slots();
        let simultaneous = [vi,vo+1,ai,ao+1];
        if display_bytes(simultaneous,self.size()) > display_bytes(self.display_peak,self.size()) {
            self.display_peak = simultaneous;
        }""")
append(media / "pipeline.rs", """
fn display_bytes([vi,vo,ai,ao]:[usize;4], [w,h]:[u32;2]) -> usize {
    (vi+vo)*w as usize*h as usize*4 + (ai+ao)*AUDIO_BYTES
}

impl Pipeline {
    pub(super) fn display_slots(&self) -> [usize;4] {
        [self.video_in.in_use(), self.video_out.in_use(), self.audio_in.in_use(), self.audio_out.in_use()]
    }
    pub(super) fn display_memory(&self) -> serde_json::Value {
        serde_json::json!({
            "peak_slots":self.display_peak, "peak_bytes":display_bytes(self.display_peak,self.size()),
            "photo_bytes":self.photo.rgba().len(), "audio_bytes":AUDIO_BYTES*SLOTS*2,
        })
    }
}""")
worker = media / "worker.rs"
replace(worker, "struct Times {", "struct Times {\n    display: super::display::Probe,")
replace(worker, "            result: reserved(),", """            display: super::display::Probe::new(frames),
            result: reserved(),""")
replace(worker, "            report.presented += 1;", """
            self.display.presented(index,event.output,event.serial,event.at_ns);
            report.presented += 1;""")
replace(worker, "    let ready=now_ns();", "    times.display.attach(source.pipeline())?;\n    let ready=now_ns();")
replace(worker, "                report.processed = Some(index);", """
                times.display.observe(source.pipeline(), &result)?;
                report.processed = Some(index);""")
replace(worker, "    source.pipeline().revoke();", """
    source.pipeline().revoke();
    times.display.finish(source.pipeline())?;""")
