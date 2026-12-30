use super::{Action, Button, Choice, Control, control::Edit, view};
use crate::store::Entry;
use lince_content::{
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind},
    style::{LayoutStyle, Sizing, Visual},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_laboratory::geist::control::project::Method;
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
use std::{rc::Rc, sync::Arc};

pub(crate) const ENTRY: Entry = Entry {
    kind: "laboratory.geist",
    name: "Geist studio",
    description: "Teach a pendulum, test a controller and compare simulated experiments in private.",
    size: [1020., 682.],
    group: StoreGroup::Castles,
};

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Pendulum,
    Chair,
    Clock,
    Tank,
    Bell,
    Room,
}

impl Page {
    const MENU: [(&'static str, Self); 6] = [
        ("Pendulum", Self::Pendulum),
        ("Chair", Self::Chair),
        ("Clock", Self::Clock),
        ("Tank", Self::Tank),
        ("Bell", Self::Bell),
        ("Room", Self::Room),
    ];

    fn prompt(self) -> &'static str {
        match self {
            Self::Pendulum => "Start with Try rule. Compare the motion with an uncontrolled swing.",
            Self::Chair => {
                "Push the chair. Compare timber with tile and look for the first slip or tip."
            }
            Self::Clock => "Run the clock in wind. Compare its timing with the calibrated clock.",
            Self::Tank => "Run the tank. Find the observation that changes the pumping decision.",
            Self::Bell => {
                "Plan one strike. Keep the neighboring bell clear and check the late start."
            }
            Self::Room => {
                "Welcome a visitor. Find the first change in the two pendulums and the light."
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Station {
    pub(super) pid: Pid,
    page: Page,
    degrees: i64,
}

pub(crate) fn declare(
    w: &mut World,
    item: ItemId,
    title: &str,
    pid: Pid,
    settings: &[(Text, Value)],
) {
    let mut station = Station {
        pid,
        page: Page::Pendulum,
        degrees: 45,
    };
    for (key, value) in settings {
        match (&**key, value) {
            ("geist.study", Value::Text(name)) => {
                if let Some((_, page)) = Page::MENU
                    .iter()
                    .find(|(label, _)| label.eq_ignore_ascii_case(name))
                {
                    station.page = *page;
                }
            }
            ("geist.angle", Value::Int(degrees)) if (-170..=170).contains(degrees) => {
                station.degrees = *degrees
            }
            _ => {}
        }
    }
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| {
            let header = w.signal(Arc::from(ENTRY.name));
            super::mount(w, root, header, Some(station));
        }),
    );
}

pub(super) fn layout(w: &mut World, root: NodeIdx) -> (NodeIdx, NodeIdx) {
    let body = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .gap(10.)
            .pad(12.)
            .clip(),
        look::panel_visual(),
    );
    let mut column = |width| {
        w.node(
            body,
            NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(width))
                .h(Sizing::Fill(1.))
                .gap(8.)
                .pad(6.)
                .scroll_y(),
            Visual::NONE,
        )
    };
    (column(0.38), column(0.62))
}

