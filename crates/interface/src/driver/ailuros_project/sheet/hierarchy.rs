//! Reusable sheets are authored and traced in the open project. Preview is
//! scoped to the exact project turn and field values the person reviewed.
use super::super::{apply_edit, studies::forms};
use super::*;
use lince_ecad::kicad::hierarchy::{self as codec, Action, Mount, Preview};

type Fields = [String; 13];
fn pairs(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut map = BTreeMap::new();
    if text.trim().is_empty() {
        return Ok(map);
    }
    for item in text.split([',', ';']) {
        let (name, pin) = item
            .split_once('=')
            .ok_or("Use name=reference.pin, separated by commas")?;
        if map.insert(name.trim().into(), pin.trim().into()).is_some() {
            return Err(format!("Duplicate name {name}"));
        }
    }
    Ok(map)
}
fn action(key: &str, fields: Fields) -> Result<Action, String> {
    let [r, file, name, x, y, ports, locals, prefix, sym, new, _pin, port, to] = fields;
    match key {
        "Preview shared edit" => Ok(Action::Value(sym, new)),
        "Preview fork" => Ok(Action::Fork(name, file)),
        "Preview instance rename" => Ok(Action::Rename(name, to)),
        "Preview port change" => Ok(Action::Port { instance: name, from: port, to }),
        _ => {
            let mount = Mount {
                file,
                name,
                at: [mm_to_nm(&x, "Sheet X")?, mm_to_nm(&y, "Sheet Y")?],
                ports: pairs(&ports)?,
            };
            if key == "Preview extraction" {
                Ok(Action::Extract(
                    mount,
                    r.split(',').map(|s| s.trim().to_owned()).collect(),
                    pairs(&locals)?,
                ))
            } else {
                Ok(Action::Place(mount, prefix))
            }
        }
    }
}
fn edit(session: &Session, plan: Preview) -> Result<Edit, String> {
    use lince_ailuros_project::{bindings::{self, Association, Change, Side}, cables};
    let mut all: Vec<_> = plan.changes.into_iter().map(Edit::Sheet).collect();
    if !plan.moved.is_empty() {
        let bound = bindings::for_sheet(session.sources()).map_err(|e| e.to_string())?;
        for record in bound.records() {
            let Some(pin) = record.sheet_pin().and_then(|p| plan.moved.get(&p)) else { continue };
            all.push(Edit::Binding(Change::Unbind {
                occurrence: record.occurrence.clone(), port: record.port.clone(), what: Side::Sheet,
            }));
            all.push(Edit::Binding(Change::Bind {
                occurrence: record.occurrence.clone(), port: record.port.clone(),
                to: Association::Sheet { sheet_path: pin.path.clone(), symbol_uuid: pin.symbol.clone(), pin: pin.number.clone() },
            }));
        }
        let mut routes = cables::Cables::read(session.bytes_of(cables::PATH)).map_err(|e| e.to_string())?;
        let mut changed = false;
        for conductor in routes.routes.values_mut().flat_map(|r| r.conductors.values_mut()) {
            for [path, symbol, number] in &mut conductor.terminals {
                let before = PinId { path: path.clone(), symbol: symbol.clone(), number: number.clone() };
                if let Some(after) = plan.moved.get(&before) {
                    path.clone_from(&after.path);
                    changed = true;
                }
            }
        }
        if changed {
            all.push(Edit::Source { path: cables::PATH.into(), bytes: routes.write().map_err(|e| e.to_string())? });
        }
    }
    Ok(Edit::Batch(all))
}
pub(super) fn controls(w: &mut World, parent: NodeIdx, view: &Rc<Castle>) {
    let panel = group(w, parent, "Reusable sheets");
    caption(
        w,
        panel,
        "Extract root references separated by commas. Give each connection leaving the selection a port such as IN=R1.1. Local nets such as FB=R1.2 stay separate in each copy.",
    );
    let row = look::wrap_row(w, panel);
    let fields = [
        ("Sheet selection", "", 151.),
        ("Child sheet file", "pod.kicad_sch", 173.),
        ("Sheet instance", "", 115.),
        ("Sheet X mm", "140", 74.),
        ("Sheet Y mm", "40", 74.),
        ("Named ports", "", 219.),
        ("Local nets", "", 175.),
        ("Sheet reference prefix", "B", 96.),
        ("Edit occurrence", "", 106.),
        ("Shared value", "", 104.),
        ("Flattened terminal", "", 122.),
        ("Current sheet port", "", 126.),
        ("New port or instance name", "", 164.),
    ]
    .map(|(label, initial, width)| forms::input(w, row, label, initial, width));
    caption(
        w,
        panel,
        "To place another instance, change the name, position and prefix. Clear Named ports or connect a supply to a parent pin or an existing sheet port, for example IN=left.IN. To fork, give the existing instance and a new filename. To change a port on just this copy, fork first, then enter its current port and new name.",
    );
    let row = look::wrap_row(w, panel);
    let preview = Rc::new(RefCell::new(None::<(String, u64, Fields, Preview)>));
    let result = w.signal(None::<(String, u64, String)>);
    for key in [
        "Preview extraction",
        "Preview instance",
        "Preview shared edit",
        "Preview fork",
        "Preview port change",
        "Preview instance rename",
        "Apply sheet change",
        "Trace flattened terminal",
    ] {
        let (v, next) = (view.clone(), preview.clone());
        look::button(w, row, key, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let values = fields.map(|f| forms::text(w, f).trim().to_owned());
            let turn = w.get(shared.turn);
            let project = shared.project.0.clone();
            let previous = next.borrow_mut().take();
            if key == "Apply sheet change" {
                if let Some((p, t, reviewed, plan)) = previous
                    && p == project
                    && t == turn
                    && reviewed == values
                {
                    w.set(result, None);
                    let change = edit(&shared.session.borrow(), plan);
                    match change {
                        Ok(change) => { apply_edit(w, &v, &shared, key, change); }
                        Err(why) => v.say(w, why),
                    }
                } else {
                    v.say(w, "Preview this sheet change again before applying it.")
                }
                return;
            }
            let make = || -> Result<String, String> {
                let session = shared.session.borrow();
                if key == "Trace flattened terminal" {
                    return codec::trace(&circuit::sheet(&session)?, &values[10]);
                }
                let plan = codec::preview(
                    &circuit::kicad_files(&session),
                    action(key, values.clone())?,
                    &mut Identities::fresh(),
                )?;
                let text = plan.impact.clone();
                *next.borrow_mut() = Some((project.clone(), turn, values, plan));
                Ok(text)
            };
            let text = make().unwrap_or_else(|e| e);
            w.set(result, Some((project, turn, text.clone())));
            v.say(w, text)
        });
    }
    let v = view.clone();
    look::status(w, panel, "Sheet change or trace", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("No project opened.");
        };
        let turn = w.get(shared.turn);
        match w.get(result) {
            Some((p, t, text)) if p == shared.project.0 && t == turn => Arc::from(text),
            _ => Arc::from("Preview a change or trace a terminal."),
        }
    });
    let v = view.clone();
    look::status(w, panel, "Sheet occurrences", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("No project opened.");
        };
        let _ = w.get(shared.turn);
        let text = circuit::sheet(&shared.session.borrow())
            .and_then(|p| codec::inventory(&p))
            .unwrap_or_else(|e| e);
        Arc::from(text)
    });
}

