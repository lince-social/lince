//! The selection on the canvas as a component's document (the old library's "Save selection as
//! new component" and "Replace with selection", `CustomCastle::capture` at `51684cbe`), on the
//! scene worker: the selected elements are read from the saved scene and each becomes a part of a
//! composition (`lince.custom_component`), placed relative to the selection's centre at its size.
//! What a composition cannot hold (a part kind it has no component for) is refused by name.
use super::*;
use lince_components::composition::{self as comp, Component, Composition, Document, Part};
use lince_content::{jobs::Poster, vocab::ItemId, world::World};
use lince_scene::Content;

/// What the document is for: it runs on Content's thread with the document or why there is none.
pub(crate) type Done = Box<dyn FnOnce(&mut World, Result<String, String>)>;
pub(crate) struct Request {
    items: Vec<ItemId>,
    name: String,
    poster: Poster,
    ticket: u64,
}

struct Service {
    tx: tokio::sync::mpsc::Sender<topology::Job>,
    waiting: std::cell::RefCell<(u64, std::collections::BTreeMap<u64, Done>)>,
}
pub(in crate::canvas_host) fn install(w: &mut World, tx: tokio::sync::mpsc::Sender<topology::Job>) {
    w.set_ext(std::rc::Rc::new(Service {
        tx,
        waiting: Default::default(),
    }));
}

/// Asks for the document of `items` named `name`; `done` hears it on Content's thread.
pub(crate) fn send(w: &mut World, items: Vec<ItemId>, name: String, done: Done) {
    let Some(service) = w.ext::<Service>() else {
        return done(w, Err("The scene worker is unavailable.".into()));
    };
    let ticket = {
        let mut waiting = service.waiting.borrow_mut();
        waiting.0 += 1;
        let t = waiting.0;
        waiting.1.insert(t, done);
        t
    };
    let req = Request {
        items,
        name,
        poster: w.poster(),
        ticket,
    };
    if service.tx.try_send(topology::Job::Compose(req)).is_err() {
        finish(
            w,
            ticket,
            Err("The scene worker is busy; try again.".into()),
        );
    }
}

fn finish(w: &mut World, ticket: u64, result: Result<String, String>) {
    let done = w
        .ext::<Service>()
        .and_then(|s| s.waiting.borrow_mut().1.remove(&ticket));
    if let Some(done) = done {
        done(w, result);
    }
}

pub(in crate::canvas_host) fn handle(host: &mut Host, req: Request) {
    let Request {
        items,
        name,
        poster,
        ticket,
    } = req;
    let result = (|| {
        let (tx, rx) = mpsc::channel();
        if !host.adder.pids(
            items,
            Box::new(move |p| {
                let _ = tx.send(p);
            }),
        ) {
            return Err("The canvas is closed.".to_owned());
        }
        let pids: Vec<Pid> = host.await_reply(rx)?.into_iter().flatten().collect();
        let (_, _, scene) = host.read()?;
        document(&scene, &pids, &name)
    })();
    poster.post(move |w| finish(w, ticket, result));
}

fn text_of(scene: &Scene, pid: Pid, key: &str) -> String {
    setting(scene, pid, key).unwrap_or_default().to_owned()
}

