//! Read-only playback of recorded per-body pose commands. Seeking has no access
//! to the dynamics world. One full snapshot starts every fixed-stride block.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_dynamics::{AreaSpec, BodySpec, DynamicsDomain, Pose, TICK_NS, WorldCmd, WorldSettings};
use lince_wire::stepping::Stepping;
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    io::{Read, Write},
    path::PathBuf,
    rc::Rc,
};
const LIMIT: usize = 8 * 1024 * 1024;
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Motion {
    position: [f64; 3],
    rotation: [f32; 4],
    scale: f32,
}
impl From<Pose> for Motion {
    fn from(p: Pose) -> Self {
        Self {
            position: p.pos,
            rotation: p.rot,
            scale: p.scale,
        }
    }
}
#[derive(Serialize, Deserialize)]
struct Frame {
    /// None marks a coverage gap.
    changes: Option<Vec<(usize, Option<Motion>)>>,
}
#[derive(Serialize, Deserialize)]
struct Recording {
    version: u8,
    source: String,
    world: u32,
    interval_ns: u64,
    start_ns: u64,
    stride: usize,
    rows: Vec<u32>,
    frames: Vec<Frame>,
}
impl Recording {
    fn check(&self) -> Result<(), String> {
        if self.version != 1
            || self.interval_ns == 0
            || self.stride == 0
            || self.stride > 256
            || self.rows.is_empty()
            || self.rows.len() > 256
            || self.rows.windows(2).any(|p| p[0] >= p[1])
            || self.frames.is_empty()
            || self.frames.len() > 16384
        {
            return Err("unsupported recording geometry".into());
        }
        for (k, f) in self.frames.iter().enumerate() {
            let Some(c) = &f.changes else { continue };
            if c.len() > self.rows.len()
                || c.windows(2).any(|p| p[0].0 >= p[1].0)
                || c.iter().any(|(n, p)| {
                    *n >= self.rows.len()
                        || p.is_some_and(|p| {
                            !p.position.iter().all(|x| x.is_finite())
                                || !p.rotation.iter().all(|x| x.is_finite())
                                || !p.scale.is_finite()
                        })
                })
            {
                return Err("invalid pose command".into());
            }
            if k % self.stride == 0 && c.len() != self.rows.len() {
                return Err("incomplete checkpoint".into());
            }
        }
        self.start_ns
            .checked_add(
                (self.frames.len() as u64 - 1)
                    .checked_mul(self.interval_ns)
                    .ok_or("time overflow")?,
            )
            .ok_or("time overflow")?;
        Ok(())
    }
    fn seek(&self, k: usize) -> Option<(Vec<Option<Motion>>, usize)> {
        if k >= self.frames.len() {
            return None;
        }
        let base = k - k % self.stride;
        let mut pose = vec![None; self.rows.len()];
        for f in &self.frames[base..=k] {
            for &(slot, change) in f.changes.as_ref()? {
                pose[slot] = change;
            }
        }
        Some((pose, k - base))
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if bytes.len() > LIMIT {
            return Err("recording size limit".into());
        }
        Ok(bytes)
    }
    fn open(path: &std::path::Path) -> Result<Self, String> {
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .map_err(|e| e.to_string())?
            .take(LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > LIMIT {
            return Err("recording size limit".into());
        }
        let r: Self = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        r.check()?;
        Ok(r)
    }
}
struct Session {
    live: DynamicsDomain,
    record: Recording,
    size: usize,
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
        let mut r = Recording {
            version: 1,
            source: "Area crossing / selected row 1".into(),
            world: 144,
            interval_ns: TICK_NS,
            start_ns: TICK_NS,
            stride: 8,
            rows: vec![1],
            frames: Vec::new(),
        };
        let mut previous = None;
        for k in 0..65 {
            if k == 1 {
                live.push(WorldCmd::Hold {
                    row: 1,
                    target: Pose::flat(150., 0.),
                });
            }
            live.advance_to((k as u64 + 1) * TICK_NS);
            let current = live.world().pose(1).map(Motion::from);
            let changes = if k == 32 {
                None
            } else if k % r.stride == 0 || current != previous {
                Some(vec![(0, current)])
            } else {
                Some(Vec::new())
            };
            r.frames.push(Frame { changes });
            previous = current;
        }
        r.check()?;
        let size = r.bytes()?.len();
        Ok(Self {
            live,
            record: r,
            size,
            at: 0,
            playing: false,
            serial: 0,
        })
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
        s.at = (s.at + 1).min(s.record.frames.len() - 1);
        s.playing = s.at + 1 < s.record.frames.len();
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
        let ns = s.record.start_ns + s.at as u64 * s.record.interval_ns;
        let rate = s.size as f64
            / (s.record.rows.len() as f64
                * ((s.record.frames.len() - 1) as f64 * s.record.interval_ns as f64 * 1e-9));
        look::paragraph(
            w,
            body,
            look::BODY,
            look::INK,
            &format!(
                "{} · {} ns · {} bytes · {:.0} bytes/body-second · live tick {}",
                s.record.source,
                ns,
                s.size,
                rate,
                s.live.world().tick()
            ),
        );
        match s.record.seek(s.at) {
            None => {
                look::label(w, body, look::BODY, look::INK, "Coverage gap");
            }
            Some((rows, steps)) => {
                for (id, p) in s.record.rows.iter().zip(rows) {
                    look::label(
                        w,
                        body,
                        look::BODY,
                        look::INK,
                        &format!(
                            "Row {id} · recorded {:?} · live {:?} · {steps} delta steps",
                            p.map(|p| p.position),
                            s.live.world().pose(*id).map(|p| p.pos)
                        ),
                    );
                }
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
                    "Forward" => s.at = (s.at + 1).min(s.record.frames.len() - 1),
                    "Seek gap" => s.at = 32.min(s.record.frames.len() - 1),
                    "Rewind" => s.at = 0,
                    "Play" => tick(w, b.clone(), changed, s.serial),
                    "Export recording" => {
                        let mut file = tempfile::Builder::new()
                            .prefix("lince-motion-")
                            .suffix(".json")
                            .tempfile()
                            .map_err(|e| e.to_string())?;
                        file.write_all(&s.record.bytes()?)
                            .map_err(|e| e.to_string())?;
                        let (_, path) = file.keep().map_err(|e| e.to_string())?;
                        bench.status = format!("Exported {}", path.display());
                        bench.path = Some(path);
                    }
                    "Reopen export" => {
                        s.record = Recording::open(&path.ok_or("Export the recording first")?)?;
                        s.at = 0;
                        s.size = s.record.bytes()?.len();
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
