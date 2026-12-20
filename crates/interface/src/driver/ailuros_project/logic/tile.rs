use super::*;
use lince_ailuros::processor::parallel::{self, Cost, Device, Engine, Policy, Profile};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Tile {
    study: String,
    vector: Device,
    array: Device,
    host_energy: String,
    basis: String,
}
#[derive(Serialize, Deserialize)]
struct ResultSet {
    summary: String,
    workload: Vec<Vector>,
    result: parallel::Comparison,
}
struct TileStudy;
fn numbers<T: std::str::FromStr, const N: usize>(line: &str) -> Result<[T; N], String> {
    line.split_whitespace()
        .map(|v| v.parse().map_err(|_| format!("Expected a number at {v}.")))
        .collect::<Result<Vec<_>, _>>()?
        .try_into()
        .map_err(|_| format!("Use exactly {N} numbers."))
}
fn device(vector: bool, layout: &str, cost: &str) -> Result<Device, String> {
    let (schedule, row) = layout
        .trim()
        .split_once(' ')
        .ok_or("Start the layout with round or oldest.")?;
    let policy = match schedule {
        "round" => Policy::RoundRobin,
        "oldest" => Policy::Oldest,
        _ => return Err("Choose round or oldest.".into()),
    };
    let [
        width,
        mhz,
        lanes,
        residents,
        banks,
        stride,
        shared_bytes,
        link_bytes,
        setup_cycles,
    ] = numbers(row)?;
    let [idle_mw, lane_pj, shared_pj, link_pj, issue_pj] = numbers(cost)?;
    let engine = if vector {
        Engine::Vector { vlen_bits: width }
    } else {
        Engine::Array { warp: width }
    };
    let d = Device {
        engine,
        mhz,
        lanes,
        residents,
        banks,
        stride,
        shared_bytes,
        link_bytes,
        setup_cycles,
        policy,
        energy: Cost {
            idle_mw,
            lane_pj,
            shared_pj,
            link_pj,
            issue_pj,
        },
    };
    d.group()?;
    Ok(d)
}
fn layout(d: Device) -> String {
    let policy = match d.policy {
        Policy::RoundRobin => "round",
        Policy::Oldest => "oldest",
    };
    let width = match d.engine {
        Engine::Vector { vlen_bits } => vlen_bits,
        Engine::Array { warp } => warp,
    };
    format!(
        "{policy} {width} {} {} {} {} {} {} {} {}",
        d.mhz,
        d.lanes,
        d.residents,
        d.banks,
        d.stride,
        d.shared_bytes,
        d.link_bytes,
        d.setup_cycles
    )
}
fn cost(d: Device) -> String {
    let e = d.energy;
    format!(
        "{} {} {} {} {}",
        e.idle_mw, e.lane_pj, e.shared_pj, e.link_pj, e.issue_pj
    )
}
fn measured(s: &Session, study: &Spec, id: &str, inputs: &mut Inputs) -> Result<String, String> {
    if id.is_empty() {
        return Ok("Purchased host energy remains unmeasured.".into());
    }
    let (power, q) = campaign::observation(s, id)?;
    let (tile, p) = campaign::observation(s, &study.run)?;
    if q.build != p.build
        || q.workload != p.workload
        || q.rule.quantity != study.boundary
        || power.duration_ns != tile.duration_ns
        || power.recorded != tile.recorded
    {
        return Err("Use a measurement with the same build, session, workload, duration and energy boundary as the pair8 observation.".into());
    }
    inputs.add(s, &campaign::Run::path(id))?;
    inputs.add(s, &campaign::Plan::path(&q.id))?;
    let [low, high] = lince_ailuros_project::logic::energy_interval(&power, &q.rule.unit)?;
    Ok(format!(
        "Purchased host {} · {} ns · measured {:.9}–{:.9} J · {} · {}",
        study.host, power.duration_ns, low, high, power.instrument, id
    ))
}
fn describe(p: &Profile, d: Device, pixel: usize) -> Result<String, String> {
    let g = p.group_at(pixel).ok_or("Choose a pixel within the tile.")?;
    let [link, issue, shared, lanes] = p.queue_cycles;
    let method = match d.engine {
        Engine::Vector { vlen_bits } => format!(
            "RVV 1.0 · VLEN {vlen_bits} · e8 m1 · vlseg2e8.v, vsaddu.vv, vse8.v · sticky vxsat {}",
            p.vxsat.unwrap_or(false)
        ),
        Engine::Array { warp } => {
            format!("GPU-style · {warp} threads per warp · widen, add and clamp")
        }
    };
    let result = p.values.get(pixel).ok_or("Missing tile sample.")?;
    let verdict = p.first_difference.map_or_else(
        || "within tolerance".into(),
        |n| format!("first difference at {n}"),
    );
    let mut lines = vec![
        format!(
            "{method} · {} physical lanes · {} resident groups · {:?}\n{} groups · {} saturated · {} · pixel {pixel} = {result}",
            d.lanes,
            p.residents,
            d.policy,
            p.groups.len(),
            p.saturated,
            verdict
        ),
        format!(
            "Elapsed {:.3} ns · {} cycles at {} MHz · {} bytes transferred\nLink {} cycles · shared memory {} · lane work {} · bank conflicts {} extra cycles",
            p.elapsed_ns,
            p.elapsed_cycles,
            d.mhz,
            p.bytes,
            p.link_cycles,
            p.shared_cycles,
            p.compute_cycles,
            p.bank_conflicts
        ),
        format!(
            "Summed waits per context · input {} · link {link} · issue {issue} · shared {shared} · lanes {lanes} cycles",
            p.slot_wait
        ),
        format!(
            "Estimated {:.3} nJ · idle {:.3} plus dynamic {:.3} · {:.3} nJ per pixel",
            p.energy_nj(),
            p.idle_nj,
            p.dynamic_nj,
            p.energy_nj() / p.values.len() as f64
        ),
        format!(
            "Slot {} · pixels {}–{} · ready cycle {} · {} local bank stalls",
            g.slot,
            g.first,
            g.first + g.count - 1,
            g.ready,
            g.conflicts
        ),
    ];
    for (name, [start, end]) in [
        "Transfer in",
        "Dispatch",
        "Read",
        "Execute",
        "Store",
        "Return",
    ]
    .into_iter()
    .zip(g.phases)
    {
        lines.push(format!("{name} · cycles {start}–{end}"))
    }
    Ok(lines.join("\n"))
}
impl Study<7> for TileStudy {
    type Config = Tile;
    type Output = ResultSet;
    const TITLE: &'static str = "Parallel tile";
    const KIND: &'static str = "tile";
    const BUDGET_MS: u64 = 20000;
    fn parse(
        &self,
        _: &Shared,
        [study, v, vc, g, gc, host_energy, basis]: [String; 7],
    ) -> Result<Tile, String> {
        campaign::label("basis of energy and clock assumptions", &basis)?;
        Ok(Tile {
            study,
            vector: device(true, &v, &vc)?,
            array: device(false, &g, &gc)?,
            host_energy,
            basis,
        })
    }
    fn fields(&self, c: &Tile) -> [String; 7] {
        [
            c.study.clone(),
            layout(c.vector),
            cost(c.vector),
            layout(c.array),
            cost(c.array),
            c.host_energy.clone(),
            c.basis.clone(),
        ]
    }
    fn prepare(&self, s: &Session, k: Key, c: Tile) -> Result<Job, String> {
        campaign::label("cost basis", &c.basis)?;
        let mut inputs = k.inputs(s, [])?;
        let key = Key::new(Native::KIND, &c.study)?;
        let spec = key.read::<Spec>(s)?;
        if spec.mode != "measured" {
            return Err("Choose a measured pair8 Logic study.".into());
        }
        let native = key.result::<Analysis>(s)?;
        inputs.include(&native.inputs)?;
        inputs.add(s, &key.output())?;
        let context = spec.paths(s, &mut inputs)?;
        let workload = spec.vectors(s)?;
        if native.data.report.vectors != workload {
            return Err("Refresh the logic comparison on this measured tile.".into());
        }
        let host = measured(s, &spec, &c.host_energy, &mut inputs)?;
        let summary = format!(
            "{context}\n{host}\n{} pairs · ±{} counts · native HDL {} mismatches · estimates use {}",
            workload.len(),
            spec.tolerance,
            native.data.report.failed,
            c.basis
        );
        Ok(Box::new(move || {
            let result = parallel::compare(&workload, spec.tolerance, c.vector, c.array)?;
            k.produce(
                inputs,
                "parallel-pair8/1",
                ResultSet {
                    summary,
                    workload,
                    result,
                },
                vec![],
            )
        }))
    }
    fn inspect(
        &self,
        _: &Session,
        c: &Tile,
        f: &Field<ResultSet>,
        q: &str,
    ) -> Result<String, String> {
        let i = q
            .parse::<usize>()
            .map_err(|_| "Inspect a zero-based pixel number.")?;
        let v = f
            .data
            .workload
            .get(i)
            .ok_or("Pixel outside the measured tile.")?;
        let r = &f.data.result;
        Ok(format!(
            "{}\nPixel {i} at {} ns · {} + {} · Rust {}\n{}\n{}\nArray minus vector · {:.3} ns · {:.3} nJ",
            f.data.summary,
            v.ns,
            v.pixel,
            v.bias,
            v.expected(),
            describe(&r.vector, c.vector, i)?,
            describe(&r.array, c.array, i)?,
            r.array.elapsed_ns - r.vector.elapsed_ns,
            r.array.energy_nj() - r.vector.energy_nj()
        ))
    }
}
pub(super) fn controls(w: &mut World, panel: NodeIdx, v: &Rc<Castle>) {
    section(
        w,
        panel,
        v,
        "Vector and GPU-style processing",
        |w, panel, v| {
            forms::panel(
                w,
                panel,
                v,
                TileStudy,
                &[
                    "Choose a saved Logic study run with measured pair8 samples. Inspect a pixel by zero-based index. Both kernels use its trace, tolerance and whole-module boundary.",
                    "Layouts use round or oldest scheduling, VLEN bits or warp threads, MHz, physical lanes, resident groups, shared banks, stride in words, shared bytes, link bytes per cycle and setup cycles per transfer.",
                    "Costs use idle mW and incremental pJ per pixel, shared access, link byte and issued operation. Defaults are illustrative. Record the basis of your estimates. Supply a host energy run for the same session to compare actual J or integrated W.",
                    "Transfers share a half-duplex link. Bank conflicts serialize lanes. Overlapping waits are reported as context totals. A dedicated accelerator remains an independent choice.",
                ],
                [
                    ("Logic study", "first", 120.),
                    ("Vector layout", "oldest 256 200 8 2 8 1 4096 8 10", 370.),
                    ("Vector costs", "50 1 2 10 5", 190.),
                    ("Array layout", "round 32 200 16 4 8 1 4096 8 10", 370.),
                    ("Array costs", "50 1 2 10 5", 190.),
                    ("Host energy run", "", 145.),
                    ("Assumptions", "Illustrative values", 265.),
                ],
                "0",
            );
        },
    )
}
