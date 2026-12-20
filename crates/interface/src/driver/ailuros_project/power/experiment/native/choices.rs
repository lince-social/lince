//! The same named Assembly clock can be replayed with one different
//! electrical owner. A new variant does not rewrite the detailed study.
use super::{
    Castle, Config, Field, Inputs, Job, Key, Native, Session, Shared, Study, forms,
    models::{Model, Plan},
    timeline,
};
use lince_ailuros_project::{
    coupled::Launched,
    fidelity::{self, Answer, Consumer, History, Interface, Port},
};
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use lince_kernel::{
    Stepping, Value,
    ports::{DeviceId, Direction},
};
use lince_network_solver::stepping::equivalent::{
    ACTIVE, Mode, Reading, SELECT, SOLVES, Switchable,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, rc::Rc, sync::Arc};

const ALL: [(&str, &str); 5] = [
    ("rail", "V"),
    ("loss", "W"),
    ("supplied", "J"),
    ("delivered", "J"),
    ("dissipated", "J"),
];

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Request {
    clock: String,
    target: String,
    action: String,
    interval: String,
    tolerance: String,
    required: String,
}
impl Request {
    fn read([clock, target, action, interval, tolerance, required]: [String; 6]) -> Self {
        Self {
            clock,
            target,
            action,
            interval,
            tolerance,
            required,
        }
    }
}
#[derive(Debug)]
pub(super) struct Choice {
    pub target: DeviceId,
    key: String,
    mode: Mode,
    start: u64,
    end: u64,
    until: u64,
    bound: f64,
    observations: Vec<Reading>,
    review: Vec<String>,
    unavailable: BTreeSet<String>,
}

