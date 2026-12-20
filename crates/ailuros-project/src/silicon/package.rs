//! Die contacts, package pins and the loaded board. The purchased computer
//! stays installed. Its observed peak demand is retained as a conservative
//! baseline, so this study never creates an observation of a fabricated chip.
use super::{
    geometry::Shape,
    jobs::timing::Path,
    layout::Layout,
    library::Technology,
    stream::Format,
    verification::{
        Report,
        power::{Budget, Heat},
    },
    *,
};
use crate::{
    check::Status,
    power::record::{self, PowerRecord},
};
use lince_ecad::kicad::{
    board::{BoardFile, PadRef},
    circuit::ProjectSheet,
};
use lince_kernel::ports::{Data, Direction, Kind};
use lince_network_solver::domains::Domain;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Bond {
    /// One-based index into this terminal's DEF contact rectangles.
    pub contact: usize,
    pub ball: String,
    pub terminal: String,
    pub board_net: String,
    /// Board and package time of flight beyond the SDC interface budget.
    pub delay_ns: [f64; 2],
    /// Lumped package and receiver capacitance, inclusive of the board.
    pub load_ff: f64,
    pub bond_ohm: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Bonds {
    pub module: String,
    pub package: String,
    pub revision: String,
    pub basis: String,
    pub pins: BTreeMap<String, Bond>,
    pub additional_skew_ns: f64,
    pub installed_k_per_w: f64,
    pub board_loop_ohm: f64,
    /// Measured intervals on the purchased configuration.
    pub pad_voltage_run: String,
    pub computer_current_run: String,
    pub ambient_run: String,
    pub recipient: String,
    pub accepted: BTreeSet<Format>,
}
impl Bonds {
    pub fn path(name: &str) -> Result<String, String> {
        campaign::name(name)?;
        Ok(format!("logic/{name}.bond.json"))
    }
    pub fn draft(module: &str, pins: &[String; 3], l: &Layout) -> Self {
        let ports = l
            .pins
            .keys()
            .map(|name| {
                let mut terminal = name.clone();
                for (i, net) in ["pixel", "bias", "result"].into_iter().enumerate() {
                    if let Some(n) = name
                        .strip_prefix(&format!("{net}["))
                        .and_then(|v| v.strip_suffix(']'))
                    {
                        terminal = format!("{}_{n}", pins[i]);
                    }
                }
                (
                    name.clone(),
                    Bond {
                        contact: 1,
                        ball: String::new(),
                        terminal,
                        board_net: String::new(),
                        delay_ns: [0., 0.],
                        load_ff: 0.,
                        bond_ohm: 0.,
                    },
                )
            })
            .collect();
        Self {
            module: module.into(),
            package: String::new(),
            revision: String::new(),
            basis: String::new(),
            pins: ports,
            additional_skew_ns: 0.,
            installed_k_per_w: 0.,
            board_loop_ohm: 0.,
            pad_voltage_run: String::new(),
            computer_current_run: String::new(),
            ambient_run: String::new(),
            recipient: String::new(),
            accepted: BTreeSet::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connection {
    pub die: Shape,
    pub terminal: String,
    pub ball: String,
    pub sheet: String,
    pub symbol: String,
    pub reference: String,
    pub board: String,
    pub footprint: String,
    pub pad_nm: [i64; 2],
    pub net: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Computer {
    pub measured: String,
    pub configuration: String,
    pub revision: String,
    pub workload: String,
    pub contacts: BTreeMap<String, Connection>,
    pub pad_volts: [f64; 2],
    pub current_a: [f64; 2],
    pub ambient_c: [f64; 2],
    pub max_amps: f64,
    pub min_volts: f64,
    pub limit_warning: Option<String>,
    pub bonds: Bonds,
    pub loop_ohm: f64,
}
fn observed(
    s: &Session,
    v: &mut Versions,
    base: &campaign::Plan,
    id: &str,
    unit: &str,
    quantity: &str,
) -> Result<[f64; 2], String> {
    let (r, p) = campaign::observation(s, id)?;
    if p.build != base.build
        || p.workload != base.workload
        || p.mode != base.mode
        || p.surface != base.surface
        || p.rule.unit != unit
        || p.rule.quantity != quantity
        || campaign::decide(&p, Some(&r)).status != Status::Passed
    {
        return Err(format!(
            "Use a passing {quantity} observation in {unit} for {} on {} in the same mode and environment.",
            base.workload, base.build.configuration
        ));
    }
    v.add(s, &campaign::Run::path(id))?;
    v.add(s, &campaign::Plan::path(&p.id))?;
    let mut interval = [f64::INFINITY, f64::NEG_INFINITY];
    for x in r.trace {
        interval[0] = interval[0].min(x.value - x.error);
        interval[1] = interval[1].max(x.value + x.error);
    }
    if interval.iter().any(|n| !n.is_finite()) {
        return Err(format!("No finite measured interval for {id}."));
    }
    Ok(interval)
}
impl Computer {
    pub fn read(
        s: &Session,
        v: &mut Versions,
        name: &str,
        module: &str,
        run: &str,
        l: &Layout,
        t: &Technology,
    ) -> Result<Self, String> {
        let file = Bonds::path(name)?;
        v.add(s, &file)?;
        let b: Bonds = decode(text(s, &file)?.as_bytes())?;
        for (key, value) in [
            ("package", &b.package),
            ("revision", &b.revision),
            ("delay, supply and cooling basis", &b.basis),
            ("recipient", &b.recipient),
        ] {
            campaign::label(key, value)?;
        }
        if b.module != module
            || b.pins.keys().ne(l.pins.keys())
            || b.accepted.is_empty()
            || !(0.0..=1e6).contains(&b.additional_skew_ns)
            || !(1e-8..=1e5).contains(&b.board_loop_ohm)
            || !(0.001..=1e6).contains(&b.installed_k_per_w)
        {
            return Err("Match the measured module and every die contact. State the package delays, cooling path, board resistance and accepted formats.".into());
        }
        let r = &t.kit.routing;
        let expected = ["pixel", "bias", "result"]
            .into_iter()
            .flat_map(|bus| (0..8).map(move |n| format!("{bus}[{n}]")))
            .chain(["clk".into(), r.power.clone(), r.ground.clone()])
            .collect::<BTreeSet<_>>();
        if b.pins.keys().ne(expected.iter()) {
            return Err(format!(
                "Route all 24 data pins, clk, {} and {} to the package.",
                r.power, r.ground
            ));
        }
        for (p, m) in s.sources() {
            if m.role != Role::Derived
                && [
                    "electronics/",
                    "assembly/",
                    "bench/",
                    "firmware/",
                    "mechanical/",
                    "materials/",
                ]
                .iter()
                .any(|prefix| p.starts_with(prefix))
            {
                v.add(s, p)?;
            }
        }
        let ends = s.endpoints().map_err(|e| e.to_string())?;
        let files = s
            .sources()
            .iter()
            .filter_map(|(p, m)| {
                p.strip_prefix("electronics/")
                    .map(|f| (f.to_owned(), m.bytes.clone()))
            })
            .collect();
        let project = ProjectSheet::read(&files)?;
        let graph = project.graph();
        let mut sheet_nets = BTreeSet::new();
        let mut terminals = BTreeSet::new();
        let mut balls = BTreeSet::new();
        let mut names = BTreeSet::new();
        let mut device = None;
        let mut pcb = None;
        let mut contacts = BTreeMap::new();
        for (id, p) in &b.pins {
            let pin = &l.pins[id];
            let shape = pin
                .contacts
                .get(p.contact.checked_sub(1).ok_or("Contacts start at 1.")?)
                .ok_or_else(|| format!("No contact {} on {id}.", p.contact))?;
            let power = id == &r.power || id == &r.ground;
            let output = id.starts_with("result[");
            for name in [&p.board_net, &p.terminal, &p.ball] {
                campaign::label(id, name)?
            }
            if pin.net != *id
                || !terminals.insert(&p.terminal)
                || !balls.insert(&p.ball)
                || !names.insert(&p.board_net)
                || !(0.0..=p.delay_ns[1]).contains(&p.delay_ns[0])
                || !(0.0..=1e6).contains(&p.delay_ns[1])
                || !(0.0..=1e7).contains(&p.load_ff)
                || !(0.0..=1e5).contains(&p.bond_ohm)
                || (power && p.bond_ohm == 0.)
                || (!power && p.delay_ns[1] == 0.)
                || (output && p.load_ff == 0.)
            {
                return Err(format!(
                    "Review {id} identity, unique package pin and net, delay bounds, output load and rail resistance."
                ));
            }
            let e = ends
                .get(module, &p.terminal)
                .ok_or_else(|| format!("Bind {module}.{} to {id}.", p.terminal))?;
            let (kind, dir) = if power {
                (Kind::Terminal(Domain::Electrical), Direction::Terminal)
            } else {
                (
                    Kind::Signal(Data::Bool),
                    if output {
                        Direction::Out
                    } else {
                        Direction::In
                    },
                )
            };
            if e.kernel.kind != kind || e.kernel.direction != dir {
                return Err(format!("{id} needs a {dir} {}.", kind.name()));
            }
            let sheet = e
                .sheet
                .found()
                .ok_or_else(|| format!("No schematic pin for {id}."))?;
            let pads = e
                .pads
                .found()
                .ok_or_else(|| format!("No board pads for {id}."))?;
            let identity = (
                &pads.board,
                &pads.footprint_uuid,
                &sheet.reference,
                &sheet.sheet_path,
                &sheet.symbol_uuid,
            );
            if device.get_or_insert(identity) != &identity
                || sheet.pin != p.ball
                || pads.pads.len() != 1
                || pads.pads[0] != p.ball
            {
                return Err(format!(
                    "Resolve {id} to one matching package pin and pad on the same device."
                ));
            }
            let net_pin = project.terminal(&format!("{}.{}", sheet.reference, p.ball))?;
            let group = graph
                .group_of(net_pin)
                .ok_or_else(|| format!("Open sheet pin {id}."))?;
            if net_pin.symbol != sheet.symbol_uuid
                || net_pin.path != sheet.sheet_path
                || !sheet_nets.insert(group)
                || graph
                    .net_names
                    .get(&group)
                    .is_none_or(|n| !n.contains(&p.board_net))
            {
                return Err(format!(
                    "Resolve {id} to its own named sheet net {}.",
                    p.board_net
                ));
            }
            if pcb.is_none() {
                let path = format!("electronics/{}", pads.board);
                v.add(s, &path)?;
                let board = BoardFile::parse(&path, s.bytes_of(&path).ok_or("No board file.")?)?;
                let islands = board.islands()?;
                pcb = Some((board, islands))
            }
            let (board, islands) = pcb.as_ref().ok_or("No copper.")?;
            let pad = PadRef {
                footprint: pads.footprint_uuid.clone(),
                pad: p.ball.clone(),
            };
            let place = board
                .placement(&pad.footprint)
                .ok_or("Replace missing footprint.")?;
            if board.cross_probe(pad.clone()).as_ref() != Some(net_pin)
                || place.reference() != Some(sheet.reference.as_str())
                || place.nets.get(&p.ball) != Some(&p.board_net)
            {
                return Err(format!("Board pad {} and sheet disagree at {id}.", p.ball));
            }
            let mut same = islands.iter().filter(|i| i.nets.contains(&p.board_net));
            if same.next().is_none_or(|i| {
                i.nets.len() != 1
                    || !i.pads.contains(&pad)
                    || !i.pads.iter().any(|p| p.footprint != pad.footprint)
            }) || same.next().is_some()
            {
                return Err(format!(
                    "Repair open, shorted or split copper for {} at {id}.",
                    p.board_net
                ));
            }
            contacts.insert(
                id.clone(),
                Connection {
                    die: shape.clone(),
                    terminal: p.terminal.clone(),
                    ball: p.ball.clone(),
                    sheet: sheet.sheet_path.clone(),
                    symbol: sheet.symbol_uuid.clone(),
                    reference: sheet.reference.clone(),
                    board: pads.board.clone(),
                    footprint: pad.footprint.clone(),
                    pad_nm: board.pad_position(&pad).ok_or("No pad geometry.")?,
                    net: p.board_net.clone(),
                },
            );
        }
        let part = &contacts[&r.power].reference;
        let power = PowerRecord::read(s.bytes_of(record::PATH)).map_err(|e| e.to_string())?;
        let load = power
            .load_of(part)
            .ok_or_else(|| format!("Declare the supply and return of {part}."))?;
        if load.supply.part != *part
            || load.ret.part != *part
            || load.supply.pin != b.pins[&r.power].ball
            || load.ret.pin != b.pins[&r.ground].ball
        {
            return Err("Supply or return differs between Power and the package.".into());
        }
        let (_, base) = campaign::observation(s, run)?;
        base.build.current(s)?;
        v.add(s, &campaign::Run::path(run))?;
        v.add(s, &campaign::Plan::path(&base.id))?;
        for path in base.build.inputs.keys() {
            v.add(s, path)?
        }
        let pad_volts = observed(
            s,
            v,
            &base,
            &b.pad_voltage_run,
            "V",
            &format!("{part} pad voltage"),
        )?;
        let current_a = observed(
            s,
            v,
            &base,
            &b.computer_current_run,
            "A",
            "computer current",
        )?;
        let ambient_c = observed(
            s,
            v,
            &base,
            &b.ambient_run,
            "°C",
            &format!("{part} local ambient"),
        )?;
        if pad_volts[0] <= 0. || current_a[1] <= 0. || ambient_c[0] < -100. || ambient_c[1] > 300. {
            return Err("Review voltage, current and local temperature intervals.".into());
        }
        let supply = power
            .supply
            .as_ref()
            .ok_or("Declare the computer supply.")?;
        let limit = supply
            .max_amps
            .as_ref()
            .ok_or("Rate the shared supply in amperes.")?;
        let mut max_amps = f64::INFINITY;
        let mut limit_warning = None;
        // Piecewise linear derating has its extrema at an end or a knot.
        let temps = ambient_c.into_iter().chain(
            limit
                .temperature
                .iter()
                .flat_map(|t| t.points.iter().map(|p| p.celsius))
                .filter(|x| (ambient_c[0]..=ambient_c[1]).contains(x)),
        );
        for temp in temps {
            let (a, warning) = limit.at(Some(temp), "computer supply")?;
            max_amps = max_amps.min(a);
            if warning.is_some() {
                limit_warning = warning
            }
        }
        if !max_amps.is_finite() || max_amps <= 0. {
            return Err("Missing current capacity at temperature.".into());
        }
        Ok(Self {
            measured: run.into(),
            configuration: base.build.configuration,
            revision: base.build.revision,
            workload: base.workload,
            contacts,
            pad_volts,
            current_a,
            ambient_c,
            max_amps,
            limit_warning,
            min_volts: load.min_volts.unwrap_or(0.).max(t.kit.voltage[0]),
            loop_ohm: b.board_loop_ohm + b.pins[&r.power].bond_ohm + b.pins[&r.ground].bond_ohm,
            bonds: b,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Margin {
    pub start: String,
    pub end: String,
    pub line: usize,
    pub die_ns: f64,
    pub installed_ns: f64,
}
fn margin(
    p: &Path,
    setup: bool,
    clock: [f64; 2],
    pins: &BTreeMap<String, Bond>,
    skew: f64,
) -> Margin {
    // Launch at the board for an input, capture at the board for an
    // output. Internal launch and capture share a clock entry delay.
    let i = usize::from(setup);
    let change = if let Some(pin) = pins.get(&p.start) {
        pin.delay_ns[i] - clock[1 - i]
    } else if let Some(pin) = pins.get(&p.end) {
        clock[i] + pin.delay_ns[i]
    } else {
        0.
    };
    Margin {
        start: p.start.clone(),
        end: p.end.clone(),
        line: p.line,
        die_ns: p.slack_ns,
        installed_ns: p.slack_ns - skew + if setup { -change } else { change },
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Corner {
    pub name: String,
    pub heat: Heat,
    pub setup: Vec<Margin>,
    pub hold: Vec<Margin>,
    pub added_amps: f64,
    pub current_margin_a: f64,
    pub die_min_v: f64,
    pub low_margin_v: f64,
    pub high_margin_v: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Assessment {
    pub system: Computer,
    pub corners: Vec<Corner>,
    pub problems: Vec<String>,
}
impl Computer {
    pub fn assess(
        self,
        report: &Report,
        t: &Technology,
        period_ns: f64,
        mut b: Budget,
    ) -> Result<Assessment, String> {
        let mut problems = vec![];
        if !report.passed() {
            return Err("Resolve the physical verification findings first.".into());
        }
        if let Some(issue) = &self.limit_warning {
            problems.push(issue.clone())
        }
        let activity = report
            .activity
            .as_ref()
            .ok_or("Record a switching trace first.")?;
        let mut corners = vec![];
        let pins = &self.bonds.pins;
        let clock = pins.get("clk").ok_or("Bind the clock.")?.delay_ns;
        for (name, pin) in pins {
            if name.starts_with("result[") && pin.load_ff > b.output_load_ff {
                problems.push(format!(
                    "{name} drives {} fF. Recompute with at least this load.",
                    pin.load_ff
                ))
            }
        }
        b.ambient_c = self.ambient_c[1];
        b.k_per_w = self.bonds.installed_k_per_w;
        let min = report
            .corners
            .iter()
            .map(|p| p.point.voltage)
            .fold(f64::INFINITY, f64::min)
            .max(self.min_volts);
        let max = report
            .corners
            .iter()
            .map(|p| p.point.voltage)
            .fold(f64::NEG_INFINITY, f64::max)
            .min(t.kit.voltage[1]);
        let hot = report
            .corners
            .iter()
            .map(|p| p.point.temperature_c)
            .fold(f64::NEG_INFINITY, f64::max);
        let cold = report
            .corners
            .iter()
            .map(|p| p.point.temperature_c)
            .fold(f64::INFINITY, f64::min);
        if self.ambient_c[0] < cold.max(t.kit.temperature_c[0]) {
            problems.push(
                "The cold end of the measured interval falls below the timing corners.".into(),
            )
        }
        for x in &report.corners {
            let name = &x.point.corner;
            let heat = activity.solve(
                &t.models,
                &x.point,
                period_ns,
                b,
                hot.min(t.kit.temperature_c[1]),
            )?;
            let added_amps = heat.reserved_mw * 1e-3 / min;
            let current_margin_a = self.max_amps - self.current_a[1] - added_amps;
            let die_min_v = self.pad_volts[0] - self.loop_ohm * added_amps;
            let low_margin_v = die_min_v - min;
            let high_margin_v = max - self.pad_volts[1];
            let mut adjust = |paths: &[Path], setup| {
                let mut paths = paths
                    .iter()
                    .map(|p| margin(p, setup, clock, pins, self.bonds.additional_skew_ns))
                    .collect::<Vec<_>>();
                paths.sort_by(|a, b| a.installed_ns.total_cmp(&b.installed_ns));
                for p in &paths {
                    if !p.installed_ns.is_finite() || p.installed_ns < 0. {
                        problems.push(format!(
                            "{name} {} · {} → {} at line {} · {} ns.",
                            if setup { "setup" } else { "hold" },
                            p.start,
                            p.end,
                            p.line,
                            p.installed_ns
                        ))
                    }
                }
                paths
            };
            let setup = adjust(&x.timing.setup, true);
            let hold = adjust(&x.timing.hold, false);
            for (label, value) in [
                ("supply A", current_margin_a),
                ("low V", low_margin_v),
                ("high V", high_margin_v),
                ("junction °C", heat.thermal_margin_c),
                ("power mW", heat.power_margin_mw),
            ] {
                if !value.is_finite() || value < 0. {
                    problems.push(format!("{name} · {label} margin {value}."))
                }
            }
            corners.push(Corner {
                name: name.clone(),
                heat,
                added_amps,
                current_margin_a,
                die_min_v,
                low_margin_v,
                high_margin_v,
                setup,
                hold,
            });
        }
        Ok(Assessment {
            system: self,
            corners,
            problems,
        })
    }
}
impl Assessment {
    pub fn summary(&self) -> String {
        let s = &self.system;
        let mut lines = vec![
            format!(
                "{} · {} on {} · {} · revision {}",
                s.bonds.package, s.bonds.revision, s.configuration, s.workload, s.revision
            ),
            format!(
                "{} V {:?} · {} A {:?} · {} °C {:?}",
                s.bonds.pad_voltage_run,
                s.pad_volts,
                s.bonds.computer_current_run,
                s.current_a,
                s.bonds.ambient_run,
                s.ambient_c
            ),
            format!(
                "{} · peak includes the entire purchased load plus the estimated die. Board and package add delay beyond SDC, installed cooling replaces the fixture. Physical qualification remains open.",
                s.bonds.basis
            ),
        ];
        for c in &self.corners {
            let worst = |paths: &[Margin]| {
                paths
                    .first()
                    .map(|p| {
                        format!(
                            "{:.5} ns {} → {} line {}",
                            p.installed_ns, p.start, p.end, p.line
                        )
                    })
                    .unwrap_or_else(|| "missing".into())
            };
            lines.push(format!("{} · setup {} · hold {} · {:.3} mW · {:.3} °C · margin {:.3} °C · {:.5} V on die · +{:.5} A · margins {:.5} A / low {:.5} V / high {:.5} V",c.name,worst(&c.setup),worst(&c.hold),c.heat.reserved_mw,c.heat.junction_c,c.heat.thermal_margin_c,c.die_min_v,c.added_amps,c.current_margin_a,c.low_margin_v,c.high_margin_v))
        }
        lines.extend(self.problems.iter().cloned());
        lines.join("\n")
    }
    pub fn contacts(&self, filter: &str) -> Result<String, String> {
        let mut out = Vec::new();
        for (name, c) in &self.system.contacts {
            let b = &self.system.bonds.pins[name];
            let line = format!(
                "{name} · {} {:?}–{:?} nm → {} {}.{} · {} {}.{} → {} · {} at {:?} nm · {} · {:?} ns, {} fF, {} Ω",
                c.die.layer,
                c.die.rect.lo,
                c.die.rect.hi,
                c.ball,
                self.system.bonds.module,
                c.terminal,
                c.sheet,
                c.reference,
                c.ball,
                c.board,
                c.footprint,
                c.pad_nm,
                c.net,
                b.delay_ns,
                b.load_ff,
                b.bond_ohm
            );
            if line.contains(filter) {
                out.push(line)
            }
        }
        if out.is_empty() {
            return Err("Choose a die pin, package number, board pad or net.".into());
        }
        Ok(out.join("\n"))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clock_and_board_delays_follow_the_capture_end() {
        let pin = Bond {
            contact: 1,
            ball: "A1".into(),
            terminal: "d".into(),
            board_net: "data".into(),
            delay_ns: [1., 3.],
            load_ff: 10.,
            bond_ohm: 0.,
        };
        let pins = BTreeMap::from([("d".to_owned(), pin)]);
        let mut p = Path {
            start: "d".into(),
            end: "reg".into(),
            slack_ns: 4.,
            line: 10,
            met: true,
        };
        let slack = |p: &Path, setup| margin(p, setup, [1., 2.], &pins, 0.5).installed_ns;
        assert_eq!(slack(&p, true), 1.5);
        assert_eq!(slack(&p, false), 2.5);
        std::mem::swap(&mut p.start, &mut p.end);
        assert_eq!(slack(&p, true), -1.5);
        assert_eq!(slack(&p, false), 5.5);
    }
}
