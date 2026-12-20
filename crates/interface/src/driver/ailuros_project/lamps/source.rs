//! The workbench lamp is a device in the design. Signals keep their own
//! port IDs. Their sheet bindings identify the originating battery and
//! diode without introducing a second supply or seating another component.
use super::{Lamps, sheet::Source};
use crate::driver::experiment::selected::{Sheet, Terminal};
use lince_ailuros_project::{
    bench::Which,
    bindings::{self, Association, Bindings, Change},
    objects::{Discipline, ObjectKey, ObjectRef},
    session::{Edit, Session},
};
use lince_scene::{
    doc::{
        Definition, DefinitionKind, Direction, DocOp, Interface, Placement, Port, PortKind, Pose,
    },
    ids::{ObjectId, PortId, RevisionId, SlotId},
};
use std::sync::Arc;

const INPUT: &str = "enabled";
const OUTPUT: &str = "light";
const SIGNALS: [(&str, Direction, &str); 2] = [
    (INPUT, Direction::Input, "supply available"),
    (OUTPUT, Direction::Output, "indicator lit"),
];

impl Source {
    pub(super) fn select(
        s: &Session,
        which: Which,
        reference: &str,
        led: &str,
        battery: &str,
    ) -> Result<Self, String> {
        let source = Self::read(s, reference, which)?;
        let sheet = Sheet::of(s)?;
        for (text, actual, kind) in [
            (led, &source.led, "LED anode"),
            (battery, &source.supply[0], "positive supply"),
        ] {
            let name = text.trim();
            if name.is_empty() {
                continue;
            }
            let expected = sheet.short(actual);
            let simple = expected.rsplit_once('.').map(|(reference, _)| reference);
            let selected = if simple == Some(name) {
                &expected
            } else {
                name
            };
            if &sheet.resolve(selected)? != actual {
                return Err(format!(
                    "Choose the {kind} of this lamp · expected {expected}, got {name}"
                ));
            }
        }
        Ok(source)
    }

    fn origins(&self) -> [(&'static str, &Terminal); 2] {
        [(INPUT, &self.supply[0]), (OUTPUT, &self.led)]
    }

    /// Verify the actual definition, key and bindings before following or
    /// restoring an instance. No reference-based fallback after replacement.
    pub(super) fn owner<'a>(
        &self,
        s: &'a Session,
        bound: &Bindings,
        slot: SlotId,
    ) -> Result<&'a str, String> {
        let placed = s
            .scene()
            .placements
            .get(&slot)
            .ok_or("Missing lamp placement")?;
        interface(s, placed.definition)?;
        let key = placed
            .key
            .as_deref()
            .ok_or("The lamp placement has no device key")?;
        for (port, terminal) in self.origins() {
            let exact = bound
                .get(key, port)
                .and_then(|b| b.sheet_pin())
                .is_some_and(|p| {
                    p.path == terminal.path
                        && p.symbol == terminal.symbol
                        && p.number == terminal.pin
                });
            if !exact {
                return Err(format!("Review {key}.{port}. Its source terminal changed."));
            }
        }
        Ok(key)
    }

    /// Confirm that the saved definition still owns every occurrence and
    /// that each occurrence still points at both selected terminals.
    pub(super) fn validate_room(
        &self,
        s: &Session,
        definition: Option<&ObjectRef>,
        copies: &[ObjectRef],
    ) -> Result<(), String> {
        if definition.is_none() && copies.is_empty() {
            return Ok(());
        }
        let Some(ObjectKey::Definition(id)) = definition.map(|o| &o.key) else {
            return Err("Choose the shared lamp definition".into());
        };
        interface(s, *id)?;
        let bound = bindings::for_sheet(s.sources()).map_err(|e| e.to_string())?;
        let mut seen = std::collections::BTreeSet::new();
        for copy in copies {
            let ObjectKey::Placement(slot) = &copy.key else {
                return Err("A lamp needs its own placement".into());
            };
            if !seen.insert(*slot)
                || s.scene()
                    .placements
                    .get(slot)
                    .is_none_or(|p| p.definition != *id)
            {
                return Err(format!(
                    "Placement {slot} is duplicated or belongs to a different definition"
                ));
            }
            self.owner(s, &bound, *slot)?;
        }
        Ok(())
    }

    pub(super) fn terminal(
        &self,
        s: &Session,
        copy: &ObjectRef,
        timing: bool,
    ) -> Result<ObjectRef, String> {
        let ObjectKey::Placement(slot) = &copy.key else {
            return Err("Choose a lamp placement".into());
        };
        let bound = bindings::for_sheet(s.sources()).map_err(|e| e.to_string())?;
        self.owner(s, &bound, *slot)?;
        let t = if timing { &self.timing } else { &self.led };
        let object = ObjectRef::new(
            s.project().clone(),
            vec![],
            Discipline::Electronics,
            ObjectKey::SheetPin {
                sheet_path: t.path.clone(),
                symbol: t.symbol.clone(),
                pin: t.pin.clone(),
            },
        )
        .map_err(|e| e.to_string())?;
        if !Sheet::of(s)?.has(t) {
            return Err("The original lamp pin is missing".into());
        }
        s.resolve(&object).map_err(|e| e.to_string())?;
        Ok(object)
    }
}

