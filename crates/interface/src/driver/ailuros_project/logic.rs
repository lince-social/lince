//! An experimental implementation runs alongside the purchased module.
//! Editing a design never replaces the installed source or programs a part.
mod clock;
mod editor;
mod external;
mod implementation;
#[cfg(test)]
mod measured;
mod physical;
mod processor;
mod tile;
use super::{
    Castle, Shared, caption, members,
    studies::{
        self, Field, Inputs, Key,
        forms::{self, Study},
        jobs::Job,
        records::*,
    },
};
use lince_ailuros_project::{
    acceptance::campaign,
    endpoints,
    objects::ObjectKey,
    scene,
    session::{Edit, Session},
};
use lince_content::{rows::NodeIdx, world::World};
use lince_controls::look;
use lince_kernel::ports::{Data, Direction, Kind};
use lince_mixed_signal::hdl::sv::{
    self, Design,
    pixels::{self, Vector},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, rc::Rc};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Spec {
    run: String,
    host: String,
    module: String,
    slot: String,
    source: String,
    top: String,
    ports: [String; 3],
    pins: [String; 3],
    mode: String,
    tolerance: u8,
    boundary: String,
}
fn selected(p: &Shared) -> Result<endpoints::Device, String> {
    let target = p
        .selected()
        .ok_or("Select a keyed module placement in the assembly.")?;
    let ObjectKey::Placement(slot) = target.key else {
        return Err("Select a placement.".into());
    };
    if !target.occurrence.is_empty() {
        return Err("Select the module at its assembly level.".into());
    }
    endpoints::devices(p.session.borrow().scene())
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|d| d.slot == slot)
        .ok_or_else(|| "Use Placement keys to name a device with a typed interface.".into())
}
fn design(s: &Session, path: &str) -> Result<String, String> {
    if !path.starts_with("logic/")
        || !path.ends_with(".sv")
        || s.sources()
            .get(path)
            .is_none_or(|v| v.role != lince_ailuros_package::Role::Source)
    {
        return Err("Edit the design as a .sv source under logic/.".into());
    }
    members::text_in(s, path)
}
fn names(v: &str) -> Result<[String; 3], String> {
    let list: [String; 3] = v
        .split(',')
        .map(|k| k.trim().to_owned())
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| "Enter three comma-separated names in pixel, bias and result order.")?;
    if list.iter().collect::<BTreeSet<_>>().len() != 3 || list.iter().any(String::is_empty) {
        return Err("Use three distinct named ports.".into());
    }
    Ok(list)
}
impl Spec {
    fn paths(&self, s: &Session, read: &mut Inputs) -> Result<String, String> {
        campaign::label("energy boundary", &self.boundary)?;
        if names(&self.pins.join(","))? != self.pins || names(&self.ports.join(","))? != self.ports
        {
            return Err("Rebind the three distinct top buses and module ports.".into());
        }
        read.add(s, &self.source)?;
        read.add(s, scene::PATH)?;
        if s.bytes_of(lince_ailuros_project::service::PATH).is_some() {
            read.add(s, lince_ailuros_project::service::PATH)?
        }
        let device = endpoints::devices(s.scene())
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|d| d.key == self.module && d.slot.to_string() == self.slot)
            .ok_or("Rebind the selected module. Its key or placement changed.")?;
        let mut lines = Vec::new();
        for (i, pin) in self.pins.iter().enumerate() {
            let port = device
                .interface
                .find(pin)
                .ok_or_else(|| format!("No {}.{pin} in this assembly.", device.key))?;
            let direction = if i == 2 {
                Direction::Out
            } else {
                Direction::In
            };
            if port.direction != direction || !matches!(&port.kind, Kind::Signal(Data::Int)) {
                return Err(format!(
                    "{}.{pin} needs a whole-number {direction} signal for eight bits.",
                    device.key
                ));
            }
            let identity = device
                .ports
                .get(port.id as usize)
                .ok_or("Unknown port identity.")?;
            lines.push(format!(
                "{} → {}.{pin} · {identity} · {direction} · 8 bits",
                self.ports[i], device.key
            ));
        }
        let (r, p) = campaign::observation(s, &self.run)?;
        read.add(s, &campaign::Run::path(&self.run))?;
        read.add(s, &campaign::Plan::path(&p.id))?;
        let place = p.build.fitted(s, &self.host)?;
        // A port-compatible module may have different firmware or calibration.
        // Compare to the measured assembly and pin its inputs in the waveform.
        p.build.current(s)?;
        for path in p.build.inputs.keys() {
            read.add(s, path)?;
        }
        Ok(format!(
            "Workload {} · {} · {} ns · {} · boundary {}\nPurchased reference {} stays fitted at {}. Experimental simulation only.\n{}",
            p.workload,
            r.recorded,
            r.duration_ns,
            r.instrument,
            self.boundary,
            self.host,
            place,
            lines.join("\n")
        ))
    }
    fn vectors(&self, s: &Session) -> Result<Vec<Vector>, String> {
        match self.mode.as_str() {
            "all" if self.tolerance == 0 => Ok(Vector::exhaustive()),
            "all" => Err("Use exact equality for the exhaustive reference.".into()),
            "measured" => {
                let (r, p) = campaign::observation(s, &self.run)?;
                if p.rule.unit != "pair8" {
                    return Err(
                        "Measure pair8 as a packed word with pixel high and bias low.".into(),
                    );
                }
                r.trace
                    .into_iter()
                    .map(|v| {
                        if v.error != 0.
                            || !(0.0..=65535.).contains(&v.value)
                            || v.value.fract() != 0.
                        {
                            return Err("Use exact unsigned 16-bit stimulus at each sample.".into());
                        }
                        let pair = v.value as u16;
                        Ok(Vector {
                            ns: v.ns,
                            pixel: (pair >> 8) as u8,
                            bias: pair as u8,
                        })
                    })
                    .collect()
            }
            _ => Err("Select all or measured vectors.".into()),
        }
    }
}
#[derive(Serialize, Deserialize)]
struct Analysis {
    context: String,
    report: pixels::Report,
}
impl Analysis {
    fn summary(&self, c: &Spec, q: &str) -> Result<String, String> {
        let r = &self.report;
        let first = r.vectors.first().ok_or("Missing vectors.")?;
        let last = r.vectors.last().ok_or("Missing last vector.")?;
        let mismatch = r.first.as_ref().map_or_else(
            || "Every vector agrees.".to_string(),
            |m| format!("{} · {}", c.source, m.describe()),
        );
        let title = format!(
            "{}\n{} vectors · {} differences · ±{} counts · {}–{} ns · {} assignment levels, no target delay claimed\n{}",
            self.context,
            r.vectors.len(),
            r.failed,
            c.tolerance,
            first.ns,
            last.ns,
            r.depth,
            mismatch
        );
        Ok(format!("{title}\n{}", r.window(q)?))
    }
}
struct Native;
impl Study<10> for Native {
    type Config = Spec;
    type Output = Analysis;
    const KIND: &'static str = "logic";
    const TITLE: &'static str = "Logic study";
    const BUDGET_MS: u64 = 30000;
    fn parse(
        &self,
        shared: &Shared,
        [
            run,
            host,
            module,
            source,
            top,
            ports,
            pins,
            mode,
            tolerance,
            boundary,
        ]: [String; 10],
    ) -> Result<Spec, String> {
        let device = selected(shared)?;
        if !module.is_empty() && module != device.key {
            return Err(format!(
                "Select {module} or bind the design to {}.",
                device.key
            ));
        }
        let tolerance = tolerance
            .parse::<u8>()
            .map_err(|_| "Choose an unsigned byte tolerance.")?;
        Ok(Spec {
            run,
            host,
            module: device.key,
            slot: device.slot.to_string(),
            source,
            top,
            ports: names(&ports)?,
            pins: names(&pins)?,
            mode,
            tolerance,
            boundary,
        })
    }
    fn fields(&self, c: &Spec) -> [String; 10] {
        [
            c.run.clone(),
            c.host.clone(),
            c.module.clone(),
            c.source.clone(),
            c.top.clone(),
            c.ports.join(","),
            c.pins.join(","),
            c.mode.clone(),
            c.tolerance.to_string(),
            c.boundary.clone(),
        ]
    }
    fn prepare(&self, s: &Session, k: Key, c: Spec) -> Result<Job, String> {
        let mut inputs = k.inputs(s, [])?;
        let context = c.paths(s, &mut inputs)?;
        let text = design(s, &c.source)?;
        let vectors = c.vectors(s)?;
        Ok(Box::new(move || {
            let d = Design::parse(&text, &c.top)?;
            let report = pixels::compare(
                d,
                c.ports.each_ref().map(String::as_str),
                vectors,
                c.tolerance,
            )?;
            let vcd = lince_mixed_signal::hdl::capture::write(&report, &c.top)?;
            let mut generated = k.produce(
                inputs,
                "native-sv-pixel/1",
                Analysis { context, report },
                vec![],
            )?;
            generated
                .files
                .push((format!("logic/{}/native.vcd", k.id), vcd));
            Ok(generated)
        }))
    }
    fn inspect(
        &self,
        _: &Session,
        c: &Spec,
        f: &Field<Analysis>,
        q: &str,
    ) -> Result<String, String> {
        f.data.summary(c, q)
    }
}
pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    section(w, body, v, "Logic study", |w, panel, v| {
        let f = forms::panel(
            w,
            panel,
            v,
            Native,
            &[
                "Choose an acceptance observation and its purchased host. Select a module with three typed integer signals in the assembly. Blank module uses the selected placement key.",
                "Use all for an exact Rust comparison across every pair. Use measured for a pair8 trace in acquisition order, pixel in the high byte. Enter the same energy boundary used for the host.",
                "Inspect all, a signal name or line=N, optionally followed by time in ns. Hex buses bracket the cursor. Timing here describes stimulus, with target timing reviewed separately.",
            ],
            [
                ("Workload run", "", 125.),
                ("Purchased host serial", "", 150.),
                ("Module key", "", 125.),
                ("SystemVerilog", "logic/correct_pixel.sv", 222.),
                ("Top", "correct_pixel", 135.),
                ("Top buses", "pixel,bias,result", 165.),
                ("Assembly ports", "pixel,bias,result", 170.),
                ("Vectors", "all", 90.),
                ("Tolerance counts", "0", 85.),
                ("Energy boundary", "", 210.),
            ],
            "all",
        );
        editor::controls(w, panel, v, f);
        clock::controls(w, panel, v);
        processor::controls(w, panel, v);
        tile::controls(w, panel, v);
        external::controls(w, panel, v, f);
        implementation::controls(w, panel, v, f);
        physical::eligibility(w, panel, v, f);
    })
}
