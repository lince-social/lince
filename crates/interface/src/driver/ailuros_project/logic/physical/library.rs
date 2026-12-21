//! The index points to project sources and reviewed dependency records.
//! A user may inspect the index even with no permission to open a payload.
use super::*;
use chip::{
    library::{Technology, template},
    process::Terms,
};

pub(super) fn selected(
    w: &mut World,
    s: &Session,
    f: forms::Form<9>,
) -> Result<(Process, Selection), String> {
    let c = Key::new(Physical::KIND, &string(w, f.id))?
        .read::<StudyConfig>(s)?
        .choice;
    let p = Process::read(s, &c.process)?;
    Ok((p, c))
}
pub(super) fn assets(w: &mut World, v: &Rc<Castle>, process: &str, key: &str, kind: View) {
    let opened = kind
        .path(process, key)
        .and_then(|path| Ok((path, template::starter(kind)?)));
    match opened {
        Ok((path, source)) => editor::open(w, v, &path, &source),
        Err(e) => v.say(w, e),
    }
}
fn bind(w: &mut World, panel: NodeIdx, v: &Rc<Castle>, f: forms::Form<9>) {
    caption(
        w,
        panel,
        "Use the Logic process field above and one key per file. Edit a view, save it, then declare its exact project path in Dependencies and record its terms. Bind each view here. Changing a file requires a new review of its bytes.",
    );
    caption(
        w,
        panel,
        "View types · kit, technology (tech LEF), cells (macro LEF), logic, liberty, rules, extraction, devices, layer-map, geometry, memory, fabrication, corner. Example cells and rules illustrate the format. Enter the values and files authorized for your process.",
    );
    let [key, kind, dependency, scope, rev] = fields(
        w,
        panel,
        [
            ("View key", "kit", 130.),
            ("Type", "kit", 155.),
            ("Dependency", "lab-kit", 160.),
            ("Use · local or share", "local", 145.),
            ("Process revision", "1", 140.),
        ],
    );
    let row = look::wrap_row(w, panel);
    let view = v.clone();
    look::button(w, row, "Edit view in IDE", move |w| {
        let [process, key, role] = values(w, [f.entries[3], key, kind]);
        match View::parse(&role) {
            Ok(kind) => assets(w, &view, &process, &key, kind),
            Err(e) => view.say(w, e),
        }
    });
    action(w, row, v, "Bind reviewed file", move |w, s| {
        let [id, key, kind, item, scope, revision] =
            values(w, [f.entries[3], key, kind, dependency, scope, rev]);
        let terms = match scope.as_str() {
            "share" => Terms::Share,
            "local" => Terms::Local,
            _ => return Err("Choose local or share.".into()),
        };
        let kind = View::parse(&kind)?;
        let mut p = if s.bytes_of(&Process::path(&id)).is_some() {
            Process::read(s, &id)?
        } else {
            Process {
                id,
                revision: revision.clone(),
                assets: Default::default(),
                corners: Default::default(),
            }
        };
        p.revision = revision;
        p.bind(s, &key, kind, &item, terms)?;
        p.save(s)?;
        Ok(format!("Bound {} to {item}.", p.assets[&key].member))
    });
    show(
        w,
        panel,
        v,
        "Project payload for Dependencies",
        move |w, s| {
            let [process, key, role] = values(w, [f.entries[3], key, kind]);
            let path = View::parse(&role)?.path(&process, &key)?;
            let hash = s
                .sources()
                .get(&path)
                .map(|m| m.digest.as_str())
                .unwrap_or("create the file first");
            Ok(format!("{path} · {hash}"))
        },
    );
    let [lib, pvt] = fields(
        w,
        panel,
        [
            ("Liberty key", "lib", 145.),
            ("Conditions key", "pvt", 145.),
        ],
    );
    let row = look::wrap_row(w, panel);
    action(w, row, v, "Pair operating conditions", move |w, s| {
        let [id, lib, pvt, revision] = values(w, [f.entries[3], lib, pvt, rev]);
        let mut p = Process::read(s, &id)?;
        p.revision = revision;
        let name = p.add_corner(s, &lib, &pvt)?;
        p.save(s)?;
        Ok(format!("Bound {name}. Include that name in Corners."))
    });
    show(w, panel, v, "Collaborator access by file", move |w, s| {
        let p = Process::read(s, &string(w, f.entries[3]))?;
        Ok(p.inspect(s, true).join("\n"))
    });
    show(
        w,
        panel,
        v,
        "Checks unavailable for this saved study",
        move |w, s| {
            let (p, c) = selected(w, s, f)?;
            let mut rows = vec![];
            for (share, who) in [(false, "Local"), (true, "Collaborator")] {
                let missing = p.unavailable(s, &c, share)?;
                if missing.is_empty() {
                    rows.push(format!("{who} · selected views available"))
                }
                for (check, sources) in missing {
                    rows.push(format!(
                        "{who} · {check} needs {}",
                        sources.into_iter().collect::<Vec<_>>().join(", ")
                    ))
                }
            }
            Ok(rows.join("\n"))
        },
    );
}

