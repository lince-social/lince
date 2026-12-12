//! An observation belongs to one local reference revision, just like a private
//! annotation. Only the opaque revision hash is retained in the placement.
//! Never send observation text to the lesson, the public source or the context.
use super::*;
use lince_content::reactive::Signal;
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

#[derive(Clone, Copy)]
pub(super) struct Origin {
    pub item: lince_content::vocab::ItemId,
    pub workspace: Option<lince_scene::Pid>,
}

impl Origin {
    pub fn local(self, w: &World) -> bool {
        w.items.contains_key(&self.item)
            && !w.is_inert(self.item)
            && w.cell_source(self.item).is_none()
            && self
                .workspace
                .is_some_and(|id| crate::practice::source(w, id).is_none())
    }

    fn active(self, w: &World, directory: &Path) -> bool {
        self.local(w)
            && crate::workspace::active(w) == self.workspace
            && w.items[&self.item].demand == lince_wire::Lod::Live
            && w.ext::<Library>().is_some_and(|lib| lib.0 == directory)
    }
}

pub(super) const HUMERUS: &str = "FMA23131";
pub(super) const LESSON: &str = "Shoulder lesson";
pub(super) const ABOVE: &str = "Shoulder from above";

const SOURCE_PATH: &str =
    "ergon/gaia/medicine/orthopedics/shoulder/anatomy/Bones-and-landmarks.lingua";