fn contract(mode: Mode, source: &str, bound: f64) -> Result<Interface, String> {
    let circuit = mode == Mode::Circuit;
    let response = mode == Mode::Response;
    let outputs = ALL
        .iter()
        .filter(|(key, _)| !response || !matches!(*key, "loss" | "dissipated"))
        .map(|(name, unit)| {
            Port::new(
                name,
                unit,
                if *name == "supplied" {
                    "into loop"
                } else {
                    "out of supply"
                },
                Some("return"),
            )
        })
        .collect::<Vec<_>>();
    let error_limits = outputs
        .iter()
        .map(|p| {
            (
                p.name.clone(),
                match p.name.as_str() {
                    "rail" => format!("transition ≤ {bound} V"),
                    "loss" => "I²R under the saved constant-resistance assumption".into(),
                    _ => "integrated held power, observation uncertainty unspecified".into(),
                },
            )
        })
        .collect();
    let interface = Interface {
        alternative: mode.label().into(),
        inputs: vec![
            Port::new("supply", "V", "positive to return", Some("return")),
            Port::new("current", "A", "into load", Some("return")),
        ],
        outputs,
        timing: "held between ordered changes, integer ns".into(),
        allowed: vec![
            if response {
                "exact saved supply, current and times"
            } else {
                "finite DC operation, fixed resistance"
            }
            .into(),
        ],
        error_limits,
        provenance: source.into(),
        state_in: if circuit {
            "initial conditions or accumulated energies"
        } else {
            "supply, current, time, supplied and delivered energy"
        }
        .into(),
        state_out: if response {
            "no internal dissipation map. Replay or restart in detail"
        } else {
            "cumulative energies and applied signals"
        }
        .into(),
        cost: None,
    };
    interface.check().map_err(|e| e.to_string())?;
    Ok(interface)
}
impl Choice {
    fn resolve(r: &Request, c: &Config, p: &Plan) -> Result<Self, String> {
        let n = p
            .graph
            .nodes
            .iter()
            .find(|n| n.name == r.target)
            .ok_or("Choose a keyed loop of the saved assembly clock.")?;
        if !matches!(p.models.get(&n.device), Some(Model::Loop)) {
            return Err("Select a loop for electrical replacement. A physical group must retain a single shared solver.".into());
        }
        let mode = match r.action.as_str() {
            "equivalent" => Mode::Equivalent,
            "response" => Mode::Response,
            "replay" | "restart" | "detail" => Mode::Circuit,
            _ => return Err("Choose equivalent, response, replay, restart or detail.".into()),
        };
        let bound = forms::number(&r.tolerance)?;
        if bound < 0. {
            return Err("Use a nonnegative voltage error bound.".into());
        }
        let times = r
            .interval
            .split_whitespace()
            .map(str::parse::<u64>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "State whole nanoseconds.")?;
        let (start, end) = match times.as_slice() {
            _ if mode == Mode::Circuit => (0, c.until),
            [start] => (*start, c.until),
            [a, b] => (*a, *b),
            _ => {
                return Err(
                    "Enter a switch instant and an optional return to detail in ns.".into(),
                );
            }
        };
        if start >= end || end > c.until {
            return Err(format!(
                "Choose a nonempty interval within 0 to {} ns.",
                c.until
            ));
        }
        let mut consumers = Vec::new();
        for edge in &p.graph.edges {
            if edge.from.device == n.device {
                let reader = p
                    .graph
                    .nodes
                    .iter()
                    .find(|x| x.device == edge.to.device)
                    .ok_or("No matching reader.")?;
                consumers.push(Consumer::Device {
                    id: format!(
                        "{}.{}",
                        reader.name,
                        reader
                            .interface
                            .port(edge.to.port)
                            .ok_or("Missing reader port.")?
                            .name
                    ),
                    outputs: vec![p.name(n, edge.from.port)],
                });
            }
            if mode == Mode::Response && edge.to.device == n.device {
                return Err("A recorded response needs the exact saved supply and load. The assembly changes them through a wire.".into());
            }
        }
        consumers.push(Consumer::Experiment {
            id: r.clock.clone(),
            outputs: r.required.split_whitespace().map(str::to_owned).collect(),
        });
        let alternative = contract(
            mode,
            &format!("{} · {}", p.trace.metadata.source, p.graph.assembly),
            bound,
        )?;
        let lost = fidelity::demand(&consumers)
            .into_iter()
            .filter(|key| !alternative.answers(key))
            .collect::<Vec<_>>();
        if !lost.is_empty() {
            return Err(format!(
                "{} cannot supply {}. Keep detail, remove the dependent request or cancel.",
                mode.label(),
                lost.join(", ")
            ));
        }
        let mut unavailable = BTreeSet::new();
        for port in &n.interface.ports {
            let local = p.name(n, port.id);
            if matches!(
                local.as_str(),
                "select model" | "active model" | "network solves" | "switch error"
            ) {
                return Err(
                    "The simulation detail controls own model selection and diagnostics.".into(),
                );
            }
            if port.direction == Direction::Out && !alternative.answers(&local) {
                unavailable.insert(format!("{}.{}", n.name, port.name));
            }
        }
        let mut observations = Vec::new();
        if mode == Mode::Response {
            if p.trace.metadata.source != "recorded" {
                return Err("Use a retained observation CSV for a measured response.".into());
            }
            if end < c.until {
                return Err("This response has no map back to internal heat. Choose replay or restart for a fresh detailed run.".into());
            }
            let column = |name: &str| {
                p.trace
                    .columns
                    .iter()
                    .position(|x| x == name)
                    .ok_or_else(|| format!("Missing {name} column."))
            };
            let v = column("supply")?;
            let i = column("current")?;
            let l = column("load")?;
            observations = p
                .trace
                .rows
                .iter()
                .map(|(t, row)| Reading {
                    at: *t,
                    supply: row[v],
                    current: row[i],
                    load: row[l],
                })
                .collect();
        }
        let review=vec![
            format!("{} · explicit {} · {}–{} ns · assumed · {} Ω hypothetical loop",n.name,r.action,start,end,p.trace.metadata.assumptions["loop_ohm"]),
            alternative.text(),
            format!("Consumers · {}",consumers.iter().map(|c|format!("{} requires {}",c.id(),c.outputs().join(", "))).collect::<Vec<_>>().join(" · ")),
            match mode{
                Mode::Circuit=>"Retain detailed branch results. Start at zero from the saved model.".into(),
                Mode::Equivalent=>"No internal nodal solve or branch diagnostics while reduced. Restore accumulated energy directly.".into(),
                Mode::Response=>"No internal branch diagnostics, local heat, loss or dissipated energy after the switch. A return requires compatible input replay or explicit restart.".into(),
            },
            format!("External supply · {} · injected events · hypothetical material data · no hardware validation",p.trace.metadata.source),
        ];
        Ok(Self {
            target: n.device,
            key: n.name.clone(),
            mode,
            start,
            end,
            until: c.until,
            bound,
            observations,
            review,
            unavailable,
        })
    }
    pub fn adapter(&self, ohms: f64) -> Result<Box<dyn Stepping + Send>, String> {
        Ok(Box::new(Switchable::new(
            ohms,
            self.bound,
            self.observations.clone(),
        )?))
    }
    pub fn schedule(&self, r: &mut Launched) -> Result<(), String> {
        let domain = r.domains[&self.target];
        for (port, label) in [
            (ACTIVE, "active model"),
            (SOLVES, "network solves"),
            (10, "switch error V"),
        ] {
            r.authority
                .watch(domain, port, &format!("{} · {label}", self.key))
                .map_err(|e| e.to_string())?;
        }
        if self.mode == Mode::Circuit {
            return Ok(());
        }
        let source = r.authority.source("simulation detail");
        for (at, mode) in [(self.start, self.mode), (self.end, Mode::Circuit)] {
            if at < self.until {
                r.authority
                    .schedule(
                        at,
                        source,
                        domain,
                        SELECT,
                        Value::Int(mode as i64),
                        mode.label(),
                    )
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }
    pub fn diagnostic(&self, signal: &str) -> bool {
        signal.starts_with(&format!("{} · ", self.key))
    }
    pub fn withdrawn(&self, at: u64) -> std::collections::BTreeMap<String, u64> {
        self.unavailable.iter().filter(|key| self.lost(key, at))
            .map(|key| (key.clone(), self.start)).collect()
    }
    pub fn lost(&self, signal: &str, at: u64) -> bool {
        self.start <= at && at <= self.end && self.unavailable.contains(signal)
    }
    pub fn report(&self, r: &Launched) -> Result<Vec<String>, String> {
        let domain = r.domains[&self.target];
        let solver = r
            .authority
            .master()
            .domain(domain)
            .ok_or("Missing active solver.")?;
        let mut history = History::default();
        let mut changes = vec![(0, Mode::Circuit)];
        for a in r
            .authority
            .journal()
            .filter(|a| a.domain == domain && a.port == SELECT)
        {
            changes.push((
                a.stamp.time,
                if a.value == Value::Int(0) {
                    Mode::Circuit
                } else {
                    self.mode
                },
            ));
        }
        let mut lines = self.review.clone();
        lines.push(format!("Active code {} · 0 detailed, 1 equivalent, 2 recorded · {} network solves · largest rail mismatch {} V",solver.output(ACTIVE).ok_or("No active model.")?,solver.output(SOLVES).ok_or("Missing cost.")?,solver.output(10).ok_or("Missing transition error.")?));
        for (i, &(at, mode)) in changes.iter().enumerate() {
            let until = changes.get(i + 1).map_or(r.authority.now(), |x| x.0);
            if at >= until {
                continue;
            }
            for (output, _) in ALL {
                let kind = match mode {
                    Mode::Circuit => Answer::Computed,
                    Mode::Response if matches!(output, "loss" | "dissipated") => {
                        Answer::Unavailable
                    }
                    _ => Answer::Assumed,
                };
                history
                    .answer(output, (at, until), mode.label(), kind)
                    .map_err(|e| e.to_string())?;
            }
        }
        for a in history.answers {
            lines.push(format!(
                "{}–{} ns · {}.{} · {} · {:?}",
                a.interval.0, a.interval.1, self.key, a.output, a.alternative, a.kind
            ));
        }
        Ok(lines)
    }
}

struct Detail;
fn load(
    s: &Session,
    r: &Request,
    key: Option<&Key>,
) -> Result<(Config, Plan, Choice, Inputs), String> {
    let mut read = if let Some(key) = key {
        key.inputs(s, [])?
    } else {
        Inputs::default()
    };
    let base = Key::new(Native::KIND, &r.clock)?;
    let c = base.read::<Config>(s)?;
    read.add(s, &base.path())?;
    let p = Plan::read(s, &c, &mut read)?;
    let choice = Choice::resolve(r, &c, &p)?;
    Ok((c, p, choice, read))
}
impl Study<6> for Detail {
    type Config = Request;
    type Output = timeline::Results;
    const KIND: &'static str = "coupled-detail";
    const TITLE: &'static str = "Coupled detail";
    const BUDGET_MS: u64 = 30000;
    fn parse(&self, shared: &Shared, entry: [String; 6]) -> Result<Request, String> {
        let r = Request::read(entry);
        load(&shared.session.borrow(), &r, None)?;
        Ok(r)
    }
    fn fields(&self, r: &Request) -> [String; 6] {
        [
            r.clock.clone(),
            r.target.clone(),
            r.action.clone(),
            r.interval.clone(),
            r.tolerance.clone(),
            r.required.clone(),
        ]
    }
    fn prepare(&self, s: &Session, key: Key, r: Request) -> Result<Job, String> {
        let (c, p, choice, mut read) = load(s, &r, Some(&key))?;
        let base = Key::new(Native::KIND, &r.clock)?;
        let baseline = if r.action == "replay" {
            let prior = base
                .result::<timeline::Results>(s)
                .map_err(|e| format!("{e}. Restart explicitly to use the new sources."))?;
            read.add(s, &base.output())?;
            read.include(&prior.inputs)?;
            Some(prior.data)
        } else {
            None
        };
        Ok(Box::new(move || {
            let report = timeline::with_detail(p, &c, Some(&choice))?;
            if let Some(prior) = baseline {
                report.require_same(&prior)?
            }
            key.produce(read, "coupled-detail/1", report, vec![])
        }))
    }
    fn inspect(
        &self,
        s: &Session,
        r: &Request,
        f: &Field<timeline::Results>,
        q: &str,
    ) -> Result<String, String> {
        if q == "compare" {
            let baseline = Key::new(Native::KIND, &r.clock)?.result::<timeline::Results>(s)?;
            return f.data.compare(&baseline.data);
        }
        f.data.inspect(q)
    }
}

pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let form = forms::panel(
        w,
        body,
        view,
        Detail,
        &[
            "Review one Assembly clock loop. Save records this choice as assumed for this variant. No other occurrence changes. Run starts a private copy with one active solver.",
            "Use equivalent or response from the switch time. A second time returns the equivalent to detail. Use replay to require an exact detailed replay, restart to begin again or detail to keep the circuit.",
            "Request local outputs by name. Every connected reader remains active. Inspect detail, compare, changes, timing or incidents.",
        ],
        [
            ("Assembly clock variant", "first", 120.),
            ("Loop placement key", "", 125.),
            ("Use model", "equivalent", 120.),
            ("Switch · return ns", "500000000", 185.),
            ("Rail bound V", "0.001", 95.),
            ("Required outputs", "rail delivered", 230.),
        ],
        "detail",
    );
    let preview = w.signal(Arc::<str>::from(
        "Preview the replacement, lost outputs and conditions before accepting it.",
    ));
    let v = view.clone();
    look::button(w, form.section, "Preview coupled behavior", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open an assembly first.");
        };
        let request = Request::read(form.entries.map(|e| look::field_text(w, e).trim().into()));
        let text = load(&shared.session.borrow(), &request, None)
            .map(|(_, _, choice, _)| choice.review.join("\n"))
            .unwrap_or_else(|e| e);
        w.set(preview, Arc::from(text));
    });
    look::status(w, form.section, "Coupled behavior preview", move |w| {
        w.get(preview)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::{
        coupled::{Edge, Graph, NodeSpec, recipe::Stimulus},
        session::Seed,
    };
    use lince_kernel::ports::{Data, End, Interface as Device, Port as Signal};
    use std::collections::BTreeMap;
    #[test]
    fn hidden_heat_consumer_blocks_a_recorded_rail_but_keeps_the_equivalent_active() {
        let session = Session::new_project("Supply heat", Seed::Assembly)
            .unwrap()
            .0;
        let mut trace = Stimulus::default().input(&session).unwrap();
        trace.metadata.source = "recorded".into();
        let source = NodeSpec::new(
            DeviceId(2),
            "supply",
            Arc::new(
                Device::new(
                    "supply",
                    vec![
                        Signal::output(4, "loss", Data::real("W")),
                        Signal::output(5, "rail", Data::real("V")),
                    ],
                    &[],
                )
                .unwrap(),
            ),
            "dc",
        );
        let load = NodeSpec::new(
            DeviceId(4),
            "slab",
            Arc::new(
                Device::new(
                    "slab",
                    vec![
                        Signal::input(2, "heat", Data::real("W")),
                        Signal::output(1, "stored", Data::real("J")),
                    ],
                    &[],
                )
                .unwrap(),
            ),
            "thermal",
        );
        let graph = Graph {
            assembly: "v1".into(),
            nodes: vec![source, load],
            edges: vec![Edge::new(
                End {
                    device: DeviceId(2),
                    port: 4,
                },
                End {
                    device: DeviceId(4),
                    port: 2,
                },
                "W",
                0,
            )],
        };
        let p = Plan {
            graph,
            trace,
            names: BTreeMap::new(),
            models: BTreeMap::from([
                (DeviceId(2), Model::Loop),
                (DeviceId(4), Model::Slab([300., 10., 0.05, 2., 300.])),
            ]),
        };
        let c = Config {
            recipe: "fixture".into(),
            models: String::new(),
            ports: String::new(),
            events: String::new(),
            until: 1_000_000_000,
            boundary: 200,
            difference: 100,
            paced: false,
        };
        let mut request = Request::read(
            ["first", "supply", "response", "500000000", "0.001", "rail"].map(str::to_owned),
        );
        assert!(matches!(Choice::resolve(&request,&c,&p),Err(s) if s.contains("loss")));
        request.action = "equivalent".into();
        let policy = Choice::resolve(&request, &c, &p).unwrap();
        let report = timeline::with_detail(p, &c, Some(&policy)).unwrap();
        assert!(
            report
                .inspect("detail")
                .unwrap()
                .contains("500000000–1000000000 ns · supply.loss · algebraic equivalent")
        );
        assert!(
            report
                .inspect("summary")
                .unwrap()
                .contains("matched all events")
        );
    }
}
