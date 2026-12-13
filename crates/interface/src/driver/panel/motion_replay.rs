//! Area membership and horizontal position from one selected row, stored in
//! the same kernel command and checkpoint format as articulated recordings.
mod crossing;
use crossing::{Crossing, Sample};
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_dynamics::{AreaSpec, BodySpec, DynamicsDomain, Pose, TICK_NS, WorldCmd, WorldSettings};
use lince_kernel::capture::{Capture, Plan, Recording as Archive};
use lince_wire::stepping::{Stepping, Value};
use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

const FRAMES: usize = 65;

struct Recording {
    archive: Archive,
    eight: Duration,
    bytes: u64,
    rate: f64,
}
impl Recording {
    fn open(archive: Archive) -> Result<Self, String> {
        if archive.stride != 8
            || archive.clock != TICK_NS
            || archive.coverage() != (TICK_NS, FRAMES as u64 * TICK_NS)
            || !archive.missing.is_empty()
            || archive.bodies != 1
            || archive.commands.len() != 3 * (FRAMES - 1)
        {
            return Err("Unexpected crossing archive geometry or missing chunks".into());
        }
        let baseline = archive
            .sequential(9 * TICK_NS, Crossing::new)
            .map_err(|e| e.to_string())?;
        if baseline.steps != 8 {
            return Err("Expected eight replay steps after the initial checkpoint".into());
        }
        Ok(Self {
            bytes: archive.stored_bytes().map_err(|e| e.to_string())?,
            rate: archive.bytes_per_body_second().map_err(|e| e.to_string())?,
            archive,
            eight: baseline.replay,
        })
    }
    fn seek(&self, k: usize) -> Option<(Sample, usize)> {
        if k >= FRAMES {
            return None;
        }
        let slot = self
            .archive
            .seek((k as u64 + 1) * TICK_NS, Crossing::new)
            .ok()?;
        slot.domain
            .sample
            .covered
            .then_some((slot.domain.sample, slot.steps as usize))
    }
}
struct Session {
    live: DynamicsDomain,

    record: Recording,
    _scratch: tempfile::TempDir,
    at: usize,
    playing: bool,
    serial: u64,
}
impl Session {
    fn capture() -> Result<Self, String> {
        let mut live = DynamicsDomain::new("Area crossing", 144, WorldSettings::default());
        live.push(WorldCmd::SetArea {
            area: 1,
            spec: Box::new(AreaSpec::rect([0., 0.], [60., 60.])),
        });
        live.push(WorldCmd::AddBody {
            row: 1,
            spec: BodySpec::card(-160., 0., 10., 10.),
        });
        let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut inert = Crossing::new();
        live.advance_to(TICK_NS);
        for (port, value) in [
            (
                0,
                Value::Real(live.world().pose(1).ok_or("row removed")?.pos[0]),
            ),
            (
                1,
                Value::Bool(
                    live.world()
                        .inside(1)
                        .ok_or("missing membership")?
                        .contains(&1),
                ),
            ),
            (2, Value::Bool(true)),
        ] {
            inert.set_input(port, value).map_err(|e| e.to_string())?;
        }
        inert.advance_to(TICK_NS);
        let mut cap = Capture::start(
            scratch.path(),
            Plan {
                selection: "Row 1 horizontal position and Area membership".into(),
                source: "Area crossing".into(),
                stride: 8,
                observe: vec![],
                observe_stride: 1,
                bodies: 1,
                max_bytes: 8 * 1024 * 1024,
                max_duration: 2_000_000_000,
            },
            &inert,
        )
        .map_err(|e| e.to_string())?;
        for k in 1..FRAMES {
            let now = (k as u64 + 1) * TICK_NS;
            live.push(WorldCmd::Move {
                row: 1,
                pose: Pose::flat(-160. + 5. * k as f64, 0.),
            });
            live.advance_to(now);
            let x = live.world().pose(1).ok_or("row removed")?.pos[0];
            let inside = live
                .world()
                .inside(1)
                .ok_or("missing membership")?
                .contains(&1);

            let covered = !(32..40).contains(&k);
            for (port, value) in [
                (0, Value::Real(if covered { x } else { 0. })),
                (1, Value::Bool(covered && inside)),
                (2, Value::Bool(covered)),
            ] {
                cap.input(&mut inert, port, value)
                    .map_err(|e| e.to_string())?;
            }
            cap.advance(&mut inert, now).map_err(|e| e.to_string())?;
        }
        let record = Recording::open(cap.stop(&inert).map_err(|e| e.to_string())?)?;
        Ok(Self {
            live,

            record,
            _scratch: scratch,
            at: 0,
            playing: false,
            serial: 0,
        })
    }

