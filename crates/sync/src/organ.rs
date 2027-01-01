use super::*;
use serde_json::json;
mod address;
mod answers;
mod discovery;
mod forms;
mod identity;
mod navigation;
mod overview;
mod pages;
mod pairing;
pub use navigation::{Actors, Nav, general, mount};
use navigation::{Detail, Route};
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
pub struct LocalSettings(pub Rc<dyn Fn(&mut W, ItemId, Node)>);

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
            "Xeno",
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

#[cfg(test)]
mod tests;
