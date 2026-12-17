//! Organ administration and social requests use the Cell's published form schemas.
use super::*;
use serde_json::json;
mod answers;
mod discovery;
mod forms;
mod identity;
mod pages;
pub enum Command {
    Identity {
        host: String,
    },
    Share {
        host: String,
        record: String,
    },
    Claims {
        subject: String,
        before: Option<String>,
    },
    Act(Value),
    Nearby {
        node: String,
        name: String,
        pair: bool,
    },
    ScanFile(String),
    ScanCamera(u32),
    Cameras,
    Qr(String),
}
/// The old Organ Castle's "Local settings" page: the Program builds the Configuration panel there
/// for this Castle's item, as the old page held the Configuration Castle.
pub struct LocalSettings(pub Rc<dyn Fn(&mut W, ItemId, Node)>);

/// The old tabs, in order; "Organs" shows first.
const TABS: [&str; 8] = [
    "Local settings",
    "Organs",
    "Nearby",
    "Add contact",
    "My devices",
    "Mail",
    "Discovery",
    "Public profile",
];
const ORGANS: usize = 1;
/// The old Castle's "Licenses and credits": its QR libraries and its social ones (the old showed
/// them as two buttons of the same name, an old bug: one button here).
const CREDITS: &[lince_components::parts::Credit] = &[
    (
        "nokhwa",
        "l1npengtul and contributors",
        include_str!("../licenses/organ/nokhwa-Apache-2.0.txt"),
    ),
    (
        "qrcode-rust",
        "Kenneth Yip and contributors",
        include_str!("../licenses/organ/qrcode-MIT.txt"),
    ),
    (
        "rqrr",
        "Wanja B. (WanzenBug), Daniel Beer, and contributors",
        include_str!("../licenses/organ/rqrr-LICENSES.txt"),
    ),
    (
        "image",
        "The image-rs developers",
        include_str!("../licenses/organ/image-MIT.txt"),
    ),
    (
        "rfd",
        "The rfd contributors",
        include_str!("../licenses/organ/rfd-MIT.txt"),
    ),
    (
        "base64",
        "Marshall Pierce and contributors",
        include_str!("../licenses/organ/base64-MIT.txt"),
    ),
    (
        "vodozemac",
        "The Matrix.org Foundation and contributors",
        include_str!("../licenses/organ/vodozemac-Apache-2.0.txt"),
    ),
];

/// Text typed in a page's editors while another page is shown (the old pages stayed built, only
/// hidden): by page and the editor's place among the page's editors, with its name.
type Drafts = Rc<RefCell<std::collections::HashMap<(usize, usize), (Option<Arc<str>>, String)>>>;

/// A page's own editors (not a Record's), in order.
fn editors(w: &W, root: Node) -> Vec<Node> {
    let mut found = Vec::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if w.fields
            .get(&n)
            .is_some_and(|f| matches!(f.binding, lince_content::world::FieldBinding::Local))
        {
            found.push(n);
        }
        let kids: Vec<Node> = w.rows.children(n).collect();
        stack.extend(kids.into_iter().rev());
    }
    found
}
fn name(w: &W, n: Node) -> Option<Arc<str>> {
    w.rows.semantics.get(&n).and_then(|s| s.name.clone())
}