    fn compare(&self) -> Result<String, String> {
        let before = (
            self.live.state_hash(),
            self.live.world().tick(),
            self.live.crossings(),
        );
        let mut steps = 0u32;
        let mut restore = Duration::ZERO;
        let mut replay = Duration::ZERO;
        let mut crossed = false;
        for tick in [65, 56, 31, 17, 65, 56, 31, 17] {
            let instant = tick * TICK_NS;
            let archive = &self.record.archive;
            let s = archive
                .seek(instant, Crossing::new)
                .map_err(|e| e.to_string())?;
            let reference = archive
                .sequential(instant, Crossing::new)
                .map_err(|e| e.to_string())?;
            if s.hash != reference.hash || s.steps > 8 || !s.domain.sample.covered {
                return Err(format!(
                    "Seek differs from sequential replay at tick {tick}"
                ));
            }
            crossed |= s.domain.sample.inside;
            steps = steps.max(s.steps);
            restore = restore.max(s.restore);
            replay = replay.max(s.replay);
        }
        if !crossed
            || self.live.crossings() == 0
            || before
                != (
                    self.live.state_hash(),
                    self.live.world().tick(),
                    self.live.crossings(),
                )
        {
            return Err("Missing crossing or live state changed".into());
        }
        Ok(format!(
            "Two backward scrubs · checkpoint and intermediate hashes match sequential replay · live count {} and hash {:016x} unchanged · max {steps} steps · restore {restore:?} · replay {replay:?} vs eight measured {:?}",
            self.live.crossings(),
            before.0,
            self.record.eight
        ))
    }
}
#[derive(Default)]
pub struct Bench {
    session: Option<Session>,
    path: Option<PathBuf>,
    status: String,
}
fn tick(w: &mut World, b: Rc<RefCell<Bench>>, changed: Signal<u64>, serial: u64) {
    w.after(50_000_000, move |w| {
        let mut state = b.borrow_mut();
        let Some(s) = state.session.as_mut() else {
            return;
        };
        if !s.playing || s.serial != serial {
            return;
        }
        s.at = (s.at + 1).min(FRAMES - 1);
        s.playing = s.at + 1 < FRAMES;
        let again = s.playing;
        drop(state);
        let n = w.get(changed);
        w.set(changed, n + 1);
        if again {
            tick(w, b, changed, serial);
        }
    });
}
pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    let state = b.borrow();
    look::label(w, body, look::TITLE, look::INK, "Motion replay");
    let row = look::wrap_row(w, body);
    if let Some(s) = &state.session {
        let ns = (s.at as u64 + 1) * TICK_NS;
        look::paragraph(
            w,
            body,
            look::BODY,
            look::INK,
            &format!(
                "Area crossing · {ns} ns · {} bytes · {:.0} bytes/body-second · live tick {} · {} crossings · hash {:016x}",
                s.record.bytes,
                s.record.rate,
                s.live.world().tick(),
                s.live.crossings(),
                s.live.state_hash()
            ),
        );
        match s.record.seek(s.at) {
            Some((sample, steps)) => {
                look::label(
                    w,
                    body,
                    look::BODY,
                    look::INK,
                    &format!(
                        "Row 1 · recorded x {:.2} · inside {} · live {:?} · {steps} replay steps",
                        sample.x,
                        sample.inside,
                        s.live.world().pose(1).map(|p| p.pos)
                    ),
                );
            }
            None => {
                look::label(
                    w,
                    body,
                    look::BODY,
                    look::INK,
                    "Coverage gap or invalid snapshot",
                );
            }
        }
    }
    if !state.status.is_empty() {
        look::paragraph(w, body, look::BODY, look::INK, &state.status);
    }
    for a in [
        "Record crossing",
        "Back",
        "Forward",
        "Seek gap",
        "Compare two backward scrubs",
        "Rewind",
        "Play",
        "Pause",
        "Export recording",
        "Reopen export",
    ] {
        let b = b.clone();
        look::button(w, row, a, move |w| {
            let mut bench = b.borrow_mut();
            let result = (|| -> Result<(), String> {
                if a == "Record crossing" {
                    if bench.session.is_none() {
                        bench.session = Some(Session::capture()?);
                    }
                    return Ok(());
                }
                let path = bench.path.clone();
                let Some(s) = bench.session.as_mut() else {
                    return Err("Record the crossing first".into());
                };
                s.serial = s.serial.wrapping_add(1);
                s.playing = a == "Play";
                match a {
                    "Back" => s.at = s.at.saturating_sub(1),
                    "Forward" => s.at = (s.at + 1).min(FRAMES - 1),
                    "Seek gap" => s.at = 32.min(FRAMES - 1),
                    "Rewind" => s.at = 0,
                    "Play" => tick(w, b.clone(), changed, s.serial),
                    "Compare two backward scrubs" => bench.status = s.compare()?,
                    "Export recording" => {
                        let export = tempfile::Builder::new()
                            .prefix("lince-motion-")
                            .tempdir()
                            .map_err(|e| e.to_string())?;
                        let src = &s.record.archive.dir;
                        let dest = export.path();
                        std::fs::create_dir(dest.join("chunks")).map_err(|e| e.to_string())?;
                        for chunk in &s.record.archive.chunks {
                            let file = PathBuf::from("chunks").join(&chunk.hash);
                            std::fs::copy(src.join(&file), dest.join(&file))
                                .map_err(|e| e.to_string())?;
                        }
                        std::fs::copy(src.join("manifest"), dest.join("manifest"))
                            .map_err(|e| e.to_string())?;
                        let path = export.keep();
                        bench.status = format!("Exported {}", path.display());
                        bench.path = Some(path);
                    }
                    "Reopen export" => {
                        let archive = Archive::open(&path.ok_or("Export the recording first")?)
                            .map_err(|e| e.to_string())?;
                        s.record = Recording::open(archive)?;
                        s.at = 0;
                    }
                    _ => {}
                }
                Ok(())
            })();
            if let Err(e) = result {
                bench.status = e;
            }
            let n = w.get(changed);
            w.set(changed, n + 1);
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_backward_scrubs_match_sequential_replay_and_recorded_size() {
        let s = Session::capture().unwrap();
        let dir = &s.record.archive.dir;
        let mut bytes = 0;
        for root in [dir.clone(), dir.join("chunks")] {
            for entry in std::fs::read_dir(root).unwrap() {
                let entry = entry.unwrap();
                if entry.file_type().unwrap().is_file() {
                    bytes += entry.metadata().unwrap().len();
                }
            }
        }
        assert_eq!(s.record.bytes, bytes);
        let seconds = (FRAMES - 1) as f64 * TICK_NS as f64 * 1e-9;
        assert!((s.record.rate * seconds - bytes as f64).abs() < 1e-6);
        let report = s.compare().unwrap();
        eprintln!(
            "{report} · {bytes} bytes · {} bytes/body-second",
            s.record.rate
        );
    }

    #[test]
    fn scrub_restores_only_inert_poses_and_never_replays_a_live_command() {
        let s = Session::capture().unwrap();
        let hash = s.live.state_hash();
        let first = s.record.seek(1).unwrap();
        let later = s.record.seek(15).unwrap();
        assert_ne!(first.0, later.0);
        assert_eq!(later.1, 7);
        assert!(s.record.seek(35).is_none());
        assert!(s.record.seek(40).is_some());
        assert_eq!(s.record.seek(1), Some(first));
        assert_eq!(s.live.state_hash(), hash);
    }
}