#[cfg(test)]
mod instances;

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::{Limits, read::Archive, write::Expectation};

    fn plan(session: &Session, action: Action, ids: &mut Identities) -> Preview {
        codec::preview(&circuit::kicad_files(session), action, ids).unwrap()
    }
    fn accept(session: &mut Session, plan: Preview) {
        let preview = session.preview(&edit(session, plan).unwrap()).unwrap();
        session.apply(preview).unwrap();
    }
    fn verify(session: &Session, expected: [&str; 2]) {
        let p = circuit::sheet(session).unwrap();
        let mut groups = BTreeSet::new();
        for (prefix, want) in ["", "B"].into_iter().zip(expected) {
            let pin = p.terminal(&format!("{prefix}R1.2")).unwrap();
            let second = p.terminal(&format!("{prefix}R2.1")).unwrap();
            let i = p.graph().group_of(pin).unwrap();
            assert_eq!(p.graph().group_of(second), Some(i));
            assert!(groups.insert(i), "Feedback must be separate");
            assert!(p.graph().net_names[&i].contains(&format!("{}/FB", pin.path)));
            assert_eq!(
                p.at(&pin.path)
                    .unwrap()
                    .symbol_by_uuid(&pin.symbol)
                    .unwrap()
                    .value,
                want
            );
            let text = codec::trace(&p, &format!("{prefix}R1.2")).unwrap();
            assert!(text.contains(&pin.path) && text.contains(&format!("{prefix}J1.2")));
        }
    }
    #[test]
    fn two_pods_one_fork_keep_their_feedback_and_annotations() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../institute/trails/ailuros/examples/Divider.ailuros"
        );
        let mut archive = Archive::open_path(std::path::Path::new(path)).unwrap();
        let (mut session, _) = Session::open(&mut archive, Limits::DEFAULT).unwrap();
        session.install_writer(lince_ailuros_project::objects::Discipline::Assembly, lince_ailuros_project::bindings::writer);
        let mut ids = Identities::seeded("pod");
        let mount = |name: &str, x, ports: &str| Mount {
            file: "pod.kicad_sch".into(),
            name: name.into(),
            at: [x, 40_000_000],
            ports: pairs(ports).unwrap(),
        };
        let incomplete = Action::Extract(
            mount("left", 160_000_000, "IN=R1.1"),
            ["R1".to_owned()].into(),
            BTreeMap::new(),
        );
        assert!(codec::preview(&circuit::kicad_files(&session), incomplete, &mut ids).is_err());
        let extract = Action::Extract(
            mount("left", 160_000_000, "IN=R1.1,OUT=R2.2"),
            ["J1", "R1", "R2"].map(str::to_string).into(),
            pairs("FB=R1.2").unwrap(),
        );
        let a = plan(&session, extract, &mut ids);
        assert!(session.preview(&Edit::Sheet(a.changes[0].clone())).is_err());
        accept(&mut session, a);
        let b = plan(
            &session,
            Action::Place(mount("right", 210_000_000, ""), "B".into()),
            &mut ids,
        );
        accept(&mut session, b);
        let change = plan(&session, Action::Value("R1".into(), "4k7".into()), &mut ids);
        assert!(change.impact.contains("left") && change.impact.contains("right"));
        accept(&mut session, change);
        verify(&session, ["4k7", "4k7"]);
        let fork = plan(
            &session,
            Action::Fork("right".into(), "independent.kicad_sch".into()),
            &mut ids,
        );
        accept(&mut session, fork);
        let own = plan(
            &session,
            Action::Value("BR1".into(), "8k2".into()),
            &mut ids,
        );
        assert!(!own.impact.contains("left"));
        accept(&mut session, own);
        verify(&session, ["4k7", "8k2"]);
        session.undo().unwrap();
        verify(&session, ["4k7", "4k7"]);
        session.redo().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let saved = dir.path().join("Pod.ailuros");
        session
            .save_revision(&saved, Expectation::absent())
            .unwrap();
        let mut archive = Archive::open_path(&saved).unwrap();
        let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).unwrap();
        verify(&reopened, ["4k7", "8k2"]);
    }
}