/// The old Organ Castle (`native/organ_castle.rs`): "Organ", the tabs, "Reconnect" and "Licenses
/// and credits" in one wrapping row, the 14 px status, then the chosen tab's page; the credits
/// open under the page.
pub(super) fn mount(panel: &Rc<Panel>, w: &mut W, root: Node) {
    title(w, root, "Organ");
    let page = w.signal(ORGANS);
    let generation = w.signal(0u32);
    let drafts: Drafts = Rc::default();
    let shown_body = Rc::new(Cell::new(None::<Node>));
    let tabs = look::wrap_row(w, root);
    for (i, name) in TABS.into_iter().enumerate() {
        let (drafts, shown_body) = (drafts.clone(), shown_body.clone());
        let tab = look::button(w, tabs, name, move |w| {
            if let (Some(body), Some(was)) = (shown_body.get(), w.peek(page)) {
                for (k, n) in editors(w, body).into_iter().enumerate() {
                    drafts
                        .borrow_mut()
                        .insert((was, k), (self::name(w, n), value(w, n)));
                }
            }
            w.set(page, i);
        });
        w.part_key(tab, format!("organ-page-{i}"));
        if matches!(i, 1..=3) {
            w.set_navigates(tab, true);
        }
        w.effect(move |w| {
            let selected = w.get(page) == i;
            if let Some(sem) = w.rows.semantics.get_mut(&tab) {
                sem.selected = Some(selected);
            }
        });
    }
    button(w, tabs, "Reconnect", move |w| {
        let n = w.peek(generation).unwrap_or(0);
        w.set(generation, n.wrapping_add(1));
    });
    w.set(panel.status, "Connecting to the local Organ…".into());
    let status = panel.status;
    let n = w.bound_label(
        root,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(look::BODY, look::INK),
        move |w| w.get(status),
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some("Status".into()),
            live: Some(lince_content::rows::Live::Polite),
            ..Default::default()
        },
    );
    let snap = w.signal(Value::Null);
    let p = panel.clone();
    w.effect(move |w| {
        w.get(generation);
        w.untrack(|w| {
            p.watch(w, Page::Organs, move |w, v| {
                if v.is_null() {
                    return;
                }
                w.set(snap, v.clone());
                w.set(
                    status,
                    "Connected · drafts change only when you select or reload an Organ".into(),
                );
            })
        });
    });
    let selected = w.signal(None::<String>);
    let place = w.node(
        root,
        NodeKind::Box,
        look::column_layout().h(Sizing::Fill(1.)),
        Visual::NONE,
    );
    lince_components::parts::credits(w, tabs, root, CREDITS);
    let p = panel.clone();
    w.effect(move |w| {
        let shown = w.get(page);
        w.untrack(|w| {
            let body = if shown == 0 {
                w.node(
                    place,
                    NodeKind::Box,
                    look::column_layout().h(Sizing::Fill(1.)),
                    Visual::NONE,
                )
            } else {
                w.node(
                    place,
                    NodeKind::Scroll,
                    look::column_layout()
                        .h(Sizing::Fill(1.))
                        .scroll_y()
                        .gap(look::PANEL_GAP),
                    Visual::NONE,
                )
            };
            match shown {
                0 => {
                    if let Some(host) = w.ext::<LocalSettings>() {
                        (host.0)(w, p.item, body);
                    }
                }
                1 => {
                    pages::organs(&p, w, body, snap, selected);
                    identity::mount(&p, w, body);
                }
                2 => pages::nearby(&p, w, body, snap, selected, page),
                3 => pages::add_contact(&p, w, body),
                4 => pages::devices(&p, w, body, snap),
                5 => pages::mail(&p, w, body),
                6 => discovery::page(&p, w, body),
                _ => discovery::profile(&p, w, body, &json!({})),
            }
            for (k, n) in editors(w, body).into_iter().enumerate() {
                if let Some((was, text)) = drafts.borrow().get(&(shown, k))
                    && *was == name(w, n)
                    && *text != value(w, n)
                {
                    w.set_field_text(n, text);
                }
            }
            shown_body.set(Some(body));
        });
    });
}
fn operation(payload: &Value) -> Option<(&'static str, &'static str)> {
    match (
        payload["action"].as_str()?,
        payload["request"]["command"].as_str(),
    ) {
        ("social", Some("search")) => Some(("Search discovery", "search discovery")),
        ("social", Some("save-draft")) => {
            Some(("Save announcement draft", "prepare an announcement"))
        }
        ("social", Some("open-request")) => {
            Some(("Open discovery request", "open a discovery request"))
        }
        ("add-known-organ", _) => Some(("Add reviewed contact", "pair a contact")),
        ("roster-status", _) => Some(("Inspect devices", "inspect the devices")),
        ("mailbox-outbound", _) => Some(("Inspect outgoing mail", "inspect the mail")),
        _ => None,
    }
}

fn submit(panel: &Rc<Panel>, w: &mut W, payload: Value, report: Signal<Value>) {
    let event = operation(&payload).map(|(_, event)| event);
    if event.is_some_and(|event| !w.operation_allowed(event)) {
        return;
    }
    let item = panel.item;
    panel.call(w, Request::Organ(Command::Act(payload)), move |w, v| {
        let result = v.get("social").unwrap_or(v);
        w.set(report, result.clone());
        let confirmed = match event {
            Some("pair a contact") => result["paired"].is_string(),
            Some("inspect the devices") => {
                result["this_cell"].is_string() && result["has_roster"].as_bool().is_some()
            }
            Some("inspect the mail") => rows(result, "saved_outgoing")
                .iter()
                .any(|r| r["uid"].is_string()),
            Some("search discovery") => !rows(result, "results").is_empty(),
            Some("prepare an announcement") => result["record"].is_string(),
            Some("open a discovery request") => {
                result["conversation"].is_string() || result["record"].is_string()
            }
            _ => false,
        };
        if let Some(event) = event.filter(|_| confirmed) {
            w.report_operation(item, event);
        }
    });
}

/// What the Organ Castle's tests share: a headless Content over the stage double, an item whose
/// rows `build` makes in a column, laid out on a tall box.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use lince_content::harness::{StageDouble, headless_content};
    use lince_content::vocab::Lod;

    const LATO: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
    ));

    pub(crate) fn double(build: impl Fn(&mut W, ItemId, Node) + 'static) -> StageDouble {
        let mut db = lince_content::text::FontDb::default();
        db.push(
            lince_content::text::face_from_bytes(Arc::new(LATO.to_vec()), 0).expect("Lato loads"),
        );
        let (c, block) = headless_content(Arc::new(db)).expect("headless content");
        let mut d = StageDouble::new(c, block, [1920.0, 1080.0]);
        d.w().add_item(
            1,
            "Organ Castle",
            Rc::new(move |w: &mut W, item, root| {
                w.set_layout(root, look::column_layout().h(Sizing::Fit));
                build(w, item, root);
            }),
        );
        d.place(1, [0.0, 0.0], [520.0, 1000.0], Lod::Live);
        d.pump();
        d.attach();
        d.pump();
        d
    }

    /// The texts of the "trust-open" events heard from now on.
    pub(crate) fn trust_openings(d: &mut StageDouble) -> Rc<RefCell<Vec<String>>> {
        let heard: Rc<RefCell<Vec<String>>> = Rc::default();
        let h = heard.clone();
        let w = d.w();
        let (name, root) = (w.rt.event_name(lince_trust::OPEN), w.rt.root());
        w.within(root, |w| {
            w.listen(name, move |_, msg| {
                if let Some(t) = msg.payload.downcast_ref::<Arc<str>>() {
                    h.borrow_mut().push(t.to_string());
                }
            });
        });
        heard
    }
}
