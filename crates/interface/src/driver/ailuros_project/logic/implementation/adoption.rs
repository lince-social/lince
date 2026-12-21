//! A repeat uses only the saved design, constraints and verified local
//! providers in fresh confined invocations. Operator evidence is separate.
use super::*;
use lince_ailuros_project::logic::{self as policy, Choice, Programming, Rebuild};

pub(in crate::driver::ailuros_project::logic) fn rebuild(
    s: &Session,
    id: String,
    mut select: impl FnMut(&'static str) -> Result<External, String>,
) -> Result<Job, String> {
    let k = Key::new(Native::KIND, &id)?;
    let c = k.read::<Spec>(s)?;
    let mut inputs = k.inputs(s, [])?;
    let route = read(s, &id)?;
    let pc = constraints(s, &id, &mut inputs)?;
    let registered = pc.registered();
    let raw = design(s, &c.source)?;
    let listing = listing(&c, &raw, registered)?;
    if route.target != fpga::TARGET
        || pc.mhz != route.mhz
        || route.registered != registered
        || route.margin_ns.is_none_or(|v| v < 0.)
        || !route.crossings.is_empty()
    {
        return Err(
            "Revisit target, constraints, timing slack and clock crossings before rebuilding."
                .into(),
        );
    }
    let reference = k.result::<Analysis>(s)?;
    if reference.data.report.failed != 0 || reference.data.report.vectors != c.vectors(s)? {
        return Err("Resolve native comparison differences.".into());
    }
    inputs.include(&reference.inputs)?;
    inputs.add(s, &k.output())?;
    for phase in ["elaboration", "icarus", "synthesis", "routing", "bitstream"] {
        Receipt::read(s, &id, phase)?.carry(s, &mut inputs)?;
    }
    if registered {
        Receipt::read(s, &id, "registered")?.carry(s, &mut inputs)?
    }
    for name in ["elaborated.sv.txt", "synthesis.sv.txt"]
        .into_iter()
        .chain(registered.then_some("registered.sv.txt"))
    {
        if bytes(s, &id, name)? != listing {
            return Err(format!("Refresh {name} on this target."));
        }
    }
    let original = bytes(s, &id, "design.bin")?;
    let pins = pc.tool_input();
    if pins != bytes(s, &id, "applied.pcf.txt")? {
        return Err("Reapply the updated package pins.".into());
    }
    let synth = select("yosys.synthesize")?;
    let place = select("nextpnr.ice40")?;
    let pack = select("icepack.bitstream")?;
    for (stage, tool) in [
        ("synthesis", &synth),
        ("routing", &place),
        ("bitstream", &pack),
    ] {
        if Receipt::read(s, &id, stage)?.producer != tool.pin() {
            return Err(format!(
                "The {stage} provider changed. Refresh its evidence first."
            ));
        }
    }
    let producer = format!(
        "offline-ice40/1 · {} · {} · {}",
        synth.pin(),
        place.pin(),
        pack.pin()
    );
    Ok(Box::new(move || {
        let cells = synth.ice40_library()?;
        let tools = BTreeMap::from([
            ("cells".to_string(), cells.clone()),
            ("synthesis".into(), synth.fingerprint()?),
            ("placement".into(), place.fingerprint()?),
            ("routing".into(), place.fingerprint()?),
            ("bitstream".into(), pack.fingerprint()?),
        ]);
        let net = synth
            .run(vec![("design.sv", listing)], BTreeMap::new())?
            .remove("netlist.json")
            .ok_or("Missing repeat netlist.")?;
        if synth.ice40_library()? != cells {
            return Err("Technology files changed during the run.".into());
        }
        let rate = pc.mhz.to_string();
        let mut route = place.run(
            vec![("netlist.json", net), ("io.pcf", pins)],
            BTreeMap::from([("MHz", rate.as_str())]),
        )?;
        let asc = route.remove("routed.asc").ok_or("Missing repeat route.")?;
        let timing = route
            .remove("timing.json")
            .ok_or("Missing repeat timing.")?;
        let clocks = fpga::timing(&timing)?;
        let margin = clocks.margin(pc.mhz)?;
        let config = pack
            .run(vec![("routed.asc", asc)], BTreeMap::new())?
            .remove("design.bin")
            .ok_or("Missing repeated image.")?;
        let same = config == original;
        let passed = same && margin >= 0. && clocks.frequencies.len() == usize::from(registered);
        let record = Rebuild {
            study: id.clone(),
            source: sha256_hex(raw.as_bytes()),
            image: sha256_hex(&config),
            target: fpga::TARGET.into(),
            tools,
        };
        let facts = format!(
            "Offline synthesis, placement, routing and conversion · exact image {same} · margin {margin:.3} ns\n{} · image {}\nCore {}\n{}",
            record.target,
            record.image,
            record.source,
            record
                .tools
                .iter()
                .map(|(step, hash)| format!("fpga.{id}.{step} · {hash}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        let record = serde_json::to_vec_pretty(&record).map_err(|e| e.to_string())?;
        Receipt::publish(
            &id,
            "rebuild",
            producer,
            inputs,
            facts,
            passed,
            vec![("rebuild.json", record), ("rebuild-timing.json", timing)],
        )
    }))
}

pub(in crate::driver::ailuros_project::logic) fn choice(
    s: &Session, id: String, observation: String,
) -> Result<(Choice, String), String> {
    let k = Key::new(Native::KIND, &id)?;
    let c = k.read::<Spec>(s)?;
    let mut inputs = k.inputs(s, [])?;
    c.paths(s, &mut inputs)?;
    let route = read(s, &id)?;
    if !route.gaps().is_empty() {
        return Err(route.gaps().join("\n"));
    }
    let pc = constraints(s, &id, &mut inputs)?;
    let current = pc.bridge(s, &c, &mut inputs)?;
    if !current.gaps.is_empty() || current.mapping != route.bridge.mapping {
        return Err("Resolve and reroute the changed package connections.".into());
    }
    let proof = Receipt::read(s, &id, "rebuild")?;
    proof.carry(s, &mut inputs)?;
    let obs = Programming::read(s, &observation)?;
    for member in [
        policy::INVENTORY.into(),
        policy::DECISIONS.into(),
        Programming::path(&observation),
    ] {
        inputs.add(s, &member)?
    }
    let (tile, _) = campaign::observation(s, &obs.tile_run)?;
    let (power, q) = campaign::observation(s, &obs.energy_run)?;
    for r in [&tile, &power] {
        inputs.add(s, &campaign::Run::path(&r.id))?;
        inputs.add(s, &campaign::Plan::path(&r.plan.id))?;
    }
    let result = Choice {
        schema: policy::CHOICE.into(),
        study: id,
        required: true,
        observation,
        digests: inputs.0,
    };
    let steps = result.review(s)?;
    let [low, high] = policy::energy_interval(&power, &q.rule.unit)?;
    let summary = format!(
        "Board {} · {} exact stimuli · {} ns including transfers · {:.9}–{:.9} J at {}\n{}\nProgramming observed by {} at {} · {}",
        obs.serial,
        tile.trace.len(),
        tile.duration_ns,
        low,
        high,
        c.boundary,
        steps.join("\n"),
        obs.operator,
        obs.recorded,
        obs.method
    );
    Ok((result, summary))
}

pub(super) fn controls(w: &mut World, panel: NodeIdx, v: &Rc<Castle>, form: forms::Form<10>) {
    section(w, panel, v, "Device adoption", move |w, panel, v| {
        caption(
            w,
            panel,
            "Repeat the current implementation offline. Use Dependencies to declare every required item. Affects uses fpga.<study>.<step> for core, device, cells, synthesis, placement, routing, bitstream and programming. Use iCE40HX8K-CT256 as the device revision. Pin tool and technology digests from the repeat.",
        );
        let row = look::wrap_row(w, panel);
        let view = v.clone();
        look::button(w, row, "Repeat offline implementation", move |w| {
            let Some(shared) = view.shared(w) else {
                return view.say(w, "Open the project first.");
            };
            let id = string(w, form.id);
            let task = rebuild(&shared.session.borrow(), id, |adapter| External::select(w, adapter));
            match task {
                Err(e) => view.say(w, e),
                Ok(job) => {
                    studies::jobs::submit(w, &view, &shared, "Offline rebuild", 900_000, job)
                }
            }
        });
        show(w, panel, v, "Independent rebuild", move |w, s| {
            Ok(Receipt::read(s, &string(w, form.id), "rebuild")?.summary(s))
        });
        caption(
            w,
            panel,
            "Record a completed physical operation only. These controls never program hardware. Give the programmer inventory ID, hashes for the tool, image and device readback, and offline or service for the actual procedure. A readback mismatch is kept as evidence.",
        );
        caption(
            w,
            panel,
            "Use acceptance observations of the same workload and board session. Each pair24 value packs the pixel, bias and physical result from high to low. Include transfers and measure W over the full session or total J at its end. Name the measured quantity with the Logic study energy boundary.",
        );
        let f = fields(
            w,
            panel,
            [
                ("Observation", "", 135.),
                ("Operator", "", 150.),
                ("When", "", 180.),
                ("Board serial", "", 150.),
                ("Programmer ID", "", 135.),
                ("Programmer SHA-256", "", 290.),
                ("Intended image SHA-256", "", 290.),
                ("Readback SHA-256", "", 290.),
                ("Access", "", 100.),
                ("Method and verification", "", 320.),
                ("Pair24 run", "", 135.),
                ("Energy run", "", 135.),
            ],
        );
        let row = look::wrap_row(w, panel);
        action(w, row, v, "Record programming observation", move |w, s| {
            let [
                id,
                operator,
                recorded,
                serial,
                programmer,
                programmer_sha256,
                image_sha256,
                readback_sha256,
                access,
                method,
                tile_run,
                energy_run,
            ] = values(w, f);
            let offline = match access.as_str() {
                "offline" => true,
                "service" => false,
                _ => return Err("Specify offline or service access.".into()),
            };
            let obs = Programming {
                id,
                study: string(w, form.id),
                operator,
                recorded,
                serial,
                programmer,
                programmer_sha256,
                image_sha256,
                readback_sha256,
                offline,
                method,
                tile_run,
                energy_run,
            };
            obs.keep(s)?;
            Ok(format!(
                "Saved observation {}. No programming permission was stored.",
                obs.id
            ))
        });
        show(w, panel, v, "Physical observation", move |w, s| {
            let obs = Programming::read(s, &string(w, f[0]))?;
            Ok(format!(
                "{} · {} · {} · {}\n{} · programmer {} · offline {} · readback matches {}\n{} · {}",
                obs.study,
                obs.serial,
                obs.operator,
                obs.recorded,
                obs.method,
                obs.programmer,
                obs.offline,
                obs.image_sha256 == obs.readback_sha256,
                obs.tile_run,
                obs.energy_run
            ))
        });
        show(w, panel, v, "Adoption review", move |w, s| {
            choice(s, string(w, form.id), string(w, f[0])).map(|(_, words)| words)
        });
        let row = look::wrap_row(w, panel);
        action(w, row, v, "Require reviewed implementation", move |w, s| {
            let (selected, details) = choice(s, string(w, form.id), string(w, f[0]))?;
            selected.edit(s)?;
            Ok(format!(
                "Required choice recorded. The purchased reference remains available.\n{details}"
            ))
        });
        action(w, row, v, "Keep experimental", move |w, s| {
            Choice {
                schema: policy::CHOICE.into(),
                study: string(w, form.id),
                required: false,
                observation: String::new(),
                digests: BTreeMap::new(),
            }
            .edit(s)?;
            Ok("Experimental. The purchased reference stays selected.".into())
        });
        show(w, panel, v, "Saved requirement", move |w, s| {
            let id = string(w, form.id);
            studies::name(&id)?;
            let Some(bytes) = s.bytes_of(&Choice::path(&id)) else {
                return Ok("Experimental · no device requirement.".into());
            };
            let c = studies::decode::<Choice>(bytes)?;
            if c.study != id {
                return Err("Review the saved study identity.".into());
            }
            c.review(s)?;
            Ok(if c.required {
                format!(
                    "Required by observation {}. No physical operation is authorized.",
                    c.observation
                )
            } else {
                "Experimental".into()
            })
        })
    })
}