fn interface(s: &Session, id: RevisionId) -> Result<(), String> {
    let definition = s
        .scene()
        .definitions
        .get(&id)
        .ok_or("Missing lamp definition")?;
    let DefinitionKind::Device { interface } = &definition.kind else {
        return Err("The selected definition has no lamp interface".into());
    };
    if interface.revision != 1
        || interface.ports.len() != 2
        || !SIGNALS.iter().all(|(name, dir, signal)| {
            interface.ports.iter().any(|p| {
                p.name.as_ref() == *name
                    && p.kind == PortKind::Signal(*dir)
                    && p.signal.as_ref() == *signal
            })
        })
    {
        return Err("The selected definition no longer exposes enabled and light".into());
    }
    Ok(())
}

fn define(id: RevisionId) -> DocOp {
    let mut ports = SIGNALS.map(|(name, direction, signal)| {
        Port::directed(PortId::generate(), name.into(), direction, signal.into())
    });
    ports.sort_by_key(|p| p.id);
    DocOp::Define {
        key: id,
        definition: Definition {
            part: ObjectId::generate(),
            name: "Lamp".into(),
            kind: DefinitionKind::Device {
                interface: Interface {
                    revision: 1,
                    ports: ports.into(),
                },
            },
            source: None,
            requires: vec![],
            local_only: false,
            slots: Default::default(),
        },
    }
}

/// Publish the definition, the copies and their two associations as one
/// guarded placement edit. There is one device key per physical copy.
pub(crate) fn place(
    s: &mut Session,
    source: &Source,
    design: Option<RevisionId>,
    count: u64,
) -> Result<(ObjectRef, Vec<ObjectRef>), String> {
    source.current(s)?;
    let mut ops = vec![];
    let design = if let Some(id) = design {
        interface(s, id)?;
        id
    } else {
        let id = RevisionId::generate();
        ops.push(define(id));
        id
    };
    let object = |key| {
        ObjectRef::new(s.project().clone(), vec![], Discipline::Assembly, key)
            .map_err(|e| e.to_string())
    };
    let definition = object(ObjectKey::Definition(design))?;
    let mut placed = vec![];
    let mut edits = vec![];
    for _ in 0..count {
        let slot = SlotId::generate();
        let occurrence = format!("lamp-{slot}");
        let mut placement = Placement::new(design, Pose::IDENTITY);
        placement.key = Some(occurrence.clone().into());
        ops.push(DocOp::Place { slot, placement });
        placed.push(object(ObjectKey::Placement(slot))?);
        for (port, t) in source.origins() {
            edits.push(Edit::Binding(Change::Define {
                occurrence: occurrence.clone(),
                port: port.into(),
            }));
            edits.push(Edit::Binding(Change::Bind {
                occurrence: occurrence.clone(),
                port: port.into(),
                to: Association::Sheet {
                    sheet_path: t.path.clone(),
                    symbol_uuid: t.symbol.clone(),
                    pin: t.pin.clone(),
                },
            }));
        }
    }
    edits.insert(0, Edit::Scene(ops));
    let p = s.preview(&Edit::Batch(edits)).map_err(|e| e.to_string())?;
    if !p.conflicts.is_empty() {
        return Err("The lamp project changed. Review the supply and light again.".into());
    }
    s.apply(p).map_err(|e| e.to_string())?;
    Ok((definition, placed))
}