pub(super) fn reading(w: &mut World) {
    let installed = lince_practice::content::location()
        .and_then(|value| lince_resources::address(&value).ok())
        .and_then(|url| {
            let path = if url.path().ends_with("/instinct/Instinct.lingua") {
                format!("../{SOURCE_PATH}")
            } else {
                SOURCE_PATH.to_owned()
            };
            url.join(&path).ok()
        })
        .filter(|url| url.scheme() != "file" || url.to_file_path().is_ok_and(|p| p.is_file()));
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../institute/trails")
        .join(SOURCE_PATH);
    let Some(mut url) = installed.or_else(|| {
        let local = path.canonicalize().ok()?;
        let address = lince_resources::Reference::path(&local).ok()?;
        lince_resources::address(&address.target).ok()
    }) else {
        w.notices
            .push("Install the Medicine Trail or set LINCE_CONTENT to its Trails folder.".into());
        return;
    };
    url.set_fragment(Some(lince_insight::source::SHOULDER_BONES));
    let event = w.rt.event_name(lince_insight::source::OPEN_SOURCE);
    w.emit(w.rt.root(), event, Rc::new(Arc::<str>::from(url.as_str())));
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(super) struct Observation {
    person: String,
    site: String,
    date: String,
    measure: String,
    value: String,
    unit: String,
    source: String,
}

fn valid_text(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

impl Observation {
    fn validate(&self) -> Result<(), String> {
        let date = chrono::NaiveDate::parse_from_str(&self.date, "%Y-%m-%d")
            .map_err(|_| "Use a calendar date in YYYY-MM-DD format.")?;
        if self.date.len() != 10 || date.to_string() != self.date || self.date.starts_with("0000") {
            return Err("Use a calendar date in YYYY-MM-DD format.".into());
        }
        if !valid_text(&self.person, 128)
            || !valid_text(&self.site, 256)
            || !valid_text(&self.measure, 128)
            || !valid_text(&self.value, 512)
            || !valid_text(&self.source, 256)
        {
            return Err(
                "Enter a person, measurement, result and source using short, plain text.".into(),
            );
        }
        if !self.unit.is_empty()
            && (!valid_text(&self.unit, 48) || self.value.parse::<serde_json::Number>().is_err())
        {
            return Err(
                "A measurement with units needs a number. Leave the unit empty for text.".into(),
            );
        }
        Ok(())
    }

    /// Explicit R4 subset. The private note and unrelated observations never
    /// accompany the one result the owner chooses to copy.
    fn fhir(&self, pack: &str) -> Result<Json, String> {
        self.validate()?;
        let mut value = json!({
            "resourceType":"Observation", "status":"final",
            "subject":{"identifier":{"value":self.person}},
            "effectiveDateTime":self.date,
            "bodySite":{"text":self.site, "coding":[{
                "system":format!("urn:lince:anatomy:blake3:{pack}"), "code":self.site
            }]},
            "code":{"text":self.measure}, "performer":[{"display":self.source}]
        });
        if self.unit.is_empty() {
            value["valueString"] = json!(self.value);
        } else {
            let number = self
                .value
                .parse::<serde_json::Number>()
                .map_err(|_| "Invalid number.")?;
            value["valueQuantity"] = json!({"value":number, "unit":self.unit});
        }
        Ok(value)
    }

    fn from_fhir(input: &str, pack: &str) -> Result<Self, String> {
        let error =
            "Use a single Lince R4 Observation with a full date and a text or quantity result.";
        if input.len() > 8192 {
            return Err(error.into());
        }
        let data: Json = serde_json::from_str(input).map_err(|_| error)?;
        let get = |path: &str| {
            data.pointer(path)
                .and_then(Json::as_str)
                .map(str::to_owned)
                .ok_or(error)
        };
        let (value, unit) = if let Some(number) = data.pointer("/valueQuantity/value") {
            (number.to_string(), get("/valueQuantity/unit")?)
        } else {
            (get("/valueString")?, String::new())
        };
        let observation = Self {
            person: get("/subject/identifier/value")?,
            site: get("/bodySite/text")?,
            date: get("/effectiveDateTime")?,
            measure: get("/code/text")?,
            source: get("/performer/0/display")?,
            value,
            unit,
        };
        // Refuse unhandled components, coding, qualifiers and other content
        // rather than silently dropping part of a clinical document.
        if observation.fhir(pack)? != data {
            return Err(error.into());
        }
        Ok(observation)
    }

    fn line(&self) -> String {
        format!(
            "{} · {} · {} {} · {}",
            self.date, self.measure, self.value, self.unit, self.source
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Add,
    History,
    Import,
    Copy,
}

struct Reply {
    head: Text,
    message: Text,
    clipboard: Option<String>,
}

fn act(
    directory: &Path,
    current: Text,
    structure: &str,
    action: Action,
    [person, date, measure, value, unit, source, fhir]: [String; 7],
) -> Result<Reply, String> {
    let _guard = STORE.lock().map_err(|_| "Reference store unavailable")?;
    let mut chunks = private_chunks(directory)?;
    let mut saved = reopen(&mut chunks, &current)?;
    let reference = Reference::open(&saved.pack).map_err(|e| e.to_string())?;
    let pack = blake3::hash(saved.pack.as_bytes()).to_hex();
    let site = reference
        .find(structure.trim())
        .ok_or("Choose a named structure on the pinned reference.")?
        .id
        .clone();
    if !valid_text(&person, 128) {
        return Err("Enter a local person identifier first.".into());
    }
    let mut next = current;
    if action == Action::Add || action == Action::Import {
        let item = if action == Action::Import {
            Observation::from_fhir(&fhir, &pack)?
        } else {
            Observation {
                person: person.clone(),
                site: site.clone(),
                date,
                measure,
                value,
                unit,
                source,
            }
        };
        item.validate()?;
        if item.person != person || item.site != site {
            return Err("The imported person or structure differs from the selection.".into());
        }
        if !saved.observations.contains(&item) {
            if saved.observations.len() >= anatomy::MAX_ANNOTATIONS {
                return Err("The private observation list is full.".into());
            }
            saved.observations.push(item);
            next = persist(&mut chunks, &saved)?;
        }
    }
    let mut timeline = saved
        .observations
        .iter()
        .filter(|obs| obs.person == person && obs.site == site)
        .collect::<Vec<_>>();
    timeline.sort_by(|a, b| a.date.cmp(&b.date));
    if action == Action::Copy {
        let newest = timeline
            .last()
            .ok_or("No observations for this person and structure.")?;
        return Ok(Reply {
            head: next,
            message: "Copied the latest observation to the system clipboard.".into(),
            clipboard: Some(newest.fhir(&pack)?.to_string()),
        });
    }
    let mut lines = vec![format!(
        "{} · {} · {}",
        person,
        site,
        if timeline.len() == 1 {
            "1 observation".to_string()
        } else {
            format!("{} observations", timeline.len())
        }
    )];
    lines.extend(timeline.into_iter().rev().map(Observation::line));
    Ok(Reply {
        head: next,
        message: lines.join("\n").into(),
        clipboard: None,
    })
}

pub(super) fn panel(
    w: &mut World,
    body: NodeIdx,
    directory: PathBuf,
    head: Head,
    structure: NodeIdx,
    busy: Signal<bool>,
    origin: Origin,
) {
    let open = w.signal(false);
    let root = directory.clone();
    look::button(w, body, "Private health observations", move |w| {
        if !w.get(busy) && origin.active(w, &root) {
            let next = !w.get(open);
            w.set(open, next);
        }
    });
    let slot = look::column(w, body, 5.);
    w.effect(move |w| {
        if !w.get(open) {
            return;
        }
        edit(w, slot, directory.clone(), head, structure, busy, origin);
    });
}

fn edit(
    w: &mut World,
    slot: NodeIdx,
    directory: PathBuf,
    head: Head,
    structure: NodeIdx,
    busy: Signal<bool>,
    origin: Origin,
) {
    look::paragraph(
        w,
        slot,
        look::SMALL,
        look::INK,
        "Local to this arm revision. Use a Person UID or a private alias. Closing this section hides the entries. Anyone with access to the same local data can reopen them.",
    );
    let person = look::field(w, slot, "Local person identifier", "", 128);
    let history = w.signal(Text::from(""));
    let row = look::wrap_row(w, slot);
    let timeline = look::status(w, slot, "Private timeline", move |w| w.get(history));
    if let Some(role) = w.rows.semantics.get_mut(&timeline) {
        // Keep the timeline readable on request, without a live announcement.
        role.live = None;
    }
    let date = look::field(
        w,
        slot,
        "Observation date (YYYY-MM-DD)",
        &chrono::Local::now().date_naive().to_string(),
        10,
    );
    let measure = look::field(w, slot, "Observation name", "", 128);
    let value = look::field(w, slot, "Observed value or text", "", 512);
    let unit = look::field(w, slot, "Unit for a numeric value", "", 48);
    let source = look::field(w, slot, "Recorded by", "", 256);
    let add = look::wrap_row(w, slot);
    look::paragraph(
        w,
        slot,
        look::SMALL,
        look::INK,
        "Only copy a result you intend to share. The clipboard makes the latest observation for this person and structure, including their identifier, available to other programs.",
    );
    let fhir = look::field(w, slot, "Lince FHIR R4 Observation JSON", "", 8192);
    // Do not expose imported identifiers and values to generic field readers,
    // selection copying or the input method's surrounding-text buffer.
    if let Some(field) = w.fields.get_mut(&fhir) {
        field.field.secret = true;
    }
    if let Some(role) = w.rows.semantics.get_mut(&fhir) {
        role.secret = true;
    }
    let exchange = look::wrap_row(w, slot);
    let fields = [person, date, measure, value, unit, source, fhir];
    let mut selection = None;
    w.effect(move |w| {
        let now = (
            w.field_value(person).map(|(text, _)| text),
            w.field_value(structure).map(|(text, _)| text),
        );
        if selection.as_ref() == Some(&now) {
            return;
        }
        if selection.replace(now).is_some() {
            for field in [measure, value, unit, source, fhir] {
                w.set_field_text(field, "");
            }
            w.set(history, Text::from(""));
        }
    });
    for (action, parent, label) in [
        (Action::History, row, "Show timeline"),
        (Action::Add, add, "Save observation"),
        (Action::Import, exchange, "Import FHIR observation"),
        (Action::Copy, exchange, "Copy latest FHIR observation"),
    ] {
        let directory = directory.clone();
        look::button(w, parent, label, move |w| {
            if w.get(busy) || !origin.active(w, &directory) {
                return;
            }
            let current = w.get(head);
            let revision = current.clone();
            let root = directory.clone();
            let directory = directory.clone();
            let name = look::field_text(w, structure);
            let before = fields.map(|f| look::field_text(w, f));
            let args = before.clone();
            let site = name.clone();
            w.set(busy, true);
            w.job(
                move || act(&directory, current, &name, action, args),
                move |w, done| {
                    if w.peek(busy).is_none() {
                        return;
                    }
                    w.set(busy, false);
                    if w.peek(head).as_ref() != Some(&revision) || !origin.local(w) {
                        return;
                    }
                    let unchanged = origin.active(w, &root)
                        && w.peek(history).is_some()
                        && look::field_text(w, structure) == site
                        && fields.map(|f| look::field_text(w, f)) == before;
                    match done {
                        Ok(reply) => {
                            w.set(head, reply.head);
                            if unchanged {
                                if let Some(text) = reply.clipboard {
                                    w.copy_text(&text);
                                }
                                w.set(history, reply.message);
                                if action == Action::Import {
                                    w.set_field_text(fhir, "");
                                }
                            }
                        }
                        Err(e) if unchanged => w.set(history, e.into()),
                        Err(_) => (),
                    }
                },
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shoulder_lesson_highlights_the_same_bone_and_keeps_dated_records_private() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("journal");
        let args = || ["", "", HUMERUS, "45", ""].map(String::from);
        let side = run(&path, Text::from(""), LESSON, args()).unwrap();
        assert!(side.picture.is_some() && side.report.contains(HUMERUS));
        let above = run(&path, side.head.clone(), ABOVE, args()).unwrap();
        assert!(above.picture.is_some() && above.report.contains("top"));
        assert_eq!(above.head, side.head);
        let fields = |who, when, number| {
            [who, when, "reach", number, "cm", "demo source", ""].map(String::from)
        };
        let first = act(
            &path,
            side.head,
            HUMERUS,
            Action::Add,
            fields("demo", "2026-03-02", "3"),
        )
        .unwrap();
        let second = act(
            &path,
            first.head,
            HUMERUS,
            Action::Add,
            fields("demo", "2026-03-01", "2"),
        )
        .unwrap();
        assert!(
            second.message.find("2026-03-02").unwrap() < second.message.find("2026-03-01").unwrap()
        );
        let current = second.head;
        let inspect = |person, site| {
            act(
                &path,
                current.clone(),
                site,
                Action::History,
                fields(person, "", ""),
            )
            .unwrap()
            .message
        };
        assert!(inspect("demo", HUMERUS).contains("2 observations"));
        assert!(!inspect("other", HUMERUS).contains("demo source"));
        assert!(!inspect("demo", bodyparts::DEFAULT).contains("demo source"));
        assert!(run(&path, current.clone(), "Pin BodyParts3D arm", args()).is_err());
        for action in ["Fiote context", "Reopen", LESSON, ABOVE] {
            let view = run(&path, current.clone(), action, args()).unwrap();
            assert_eq!(view.head, current);
            for private in ["demo source", "2026-03-02", "valueQuantity"] {
                assert!(!view.report.contains(private));
            }
        }
        assert!(
            act(
                &path,
                current.clone(),
                HUMERUS,
                Action::Add,
                fields("demo", "2026-02-30", "9")
            )
            .is_err()
        );
        let copy = act(
            &path,
            current.clone(),
            HUMERUS,
            Action::Copy,
            fields("demo", "", ""),
        )
        .unwrap()
        .clipboard
        .unwrap();
        let pack = blake3::hash(bodyparts::pin().unwrap().pack.as_bytes()).to_hex();
        assert!(Observation::from_fhir(&copy, "different-reference").is_err());
        let obs = Observation::from_fhir(&copy, &pack).unwrap();
        assert_eq!(obs.value, "3");
        let mut input = fields("demo", "", "");
        input[6] = copy;
        let retried = act(
            &path,
            current.clone(),
            HUMERUS,
            Action::Import,
            input.clone(),
        )
        .unwrap();
        assert_eq!(retried.head, current);
        input[0] = "other".into();
        assert!(act(&path, current, HUMERUS, Action::Import, input).is_err());
    }

    #[test]
    fn free_text_fhir_roundtrip_rejects_unhandled_data_and_non_numbers_with_units() {
        let mut item = Observation {
            person: "demo".into(),
            site: HUMERUS.into(),
            date: "2026-12-01".into(),
            measure: "note".into(),
            value: "fictional example".into(),
            unit: String::new(),
            source: "example".into(),
        };
        let pack = blake3::hash(b"test-pack").to_hex();
        let mut value = item.fhir(&pack).unwrap();
        assert_eq!(
            Observation::from_fhir(&value.to_string(), &pack).unwrap(),
            item
        );
        value["component"] = json!([{"code":{"text":"another reading"}}]);
        assert!(Observation::from_fhir(&value.to_string(), &pack).is_err());
        item.unit = "cm".into();
        assert!(item.validate().is_err());
    }
}
