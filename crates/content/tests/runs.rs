//! Runs through the stage double (C-122): long work with progress, a Stop that shows in the turn
//! it is pressed, and data at its end (`02b` §5.1, `02f` §15, `05ag` §B).

use lince_content::bus::{Body, Envelope, MutationId, Progress, Receipt, Reply, Request};
use lince_content::harness::{StageDouble, headless_content};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Action, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::style::{LayoutStyle, TextStyle, rgba};
use lince_content::text::face_from_bytes;
use lince_content::view_state::PerItem;
use lince_content::world::World;
use lince_wire::{FontDb, Lod};
use std::rc::Rc;
use std::sync::Arc;

const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

fn double() -> StageDouble {
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    StageDouble::new(c, block, [1280.0, 800.0])
}

fn ink() -> TextStyle {
    TextStyle {
        face: 0,
        size: 14.0,
        line_height: 1.3,
        colour: rgba(20, 22, 28, 255),
    }
}

/// A simulation's report, as a component's contract with the Program would type it.
#[derive(Debug, PartialEq)]
struct Report {
    cases: u64,
}

fn status(st: Option<RunState>) -> String {
    match st {
        None => "Idle".into(),
        Some(RunState::Running(p)) if p.total > 0 => format!(
            "Running {} of {} · {}",
            p.done,
            p.total,
            p.note.as_deref().unwrap_or("")
        ),
        Some(RunState::Running(_)) => "Running…".into(),
        Some(RunState::Stopping(_)) => "Stopping…".into(),
        Some(RunState::Done(r)) => format!(
            "Done: {} cases",
            r.and_then(|r| r.get::<Report>().map(|r| r.cases))
                .unwrap_or(0)
        ),
        Some(RunState::Stopped(r)) => format!(
            "Stopped at {} cases",
            r.and_then(|r| r.get::<Report>().map(|r| r.cases))
                .unwrap_or(0)
        ),
        Some(RunState::Failed(why)) => format!("Failed: {why}"),
    }
}

fn button(w: &mut World, parent: u32, name: &'static str, f: impl Fn(&mut World) + 'static) {
    let b = w.label(parent, LayoutStyle::default(), ink(), name);
    w.semantics(
        b,
        Semantics {
            role: Role::Button,
            name: Some(name.into()),
            ..Default::default()
        },
    );
    w.on_click(b, Action::Fn(Rc::new(move |w: &mut World, _| f(w))));
}

fn send(d: &mut StageDouble, body: Body) {
    d.c.bus.push_back(Envelope { stamp: 1, body });
}

/// The panel of `05ag` §B: Start sends the run; progress shows latest-only; Stop shows
/// "Stopping…" in the very turn it is pressed and asks the Program once; the end shows its data.
/// The run is the item's: a release and a rebuild find it by its id in the item's kept state,
/// and the item's removal stops nothing more (it ended) and forgets it.
#[test]
fn stop_shows_in_the_turn_it_is_pressed_and_the_run_outlives_a_rebuild() {
    let mut d = double();
    let state: Rc<PerItem<Signal<Option<MutationId>>>> = Rc::new(PerItem::default());
    let st = state.clone();
    d.w().add_item(
        1,
        "Simulation",
        Rc::new(move |w: &mut World, item, root| {
            let current = *st.get_or_make(w, item, |w| w.signal(None::<MutationId>));
            button(w, root, "Run", move |w| {
                let id = w.run(Some(item), None, r#"{"life":"simulate","span":"1d"}"#);
                w.set(current, Some(id));
            });
            button(w, root, "Stop", move |w| {
                if let Some(id) = w.peek(current).flatten() {
                    w.stop(id);
                }
            });
            let label = w.bound_label(root, LayoutStyle::default(), ink(), move |w| {
                let st = w.get(current).and_then(|id| w.run_state(id));
                Arc::from(status(st))
            });
            w.semantics(
                label,
                Semantics {
                    role: Role::Label,
                    name: Some("status".into()),
                    ..Default::default()
                },
            );
        }),
    );
    d.place(1, [0.0, 0.0], [400.0, 120.0], Lod::Live);
    d.pump();
    d.attach();
    let shown = |d: &mut StageDouble| {
        let n = d.find(Role::Label, "status").expect("the status");
        d.c.w.text_of(n).map(|t| t.to_string()).unwrap_or_default()
    };
    assert_eq!(shown(&mut d), "Idle");
    d.click(Role::Button, "Run").unwrap();
    d.pump();
    let id = match d
        .c
        .w
        .store
        .out
        .iter()
        .rev()
        .find(|r| matches!(r, Request::Run { .. }))
    {
        Some(Request::Run {
            id,
            record: None,
            spec,
        }) if spec.contains("simulate") => *id,
        other => panic!("{other:?}"),
    };
    assert_eq!(shown(&mut d), "Running…");
    for done in [10, 20, 30] {
        send(
            &mut d,
            Body::Progress {
                id,
                progress: Progress {
                    done,
                    total: 100,
                    note: Some("best so far: 3 days".into()),
                    partial: None,
                },
            },
        );
    }
    d.pump();
    assert_eq!(shown(&mut d), "Running 30 of 100 · best so far: 3 days");
    let turns = d.c.turn;
    d.click(Role::Button, "Stop").unwrap();
    d.pump();
    assert_eq!(shown(&mut d), "Stopping…");
    assert!(d.c.turn - turns <= 2, "the click's own turn");
    d.click(Role::Button, "Stop").unwrap();
    d.pump();
    let stops =
        d.c.w
            .store
            .out
            .iter()
            .filter(|r| matches!(r, Request::Stop { id: s } if *s == id))
            .count();
    assert_eq!(stops, 1, "asked once");
    d.w().release_item(1);
    d.demand(1, Lod::Live);
    d.pump();
    assert_eq!(shown(&mut d), "Stopping…", "the run outlived its rows");
    send(
        &mut d,
        Body::Receipt(Receipt::Stopped {
            id,
            partial: Some(Reply::new(Report { cases: 30 })),
        }),
    );
    d.pump();
    assert_eq!(shown(&mut d), "Stopped at 30 cases");
    d.click(Role::Button, "Run").unwrap();
    d.pump();
    let current = *state.get(&d.c.w, 1).unwrap();
    let again = d.w().peek(current).flatten().unwrap();
    assert_ne!(again, id);
    send(
        &mut d,
        Body::Receipt(Receipt::Done {
            id: again,
            result: Ok(Some(Reply::new(Report { cases: 100 }))),
        }),
    );
    d.pump();
    assert_eq!(shown(&mut d), "Done: 100 cases");
    assert_eq!(d.c.w.store.runs.len(), 2);
    d.w().remove_item(1);
    assert!(d.c.w.store.runs.is_empty());
}