impl Station {
    pub(super) fn build(
        self,
        w: &mut World,
        controls: NodeIdx,
        output: NodeIdx,
        status: Signal<Arc<str>>,
        busy: Signal<bool>,
        picture: Signal<Option<Arc<view::Timeline>>>,
        control: Rc<Control>,
        button: Rc<Button>,
    ) {
        let selected = w.signal(self.page);
        let fields = w.signal(None::<(NodeIdx, NodeIdx)>);
        let draft = w.signal(("-2*x0 - 0.4*x1".to_owned(), self.degrees.to_string()));
        w.set(status, self.page.prompt().into());
        if self.page == Page::Pendulum {
            w.set(picture, Some(view::lesson(self.degrees)));
        }
        look::heading(w, controls, "Geist  /  Experiments");
        let row = look::wrap_row(w, controls);
        for (title, page) in Page::MENU {
            look::button(w, row, title, move |w| {
                if w.peek(busy) != Some(false) || w.peek(selected) == Some(page) {
                    return;
                }
                if let Some(Some((rule, angle))) = w.peek(fields) {
                    let text = (look::field_text(w, rule), look::field_text(w, angle));
                    w.set(draft, text);
                    w.set(fields, None);
                }
                w.set(selected, page);
                w.set(status, Arc::from(page.prompt()));
                w.set(picture, None);
            });
        }
        look::keyed(
            w,
            controls,
            move |w| vec![w.get(selected)],
            move |w, parent, page| {
                let body = look::column(w, parent, 6.);
                if *page == Page::Pendulum {
                    let (rule, angle) = w.peek(draft).unwrap();
                    let pair = pendulum(w, body, button.as_ref(), &rule, &angle);
                    w.set(fields, Some(pair));
                } else {
                    study(w, body, button.as_ref(), *page);
                }
                body
            },
        );
        look::value_label(
            w,
            output,
            LayoutStyle::default().w(Sizing::Fill(1.)),
            look::BODY,
            look::INK,
            "Geist status",
            move |w| w.get(status),
        );
        look::keyed(
            w,
            output,
            move |w| vec![w.get(busy)],
            move |w, parent, active| {
                let row = look::wrap_row(w, parent);
                if *active {
                    let control = control.clone();
                    look::button(w, row, "Cancel Geist", move |w| {
                        if let Some(job) = control.0.borrow().as_ref() {
                            job.stop();
                            w.set(status, Arc::from("Cancellation requested."));
                        }
                    });
                } else {
                    look::paragraph(
                        w,
                        row,
                        look::SMALL,
                        look::MUTED,
                        "Local simulation  ·  Private results",
                    );
                }
                row
            },
        );
    }
}

fn actions(w: &mut World, parent: NodeIdx, button: &Button, commands: &[(&str, Action)]) {
    let row = look::wrap_row(w, parent);
    for (label, action) in commands {
        let command = action.clone();
        button(w, row, label, Box::new(move |_| command.clone()));
    }
}

fn pendulum(
    w: &mut World,
    parent: NodeIdx,
    button: &Button,
    source: &str,
    degrees: &str,
) -> (NodeIdx, NodeIdx) {
    use Action::Control as C;
    look::heading(w, parent, "01   Teach the pendulum");
    let rule = look::field(w, parent, "Teacher rule", source, 512);
    look::paragraph(
        w,
        parent,
        look::SMALL,
        look::MUTED,
        "x0 is angle in radians. x1 is angular velocity. The rule sets torque.",
    );
    let row = look::wrap_row(w, parent);
    for (label, record) in [("Try rule", false), ("Record teacher", true)] {
        button(
            w,
            row,
            label,
            Box::new(move |w| {
                C(Edit::Practice {
                    rule: look::field_text(w, rule),
                    record,
                })
            }),
        );
    }
    actions(
        w,
        parent,
        button,
        &[
            (
                "Fit one epoch",
                C(Edit::Train {
                    method: Method::Demonstrations,
                    one: true,
                    warm: false,
                }),
            ),
            ("Next epoch", C(Edit::Resume(true))),
            ("Training history", C(Edit::History)),
        ],
    );
    look::heading(w, parent, "02   Test a different start");
    let angle = look::field(w, parent, "Starting angle (degrees)", degrees, 12);
    let row = look::wrap_row(w, parent);
    button(
        w,
        row,
        "Test both",
        Box::new(move |w| {
            C(Edit::Challenge {
                degrees: look::field_text(w, angle),
                rule: look::field_text(w, rule),
            })
        }),
    );
    button(w, row, "Swap models", Box::new(|_| C(Edit::Swap)));
    actions(
        w,
        parent,
        button,
        &[
            ("Compare controller", C(Edit::Compare)),
            ("Replay controller", C(Edit::Replay)),
        ],
    );
    look::heading(w, parent, "03   Keep your pick");
    actions(
        w,
        parent,
        button,
        &[
            ("Preview controller", C(Edit::Preview)),
            ("Keep controller", C(Edit::Keep)),
            ("Reopen controller", C(Edit::Reopen)),
            ("Undo controller", C(Edit::Undo)),
        ],
    );
    look::paragraph(
        w,
        parent,
        look::SMALL,
        look::MUTED,
        "Save training before swapping models or starting a new lesson. Reset leaves saved work intact.",
    );
    actions(
        w,
        parent,
        button,
        &[
            ("Save session", C(Edit::Save)),
            ("Restore session", C(Edit::Restore)),
            ("Reset lesson", C(Edit::ResetLesson)),
        ],
    );
    (rule, angle)
}

