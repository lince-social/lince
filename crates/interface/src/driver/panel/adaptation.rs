use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_network_solver::{policy::Policy, transition::Fidelity};
use std::{cell::RefCell, rc::Rc};
#[derive(Default)]
pub struct Bench {
    owner: Option<Policy>,
    message: String,
    cached: Option<String>,
    path: Option<std::path::PathBuf>,
}
pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    if b.borrow().owner.is_none() {
        let mut s = b.borrow_mut();
        match Policy::new(75) {
            Ok(p) => s.owner = Some(p),
            Err(e) => s.message = format!("{e:?}"),
        }
    }
    let s = b.borrow();
    look::label(w, body, look::TITLE, look::INK, "B44 adaptive RC timer");
    if let Some(p) = &s.owner {
        let o = p.observe();
        look::paragraph(
            w,
            body,
            look::BODY,
            look::INK,
            &format!(
                "{:?} · {:?} · {:.6} V · {} ns · work {} · {} switches · paused {}",
                o.effective,
                o.reason,
                o.state.storage,
                o.state.time_ns,
                o.work,
                p.history().len(),
                o.paused
            ),
        );
    }
    if let Some(c) = &s.cached {
        look::paragraph(w, body, look::BODY, look::INK, c);
    }
    if !s.message.is_empty() {
        look::paragraph(w, body, look::BODY, look::INK, &s.message);
    }
    let row = look::wrap_row(w, body);
    for a in [
        "High pressure",
        "Low pressure",
        "Threshold band",
        "Require detailed steps",
        "Pin reduced",
        "Clear pin",
        "Peak budget one",
        "Peak budget five",
        "Step 5 ms",
        "Observe only",
        "Save offline package",
        "Reopen offline",
    ] {
        let b = b.clone();
        look::button(w, row, a, move |w| {
            let mut state = b.borrow_mut();
            let result = state.action(a);
            match result {
                Ok(Some(m)) => state.message = m,
                Ok(None) => state.message.clear(),
                Err(e) => state.message = e,
            }
            let n = w.get(changed);
            w.set(changed, n + 1);
        });
    }
}

impl Bench {
    fn action(&mut self, a: &str) -> Result<Option<String>, String> {
        use std::io::{Read, Write};
        let p = self.owner.as_mut().ok_or("Missing timer owner")?;
        let o = p.observe();
        let mut d = p.demand();
        match a {
            "Observe only" => {
                self.cached = Some(format!(
                    "Viewer · {:.5} V at {} ns",
                    o.state.storage, o.state.time_ns
                ));
                return Ok(None);
            }
            "Save offline package" => {
                let bytes = serde_json::to_vec(&p.archive()).map_err(|e| e.to_string())?;
                let mut file = tempfile::Builder::new()
                    .prefix("lince-b44-timer-")
                    .suffix(".json")
                    .tempfile()
                    .map_err(|e| e.to_string())?;
                file.write_all(&bytes).map_err(|e| e.to_string())?;
                let (_, path) = file.keep().map_err(|e| e.to_string())?;
                let stamp = format!("Saved timer package to {}", path.display());
                self.path = Some(path);
                return Ok(Some(stamp));
            }
            "Reopen offline" => {
                let mut bytes = Vec::new();
                std::fs::File::open(self.path.as_ref().ok_or("Save the package first")?)
                    .map_err(|e| e.to_string())?
                    .take(65537)
                    .read_to_end(&mut bytes)
                    .map_err(|e| e.to_string())?;
                if bytes.len() > 65536 {
                    return Err("Package exceeds 64 KiB".into());
                }
                let archive = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                *p = Policy::reopen(archive, 75).map_err(|e| format!("{e:?}"))?;
                return Ok(Some("Reopened timer package".into()));
            }
            "Step 5 ms" => {
                p.advance(o.state.time_ns.saturating_add(5_000_000))
                    .map_err(|e| format!("{e:?}"))?;
                return Ok(None);
            }
            "High pressure" => {
                d.automatic = true;
                d.pressure_percent = 90
            }
            "Low pressure" => {
                d.automatic = true;
                d.pressure_percent = 45
            }
            "Threshold band" => {
                d.automatic = true;
                d.pressure_percent = 70
            }
            "Require detailed steps" => d.detailed_steps = !d.detailed_steps,
            "Pin reduced" => d.pinned = Some(Fidelity::Reduced),
            "Clear pin" => d.pinned = None,
            "Peak budget one" => d.peak_slots = 1,
            "Peak budget five" => d.peak_slots = 5,
            _ => return Err("Unknown policy control".into()),
        }
        p.configure(d).map_err(|e| format!("{e:?}"))?;
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timer_package_preserves_dwell_history_and_continuation() {
        let mut panel = Bench {
            owner: Some(Policy::new(75).unwrap()),
            ..Bench::default()
        };
        for a in [
            "High pressure",
            "Step 5 ms",
            "Observe only",
            "Save offline package",
        ] {
            panel.action(a).unwrap();
        }
        let path = panel.path.clone().unwrap();
        let data = std::fs::read(&path).unwrap();
        let live = panel.owner.as_mut().unwrap();
        let before = live.observe();
        assert_eq!(before.effective, Fidelity::Reduced);
        assert_eq!(before.state.time_ns, 5_000_000);
        assert_eq!(
            panel.cached.unwrap(),
            format!("Viewer · {:.5} V at 5000000 ns", before.state.storage)
        );
        let mut stored = Policy::reopen(serde_json::from_slice(&data).unwrap(), 75).unwrap();
        assert_eq!(stored.observe(), before);
        assert_eq!(stored.demand(), live.demand());
        assert_eq!(stored.history(), live.history());
        assert_eq!(stored.last_switch(), live.last_switch());
        assert_eq!(
            stored.advance(10_000_000).unwrap(),
            live.advance(10_000_000).unwrap()
        );
        assert!(Policy::reopen(serde_json::from_slice(&data).unwrap(), 76).is_err());
        let mut json: serde_json::Value = serde_json::from_slice(&data).unwrap();
        let mut wrong = json.clone();
        wrong["profile"] = "wrong".into();
        assert!(Policy::reopen(serde_json::from_value(wrong).unwrap(), 75).is_err());
        json["events"] = vec![json["events"][0].clone(); 33].into();
        assert!(Policy::reopen(serde_json::from_value(json).unwrap(), 75).is_err());
        let mut resumed = Bench {
            path: Some(path.clone()),
            owner: Some(Policy::new(75).unwrap()),
            ..Bench::default()
        };
        resumed.action("Reopen offline").unwrap();
        let _ = std::fs::remove_file(path);
        for a in ["Peak budget one", "Require detailed steps", "Step 5 ms"] {
            resumed.action(a).unwrap();
        }
        let blocked = resumed.owner.as_ref().unwrap().observe();
        assert!(blocked.paused);
        assert_eq!(blocked.state, before.state);
        resumed.action("Peak budget five").unwrap();
        let next = resumed.owner.as_ref().unwrap().observe();
        assert_eq!(next.effective, Fidelity::Detailed);
        assert_eq!(next.state.storage, before.state.storage);
        assert_eq!(next.state.time_ns, before.state.time_ns);
    }
}