pub(super) fn controls(
    w: &mut World,
    panel: NodeIdx,
    v: &Rc<Castle>,
    f: forms::Form<9>,
    instance: NodeIdx,
) {
    section(
        w,
        panel,
        v,
        "Process library and views",
        move |w, panel, v| {
            bind(w, panel, v, f);
            caption(
                w,
                panel,
                "Inspect a mapped gate in one block. Behavior answers which value is sampled on a clock edge. The circuit identifies the devices driving it. Physical evidence places those devices and measures their connections. Selecting another view preserves the original source.",
            );
            show(
                w,
                panel,
                v,
                "Units, operating range, layers and cells",
                move |w, s| {
                    let (p, c) = selected(w, s, f)?;
                    let tech = Technology::read(s, &p, &c)?;
                    let lef = tech
                        .match_lef(
                            chip::text(s, &p.asset(&c, View::Technology)?.member)?,
                            chip::text(s, &p.asset(&c, View::Cells)?.member)?,
                        )
                        .err()
                        .unwrap_or_else(|| {
                            "LEF units, layer directions and cell pins match the map".into()
                        });
                    Ok(format!(
                        "{} · revision {} · {lef}\n{}",
                        p.id,
                        p.revision,
                        tech.summary()
                    ))
                },
            );
            show(w, panel, v, "Behavioral view", move |w, s| {
                let key = Key::new(Physical::KIND, &string(w, f.id))?;
                let c = key.read::<StudyConfig>(s)?;
                let logic = Key::new(Native::KIND, &c.case.verified)?;
                let spec = logic.read::<Spec>(s)?;
                let src = design(s, &spec.source)?;
                let saved = logic.historical::<Analysis>(s)?;
                let state = saved
                    .inputs
                    .ensure(s)
                    .err()
                    .unwrap_or_else(|| "current".into());
                Ok(format!(
                    "{} · {} · {state} · {} pairs · {} mismatches\n{}",
                    spec.source,
                    spec.top,
                    saved.data.report.vectors.len(),
                    saved.data.report.failed,
                    src.lines().take(40).collect::<Vec<_>>().join("\n")
                ))
            });
            let [net] = fields(w, panel, [("Local pin, node or transistor", "all", 200.)]);
            show(w, panel, v, "Circuit view of selected gate", move |w, s| {
                let (k, c, r) = report(s, f, w)?;
                let p = Process::read(s, &c.choice.process)?;
                let tech = Technology::read(s, &p, &c.choice)?;
                let plan = &r.data.plan;
                let g = plan.focus(&string(w, f.query), &string(w, instance))?;
                let cell = tech.cells.cells.get(&g.function).ok_or("No cell view.")?;
                let circuit = tech
                    .models
                    .circuits
                    .get(&cell.name)
                    .ok_or("Missing circuit.")?;
                Ok(format!(
                    "{} · {} {} · {} → {} · {} → {} · {} → {}\n{}",
                    k.id,
                    g.name,
                    cell.name,
                    g.from[0],
                    cell.inputs[0],
                    g.from[1],
                    cell.inputs[1],
                    cell.output,
                    g.to,
                    circuit.describe(&tech.kit, &string(w, net))?
                ))
            });
            show(
                w,
                panel,
                v,
                "Physical view of selected gate",
                move |w, s| {
                    let (k, _, r) = report(s, f, w)?;
                    let plan = &r.data.plan;
                    let g = plan.focus(&string(w, f.query), &string(w, instance))?;
                    let routed = chip::product(&k.id, "layout", "route.def")?;
                    Ok(format!(
                        "{}\n{}",
                        plan.describe(&g.name)?,
                        if s.bytes_of(&routed).is_some() {
                            format!(
                                "DEF stored at {routed}. Check its revision in Layout and timing."
                            )
                        } else {
                            "No routed placement yet.".into()
                        }
                    ))
                },
            );
        },
    );
}