/// The exposed signals belong to the running copy, independent of the
/// presentation (a held image does not freeze the light port).
fn signals(lamps: &Lamps, index: usize) -> Result<(bool, bool), String> {
    let enabled = lamps.powered(index).ok_or("Select a lamp")?;
    let light = lamps.on(index).ok_or("Select a lamp")?;
    Ok((enabled, light))
}

pub(crate) fn controls(
    w: &mut lince_content::world::World,
    section: lince_content::rows::NodeIdx,
    v: &std::rc::Rc<super::super::Castle>,
) {
    use lince_content::reactive::RtExt;
    use lince_controls::look;
    let row = look::wrap_row(w, section);
    for (label, accept) in [("Compare behaviors", false), ("Accept comparison", true)] {
        let view = v.clone();
        look::button(w, row, label, move |w| {
            let Some(s) = view.shared(w) else {
                return view.say(w, "Open a project first.");
            };
            let result = super::sheet::current(w, &s).and_then(|()| {
                if let Some(index) = super::acted_on(&s) {
                    super::design(w, &s, index, label, None, None)
                } else {
                    let mut lamps = s.work.lamps.borrow_mut();
                    if lamps.source.is_none() {
                        return Err("Bind sheet light or select a copy first".into());
                    }
                    if accept {
                        lamps.accept_proposal()
                    } else {
                        lamps.propose()
                    }
                }
            });
            s.changed(w);
            view.say(
                w,
                result.unwrap_or_else(|e| format!("{label} refused · {e}")),
            )
        });
    }
    let view = v.clone();
    look::button(w, row, "Select timing node", move |w| {
        let Some(s) = view.shared(w) else { return };
        let Some(i) = super::acted_on(&s) else {
            return view.say(w, "Choose a lamp first.");
        };
        let goto = super::display::select_pin(&s, i, w, true);
        view.say(w, goto.unwrap_or_else(|why| why));
    });
    // A selection or source edit can change the binding. A light edge
    // changes only the signal and must not parse all project records.
    let origin = v.clone();
    let key = w.memo(move |w| -> Result<String, String> {
        let s = origin.shared(w).ok_or("No project")?;
        let _ = w.get(s.turn);
        let Some(i) = super::acted_on(&s) else {
            return Ok(String::new());
        };
        let lamps = s.work.lamps.borrow();
        let source = lamps.source.as_ref().ok_or("Bind a lamp first")?;
        lamps.fresh()?;
        let session = s.session.borrow();
        let room = s.work.room.borrow();
        let copy = room.placements.get(i).ok_or("Missing lamp placement")?;
        let ObjectKey::Placement(slot) = &copy.key else {
            return Err("Missing placement".into());
        };
        let bound = bindings::for_sheet(session.sources()).map_err(|e| e.to_string())?;
        source.owner(&session, &bound, *slot).map(str::to_owned)
    });
    let view = v.clone();
    super::super::value(w, section, "Lamp ports", move |w| {
        let Some(s) = view.shared(w) else {
            return Arc::from("No project");
        };
        let _ = w.get(s.turn);
        let _ = w.get(s.work.view_edges);
        let lamps = s.work.lamps.borrow();
        let Some(source) = &lamps.source else {
            return Arc::from("Bind a lamp circuit and its supply to expose its signals");
        };
        let [battery, _, _, _, diode, _] = &source.components;
        let mut description =
            format!("enabled ← {battery} 5 V · light → {diode} current above 5 mA");
        if let Some(i) = super::acted_on(&s) {
            let mut read = || -> Result<String, String> {
                let key = w.read(key)?;
                let (enabled, light) = signals(&lamps, i)?;
                Ok(format!(" · {key} · enabled {enabled} · light {light}"))
            };
            description.push_str(&read().unwrap_or_else(|why| format!(" · {why}")));
        }
        Arc::from(description)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::ailuros_project::{bench, library};
    use lince_ailuros_project::session::Expectation;
    use lince_kernel::ports::Direction as Way;

    fn project() -> Session {
        let mut s = library::blink_sheet();
        s.install_writer(Discipline::Assembly, bindings::writer);
        s.install_writer(Discipline::Bench, bench::writer);
        s
    }
    fn apply(s: &mut Session, edit: Edit) {
        let p = s.preview(&edit).unwrap();
        assert!(p.conflicts.is_empty());
        s.apply(p).unwrap();
    }

    #[test]
    fn wired_lamp_reference() {
        use lince_ailuros_project::bench::{
            CONTACTS_PATH, Command, Contacts, DEFAULT_PITCH_NM, JumperDoc, LAYOUT_PATH, LayoutDoc,
        };
        let mut s = project();
        let drawn = Source::select(&s, Which::AsDrawn, "RET", "D1", "V1").unwrap();
        assert!(Source::read(&s, "RET", Which::AsWired).is_err());
        let mut layout = LayoutDoc::strips("Lamp", 7, "ABCDE", DEFAULT_PITCH_NM).unwrap();
        layout
            .define_jumper(
                1,
                JumperDoc {
                    part: "W1".into(),
                    bends: vec![],
                    rgb: [180, 80, 12],
                },
            )
            .unwrap();
        let mut contacts = Contacts::new();
        // 1 = supply, 2 = return, 3 = Q, 4 = anode. W1 alone joins
        // R1's timing end on strip 5 to C1 and the trigger on strip 6.
        for (part, pin, hole) in [
            ("V1", "1", "A1"),
            ("U1", "1", "B1"),
            ("V1", "2", "A2"),
            ("U1", "2", "B2"),
            ("C1", "2", "C2"),
            ("D1", "2", "D2"),
            ("U1", "4", "A3"),
            ("R1", "1", "B3"),
            ("R2", "1", "C3"),
            ("R2", "2", "A4"),
            ("D1", "1", "B4"),
            ("R1", "2", "A5"),
            ("W1", "1", "B5"),
            ("C1", "1", "A6"),
            ("U1", "3", "B6"),
            ("W1", "2", "C6"),
        ] {
            contacts.occupy(part, pin, hole).unwrap();
        }
        let board = |d: &LayoutDoc| Edit::Source {
            path: LAYOUT_PATH.into(),
            bytes: d.write().unwrap(),
        };
        apply(
            &mut s,
            Edit::Batch(vec![
                board(&layout),
                Edit::Source {
                    path: CONTACTS_PATH.into(),
                    bytes: contacts.write(&|_| String::new()),
                },
            ]),
        );
        let wired = Source::read(&s, "RET", Which::AsWired).unwrap();
        assert_eq!(drawn.circuit, wired.circuit);
        assert_ne!(drawn.topology, wired.topology);
        assert!(drawn.check_choice(Which::AsWired).is_err());
        let mut lamps = Lamps::new(drawn.circuit);
        lamps.source = Some(drawn.clone());
        lamps.propose().unwrap();
        lamps.accept_proposal().unwrap();
        let old = lamps.proposal.clone();
        lamps.source = Some(wired.clone());
        assert!(lamps.accept_proposal().is_err());
        assert!(lamps.place_at(0, true).is_err());
        lamps.propose().unwrap();
        lamps.accept_proposal().unwrap();
        let i = lamps.place_at(0, true).unwrap();
        let before = lamps.due(i);
        lamps.observe(&s).unwrap();
        lamps.choose_lens(&s, Some(i), "sphere").unwrap();
        layout.jumpers.get_mut(&1).unwrap().rgb = [3, 5, 1];
        apply(&mut s, board(&layout));
        lamps.observe(&s).unwrap();
        assert_eq!(lamps.due(i), before);
        assert!(lamps.require_timer(Some(i)).is_ok());
        let move_end = |hole: &str| {
            Edit::Batch(vec![
                Edit::Bench(Command::Vacate {
                    part: "W1".into(),
                    pin: "2".into(),
                }),
                Edit::Bench(Command::Occupy {
                    part: "W1".into(),
                    pin: "2".into(),
                    socket: hole.into(),
                }),
            ])
        };
        apply(&mut s, move_end("C7"));
        assert!(lamps.observe(&s).unwrap_err().contains("misses"));
        assert!(lamps.require_timer(Some(i)).is_err());
        assert!(lamps.propose().is_err());
        assert!(wired.current(&s).is_err());
        assert!(Source::read(&s, "RET", Which::AsWired).is_err());
        drawn.current(&s).unwrap();
        assert_eq!(lamps.due(i), before);
        apply(&mut s, move_end("C6"));
        wired.current(&s).unwrap();
        assert!(lamps.require_timer(Some(i)).is_err());
        // Review has to re-evaluate the repaired circuit. The old drawn
        // trace must also be refused on a fresh wired checkpoint.
        super::super::revision::review_saved(&mut lamps, &s, vec!["one".into()]).unwrap();
        let review = lamps.review.take().unwrap();
        let applied = review.adopt(&mut lamps, 0).unwrap();
        assert!(applied.contains("1 repeated · 0 retained"));
        lamps.observe(&s).unwrap();
        lamps.require_timer(Some(i)).unwrap();
        assert_eq!(lamps.due(i), before);
        let mut checkpoint = lamps
            .checkpoint(0, None, true, &[("one".into(), 0, false)])
            .unwrap();
        checkpoint.copies[i].comparison = old;
        assert!(
            Lamps::from_checkpoint(wired.circuit, &checkpoint, 0, false, &|_| unreachable!())
                .is_err()
        );
    }

    #[test]
    fn stopped_lamp_inspection() {
        use crate::driver::ailuros_project::detail::{Detail, Probe};
        let s = project();
        let source = Source::read(&s, "RET", Which::AsDrawn).unwrap();
        let mut room = Lamps::new(source.circuit);
        room.source = Some(source);
        let i = room.place_at(0, true).unwrap();
        let peer = room.place_at(0, true).unwrap();
        let deadline = room.due(peer);
        room.stop(i, 10).unwrap();
        let detail = Detail::new();
        detail.restore_room(true);
        detail.inspect(i);
        assert_eq!(detail.entered(), Some(i));
        assert_eq!(room.solvers(), 0);
        assert!(
            detail
                .attach_probe(&room, Probe::Timing)
                .unwrap()
                .contains("Start in detail")
        );
        detail.attach_probe(&room, Probe::Current).unwrap();
        assert_eq!(
            detail.probe_needs(i),
            std::collections::BTreeSet::from([
                "SENSE voltage".to_string(),
                "internal current".to_string()
            ])
        );
        assert!(detail.probe_needs(peer).is_empty());
        assert!(detail.timing_reading(&room).contains("unavailable"));
        assert!(room.internal_current(i).is_err());
        assert_eq!(room.sense(i), None);
        assert_eq!(room.due(i), None);
        assert_eq!(room.solvers(), 0);
        assert_eq!(room.live_timers(), 1);
        let saved = room
            .checkpoint(
                10,
                None,
                true,
                &[("first".into(), 0, false), ("peer".into(), 0, false)],
            )
            .unwrap();
        let mut offline =
            Lamps::from_checkpoint(room.nominal(), &saved, 10, false, &|_| unreachable!()).unwrap();
        assert!(
            detail
                .attach_probe(&offline, Probe::Timing)
                .unwrap()
                .contains("solver is unavailable")
        );
        assert!(offline.start_detailed(i, 10).is_err());
        assert_eq!(offline.solvers(), 0);
        assert_eq!(offline.due(peer), deadline);
        room.start_detailed(i, 10).unwrap();
        room.advance(1_000_010).unwrap();
        assert!(
            detail
                .timing_reading(&room)
                .contains(" V · detailed circuit")
        );
        assert!(room.internal_current(i).is_ok());
        assert_eq!(room.solvers(), 1);
        detail.end_probes(i);
        assert!(detail.probe_needs(i).is_empty());
        assert_eq!(room.due(peer), deadline);
    }

    #[test]
    fn workbench_lamp() {
        let mut s = project();
        let path = "mechanical/lens.json";
        let part = lince_world::cad::history::plate(30., 15., 2., 4.).unwrap();
        apply(
            &mut s,
            Edit::Source {
                path: path.into(),
                bytes: part.to_json(),
            },
        );
        // A trigger supply sits on the same net but is not the source.
        assert!(Source::select(&s, Which::AsDrawn, "RET", "D1", "U1.1").is_err());
        assert!(Source::select(&s, Which::AsDrawn, "RET", "D1.2", "V1.1").is_err());
        let source = Source::select(&s, Which::AsDrawn, "RET", "D1.1", "V1").unwrap();
        let mut lamps = Lamps::new(source.circuit);
        lamps.source = Some(source.clone());
        lamps.propose().unwrap();
        assert!(lamps.basis_at(None).is_none());
        lamps.accept_proposal().unwrap();
        let (definition, copies) = place(&mut s, &source, None, 2).unwrap();
        assert_ne!(copies[0], copies[1]);
        let a = lamps.place_at(0, true).unwrap();
        let b = lamps.place_at(0, true).unwrap();
        let snapshot = |l: &Lamps| {
            [a, b].map(|i| {
                (
                    l.basis_at(Some(i)),
                    l.due(i),
                    l.detailed(i),
                    signals(l, i).unwrap(),
                )
            })
        };
        let before = snapshot(&lamps);
        assert!(before[0].0.is_some());
        assert_eq!(before[0].3, (true, true));
        lamps.choose_lens(&s, Some(b), "sphere").unwrap();
        assert_eq!(lamps.lens_of(Some(a)).name(), "dome");
        lamps.choose_lens(&s, Some(a), path).unwrap();
        let shape = lamps.lens_of(Some(a));
        assert_eq!(shape.name(), path);
        assert!(shape.contains(60, 40));
        assert!(!shape.contains(44, 40)); // through hole
        assert!(!shape.contains(44, 60)); // short axis
        assert!(
            lamps
                .choose_lens(&s, Some(b), "mechanical/absent.json")
                .is_err()
        );
        assert_eq!(lamps.lens_of(Some(b)).name(), "sphere");
        assert_eq!(snapshot(&lamps), before);
        let keys = copies
            .iter()
            .map(|c| (c.to_text(), 0, false))
            .collect::<Vec<_>>();
        let saved = lamps
            .checkpoint(0, Some(definition.to_text()), true, &keys)
            .unwrap();
        let restored =
            Lamps::from_checkpoint(source.circuit, &saved, 0, false, &|_| Err("no fork".into()))
                .unwrap();
        for i in [a, b] {
            assert_eq!(restored.lens_of(Some(i)), lamps.lens_of(Some(i)));
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Blink.ailuros");
        assert!(
            s.save_revision(&path, Expectation::absent())
                .unwrap()
                .receipt()
                .is_some()
        );
        source
            .validate_room(&s, Some(&definition), &copies)
            .unwrap();
        let ObjectKey::Placement(slot) = &copies[0].key else {
            panic!()
        };
        let key = s.scene().placements[slot]
            .key
            .as_deref()
            .unwrap()
            .to_owned();
        apply(
            &mut s,
            Edit::Binding(Change::Unbind {
                occurrence: key,
                port: OUTPUT.into(),
                what: bindings::Side::Sheet,
            }),
        );
        assert!(
            source
                .validate_room(&s, Some(&definition), &copies)
                .is_err()
        );
        assert!(source.terminal(&s, &copies[0], false).is_err());
        source.terminal(&s, &copies[1], false).unwrap();
        let mut archive = lince_ailuros_package::read::Archive::open_path(&path).unwrap();
        let (back, _) =
            Session::open(&mut archive, lince_ailuros_package::Limits::DEFAULT).unwrap();
        let bindings = bindings::for_sheet(back.sources()).unwrap();
        let endpoints = back.endpoints().unwrap();
        let sheet = Sheet::of(&back).unwrap();
        for copy in &copies {
            let ObjectKey::Placement(slot) = &copy.key else {
                panic!()
            };
            let key = source.owner(&back, &bindings, *slot).unwrap();
            for (port, dir, part) in [(INPUT, Way::In, "V1"), (OUTPUT, Way::Out, "D1")] {
                let end = endpoints.get(key, port).unwrap();
                assert_eq!(end.kernel.direction, dir);
                assert_eq!(end.sheet.found().unwrap().reference, part);
            }
            for (timing, expected) in [(false, "D1.1"), (true, "R1.2")] {
                let pin = source.terminal(&back, copy, timing).unwrap();
                let t = sheet.resolve(expected).unwrap();
                assert_eq!(
                    pin.key,
                    ObjectKey::SheetPin {
                        sheet_path: t.path,
                        symbol: t.symbol,
                        pin: t.pin
                    }
                );
            }
        }
    }
}