/// The composition document of placements `pids` of `scene`, named `name`.
pub(super) fn document(scene: &Scene, pids: &[Pid], name: &str) -> Result<String, String> {
    let placed: Vec<_> = pids
        .iter()
        .filter_map(|p| scene.placements.get(p))
        .collect();
    if placed.is_empty() {
        return Err("Select Sands or a group on your canvas first.".into());
    }
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in &placed {
        let at = p.pos.to_units();
        for i in 0..2 {
            lo[i] = lo[i].min(at[i] - f64::from(p.natural[i]) * 0.5);
            hi[i] = hi[i].max(at[i] + f64::from(p.natural[i]) * 0.5);
        }
    }
    let centre = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
    let mut parts = Vec::with_capacity(placed.len());
    for (i, p) in placed.iter().enumerate() {
        let title = if p.summary.title.trim().is_empty() {
            "This element"
        } else {
            p.summary.title.as_ref()
        };
        let refused = || format!("“{title}” cannot be part of a component.");
        let component = match &p.content {
            Content::Area => Component::Area {
                immunity: Default::default(),
                strength: 0,
            },
            Content::Native { kind } => match kind.as_ref() {
                crate::sands::TEXT | crate::sands::EDITABLE => {
                    let areas: serde_json::Value = serde_json::from_str(
                        setting(scene, p.pid, crate::sands::key::AREAS).unwrap_or("[]"),
                    )
                    .unwrap_or_default();
                    let text: Vec<&str> = areas
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|a| a["text"].as_str())
                        .collect();
                    Component::Text {
                        text: text.join("\n").chars().take(comp::MAX_TEXT).collect(),
                    }
                }
                crate::life::KARMA => Component::Karma {
                    search: text_of(scene, p.pid, crate::life::key::KARMA_FILTER),
                },
                crate::life::FREQUENCY => Component::Frequency {
                    search: text_of(scene, p.pid, crate::life::key::FREQUENCY_FILTER),
                },
                k if k == crate::sync::TRANSFERS.kind => Component::Transfer {
                    search: String::new(),
                },
                crate::boards::CALENDAR => Component::Calendar,
                k if k == crate::store::COMPOSITION.kind => {
                    let doc: Document = serde_json::from_str(
                        setting(scene, p.pid, crate::store::COMPOSITION_BODY).unwrap_or(""),
                    )
                    .map_err(|_| refused())?;
                    Component::Composition {
                        composition: doc.composition,
                    }
                }
                crate::records::RECORD_VIEW => Component::Record {
                    record: text_of(scene, p.pid, crate::records::UID),
                    mode: Default::default(),
                    start_call: None,
                },
                _ => return Err(refused()),
            },
            _ => return Err(refused()),
        };
        let at = p.pos.to_units();
        let side = |v: f32| (v.round() as u32).clamp(1, 10_000);
        parts.push(Part {
            settings: Default::default(),
            id: format!("part-{}", i + 1),
            position: [
                (at[0] - centre[0]).round() as i32,
                (at[1] - centre[1]).round() as i32,
            ],
            size: [side(p.natural[0]), side(p.natural[1])],
            component,
            events: Vec::new(),
        });
    }
    let doc = Document {
        format: comp::FORMAT.into(),
        composition: Composition {
            name: name.trim().into(),
            parts,
            origin: None,
        },
    };
    let body = serde_json::to_string(&doc).map_err(|e| e.to_string())?;
    comp::decode(&body)?;
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::{NewPlacement, NewWorkspace, Placement, Workspace, WorldPos, ZAt};

    fn add(
        s: &mut Scene,
        ws: Pid,
        kind: &str,
        at: [f64; 2],
        size: [f32; 2],
        settings: Vec<(Text, Value)>,
    ) -> Pid {
        let mut p = Placement::new(
            Pid::generate(),
            ws,
            Content::Native { kind: kind.into() },
            WorldPos::from_units([at[0], at[1], 0.]),
            size,
        );
        p.summary.title = "Part".into();
        let pid = p.pid;
        s.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: p,
            at: ZAt::Top,
            area: None,
            settings,
        })))
        .expect("a part");
        pid
    }

    /// A Plain text and a Karma Castle side by side become a text part and a Karma part, placed
    /// from the selection's centre at their sizes; a kind with no component is refused by name.
    #[test]
    fn the_selection_becomes_a_composition_of_its_parts() {
        let mut s = Scene::new();
        let ws = Pid::generate();
        s.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: Workspace::new(ws, "Canvas", 0),
            settings: Vec::new(),
        })))
        .expect("a workspace");
        let text = add(
            &mut s,
            ws,
            crate::sands::TEXT,
            [-200., 0.],
            [248., 184.],
            vec![(
                crate::sands::key::AREAS.into(),
                Value::Text(r#"[{"text":"Hello"}]"#.into()),
            )],
        );
        let karma = add(
            &mut s,
            ws,
            crate::life::KARMA,
            [200., 0.],
            [248., 184.],
            vec![(
                crate::life::key::KARMA_FILTER.into(),
                Value::Text("rent".into()),
            )],
        );
        let body = document(&s, &[text, karma], "Pair").expect("a document");
        let doc: Document = serde_json::from_str(&body).expect("it reads");
        assert_eq!(doc.composition.name, "Pair");
        assert_eq!(
            doc.composition.parts[0].component,
            Component::Text {
                text: "Hello".into()
            }
        );
        assert_eq!(
            doc.composition.parts[1].component,
            Component::Karma {
                search: "rent".into()
            }
        );
        assert_eq!(
            (
                doc.composition.parts[0].position,
                doc.composition.parts[1].size
            ),
            ([-200, 0], [248, 184])
        );
        let odd = add(&mut s, ws, "todo", [0., 400.], [248., 184.], Vec::new());
        assert_eq!(
            document(&s, &[text, odd], "Pair"),
            Err("“Part” cannot be part of a component.".into())
        );
        assert!(document(&s, &[], "Pair").is_err());
    }
}
