//! Stand an actual assembly on one clock. The bindings, model choices,
//! retained frames and timeline are separate, reviewable project inputs.
mod choices;
pub(crate) use choices::controls as coupled_detail;
mod models;
mod timeline;
use super::super::super::studies::{
    Field, Inputs, Key,
    forms::{self, Study},
    jobs::Job,
};
use super::{Castle, Session, Shared};
use lince_content::{rows::NodeIdx, world::World};
use serde::{Deserialize, Serialize};
use std::rc::Rc;

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Config {
    recipe: String,
    models: String,
    ports: String,
    events: String,
    until: u64,
    boundary: u64,
    difference: u64,
    paced: bool,
}
struct Native;
impl Study<6> for Native {
    type Config = Config;
    type Output = timeline::Results;
    const KIND: &'static str = "native";
    const TITLE: &'static str = "Assembly clock";
    const BUDGET_MS: u64 = 30_000;
    fn parse(
        &self,
        _: &Shared,
        [recipe, models, ports, events, times, mode]: [String; 6],
    ) -> Result<Config, String> {
        lince_ailuros_project::coupled::recipe::path(&recipe)?;
        let v = times
            .split_whitespace()
            .map(str::parse::<u64>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "Use whole nanoseconds for end, checkpoint and timing comparison.")?;
        let [until, boundary, difference]: [u64; 3] = v
            .try_into()
            .map_err(|_| "Give end, checkpoint and difference in ns.")?;
        if until == 0 || until > 86_400_000_000_000 || boundary >= until || difference == 0 {
            return Err(
                "End within 24 h, checkpoint before end and compare a positive difference.".into(),
            );
        }
        let paced = match mode.as_str() {
            "wall" => true,
            "virtual" => false,
            _ => return Err("Choose wall or virtual timing.".into()),
        };
        Ok(Config {
            recipe,
            models,
            ports,
            events,
            until,
            boundary,
            difference,
            paced,
        })
    }
    fn fields(&self, c: &Config) -> [String; 6] {
        [
            c.recipe.clone(),
            c.models.clone(),
            c.ports.clone(),
            c.events.clone(),
            format!("{} {} {}", c.until, c.boundary, c.difference),
            if c.paced { "wall" } else { "virtual" }.into(),
        ]
    }
    fn prepare(&self, s: &Session, key: Key, c: Config) -> Result<Job, String> {
        let mut inputs = key.inputs(s, [])?;
        let plan = models::Plan::read(s, &c, &mut inputs)?;
        Ok(Box::new(move || {
            let report = timeline::run(plan, &c)?;
            use lince_ailuros_project::study::portable::{Calculation,Details};
            use serde_json::json;
            let record=Calculation::new("Coupled assembly event timeline",
                report.complete && report.reached==c.until && !c.paced,Details{
                settings:json!({"recipe":c.recipe,"wall_pacing":c.paced,"models":"saved study selections"}),
                mesh:json!({"discretization":"discrete devices"}),
                boundaries:json!({"ports":"study input bindings","initialization":"coupled recipe"}),
                loads:json!({"events":"ordered stimuli in the saved recipe"}),
                contact:json!({"coupling":"declared port graph"}),
                time:json!({"start_ns":0,"checkpoint_ns":c.boundary,"until_ns":c.until,"reached_ns":report.reached}),
                errors:json!({"timing_comparison_ns":c.difference,"replay_complete":report.complete,
                    "wall_measurements_reproducible":false}),
            });
            key.computed(inputs, "native-assembly-clock/1", report, vec![],record)
        }))
    }
    fn inspect(
        &self,
        session: &Session,
        _: &Config,
        r: &Field<Self::Output>,
        q: &str,
    ) -> Result<String, String> {
        if let Some(id) = q.strip_prefix("compare ") {
            let other = Key::new(Self::KIND, id.trim())?.result::<Self::Output>(session)?;
            return r.data.compare(&other.data);
        }
        r.data.inspect(q)
    }
}

pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    forms::panel(
        w,
        section,
        view,
        Native,
        &[
            "Choose one key=model per device. Separate entries with semicolons. Local names default to the assembly port name. Remap with key.port=local name.",
            "Use loop for the saved supply and current. A physical network takes voltage, current or resistor, followed by the two terminal names and the value in SI. Local ports are set, voltage, current and power.",
            "Use slab with initial K, J/K, Biot, W/K and ambient K. Connect heat, ambient, temperature, stored or released. Use body width height in m for a Dynamics wake probe with wake and awake bodies.",
            "Use firmware followed by the saved emulation.elf path or laboratory, then the cycle budget. Connect adc0, adc1, sample, gpio_in, gpio2, driver, cycles, pwm, waiting or uart_bytes. For pad, map driver 1 and line voltage.",
            "Use frames for a timestamp relay or frames placement session to replay captured times and delays. Connect capture, frame, count or age_ns. Frames have no image payload.",
            "Inject time_ns key.port value in SI or pulse key.port for two edges at 100 and 150 ns. Use stamp_ns camera.capture stamp_ns for a synthetic capture. Inspect summary, ports, timing, inputs, changes, incidents or a signal. Add a row number to page. Enter compare followed by another variant name for the first difference.",
        ],
        [
            ("Coupled input", "machine", 130.),
            ("Assembly models", "", 360.),
            ("Local port names", "", 270.),
            ("Input events", "", 260.),
            ("End · checkpoint · compare ns", "1000000000 75 50", 210.),
            ("Clock evidence", "virtual", 100.),
        ],
        "summary",
    );
}

/// Read a signed output at its declared boundary on the native clock.
/// A cumulative energy port is differentiated between recorded changes.
pub(in crate::driver::ailuros_project) fn duty(
    s: &Session, spec: &str, inputs: &mut Inputs,
) -> Result<Vec<(f64, f64)>, String> {
    use lince_kernel::ports::{Data, Direction, Kind};
    let (id, signal) = spec.split_once(':').ok_or("Choose clock:STUDY:device.port.")?;
    let key = Key::new(Native::KIND, id)?;
    let c = key.read::<Config>(s)?;
    let field = key.result::<timeline::Results>(s)?;
    if field.producer != "native-assembly-clock/1" {
        return Err("Choose a completed native experiment.".into());
    }
    let mut pins = key.inputs(s, [])?;
    let plan = models::Plan::read(s, &c, &mut pins)?;
    if pins != field.inputs {
        return Err("Recalculate the clock with the current assembly and port assignments.".into());
    }
    let end = models::endpoint(&plan.graph, signal)?;
    let port = plan.graph.nodes.iter().find(|n| n.device == end.device)
        .and_then(|n| n.interface.port(end.port)).ok_or("Unknown clock output.")?;
    let (Direction::Out, Kind::Signal(Data::Real(unit))) = (port.direction, &port.kind) else {
        return Err("Choose a real power or cumulative energy output.".into())
    };
    inputs.include(&field.inputs)?;
    inputs.add(s, &key.output())?;
    field.data.duty(c.until, signal, unit)
}

pub(in crate::driver::ailuros_project) fn repeat(
    s: &Session, key: &Key,
) -> Result<(&'static str, Job), String> {
    let job = Native.prepare(s,key.clone(),key.read(s)?)?;
    Ok(("native-assembly-clock/1", job))
}