fn study(w: &mut World, parent: NodeIdx, button: &Button, page: Page) {
    use super::studio::Condition;
    use Action::{RunStudy as Run, ShowCondition as Show};
    let (title, help, experiments): (&str, &str, &[(&str, Action)]) = match page {
        Page::Chair => (
            "Can a chair catch itself?",
            "Push the chair, then select a floor and force. Use Next result to compare the original chair, a repair, counterforce and moving ballast.",
            &[("Push chair", Run(Choice::Chair))],
        ),
        Page::Clock => (
            "Time in a gust",
            "Run the clock to see how its frame moves. Choose Compare gusts to test four designs. Change the wind and compare their motion, work and interventions.",
            &[
                ("Run clock", Run(Choice::Clock)),
                ("Compare gusts", Run(Choice::Wind)),
                ("Fit gains", Run(Choice::Karma)),
            ],
        ),
        Page::Tank => (
            "Pump now or wait for rain?",
            "Compare pumping immediately with waiting on wet and dry days. Follow the water level and compare the cost.",
            &[("Run tank", Run(Choice::Tank))],
        ),
        Page::Bell => (
            "Ring just one bell",
            "The simulator checks the proposed pushes. Play the trace and compare the outcome with a start just 20 ms before the deadline.",
            &[("Plan bell", Run(Choice::Bell))],
        ),
        Page::Room => (
            "A visitor in the room",
            "Try a different behavior. Switch between the ordinary room and the chosen behavior at the same time sample.",
            &[
                ("Welcome visitor", Run(Choice::Welcome)),
                ("Shy", Run(Choice::Shy)),
                ("Synchronize", Run(Choice::Careful)),
                ("Four flashes", Run(Choice::Communicating)),
            ],
        ),
        Page::Pendulum => return,
    };
    look::heading(w, parent, title);
    look::paragraph(w, parent, look::BODY, look::INK, help);
    actions(w, parent, button, experiments);
    match page {
        Page::Chair => actions(
            w,
            parent,
            button,
            &[
                ("Tile · 20 N", Show(Condition::Tile)),
                ("Timber · 20 N", Show(Condition::Timber)),
                ("Tile · 30 N", Show(Condition::HardTile)),
                ("Timber · 30 N", Show(Condition::HardTimber)),
            ],
        ),
        Page::Clock => actions(
            w,
            parent,
            button,
            &[
                ("Reference gust", Show(Condition::Reference)),
                ("Reversed gust", Show(Condition::Reversed)),
                ("Shifted gust", Show(Condition::Shifted)),
            ],
        ),
        _ => {}
    }
    look::heading(w, parent, "Review the latest trial");
    look::paragraph(
        w,
        parent,
        look::SMALL,
        look::MUTED,
        "The five studies share a result history in this studio. Reopen retrieves the last result you kept.",
    );
    if matches!(page, Page::Chair | Page::Clock) {
        actions(w, parent, button, &[("Next result", Action::Next)]);
    }
    actions(
        w,
        parent,
        button,
        &[
            ("Show evidence", Action::Evidence),
            ("Replay result", Action::Replay),
            ("Keep result", Action::Keep),
            ("Reopen result", Action::Reopen),
            ("Undo Keep", Action::Undo),
            ("Discard trial", Action::Discard),
        ],
    );
}
