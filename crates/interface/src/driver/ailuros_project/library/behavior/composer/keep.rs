//! A project draft is inert. An archive save takes it along like other
//! editable sources. No picker grant, external path or share consent travels.
use super::*;
use crate::driver::ailuros_project::{Ask, apply_edit, pick, studies};
use lince_ailuros_project::session::Edit as ProjectEdit;
use serde::{Deserialize, Serialize};

const SCHEMA: &str = "ailuros.component-draft/1";
const MAX_BYTES: usize = 768 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    schema: String,
    component: ComponentDraft,
    map: String,
    graph: Option<String>,
    selected: Option<String>,
    refused: Option<String>,
}
struct Opened {
    draft: ComponentDraft,
    map: String,
    selected: Option<Authored>,
    editor: Editor,
    refused: Option<String>,
}
fn text(bytes: Vec<u8>) -> Result<String, String> {
    String::from_utf8(bytes).map_err(|e| e.to_string())
}
fn prepare(lib: &Library, map: String) -> Result<Vec<u8>, String> {
    let component = component(lib)?;
    let selected = lib
        .model
        .borrow()
        .as_ref()
        .map(|a| text(a.bytes.clone()))
        .transpose()?;
    let graph = lib
        .composer
        .borrow()
        .graph
        .as_ref()
        .map(|d| text(d.bytes()?))
        .transpose()?;
    let doc = Saved {
        schema: SCHEMA.into(),
        component,
        map,
        selected,
        graph,
        refused: lib.refused.borrow().clone(),
    };
    let mut bytes = serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    restore(&bytes)?;
    Ok(bytes)
}
fn restore(bytes: &[u8]) -> Result<Opened, String> {
    if bytes.len() > MAX_BYTES {
        return Err("This draft exceeds 768 KiB.".into());
    }
    let Saved {
        schema,
        component: draft,
        map,
        graph,
        selected,
        refused,
    } = serde_json::from_slice(bytes).map_err(|e| format!("Component draft · {e}"))?;
    if schema != SCHEMA || map.len() > 8192 || refused.as_ref().is_some_and(|s| s.len() > 32768) {
        return Err("Unsupported or oversized component draft.".into());
    }
    draft.check_draft()?;
    let selected = match (&draft.model, selected) {
        (Some(link), Some(source)) => {
            let bytes = source.into_bytes();
            let d = model::parse(&bytes).map_err(|e| e.to_string())?;
            d.check(&model::Limits::default())
                .map_err(|e| e.to_string())?;
            let filename = link
                .file
                .strip_prefix("experiments/")
                .and_then(|s| s.strip_suffix(".json"))
                .ok_or("Unexpected draft model path.")?;
            if !d.missing().is_empty()
                || filename.len() > 180
                || filename.is_empty()
                || !filename
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
                || !(filename == d.id || filename == format!("{}-r{}", d.id, d.revision))
            {
                return Err(
                    "This model has unresolved names or a mismatched project identity.".into(),
                );
            }
            let a = Authored {
                definition: d,
                bytes,
                file: link.file.clone(),
            };
            same_link(&draft, &a)?;
            Some(a)
        }
        (None, None) => None,
        _ => return Err("A saved selection requires both the model and its terminal map.".into()),
    };
    let mut editor = Editor::default();
    if let Some(g) = graph {
        let d = Draft::read(g.as_bytes())?;
        let bytes = d.bytes()?;
        if selected.as_ref().is_some_and(|a| a.bytes == bytes) {
            editor.linked = Some(sha256_hex(&bytes));
        }
        editor.graph = Some(d);
    }
    Ok(Opened {
        draft,
        map,
        editor,
        selected,
        refused,
    })
}

fn path(id: &str) -> Result<String, String> {
    studies::name(id)?;
    Ok(format!("experiments/drafts/{id}.json"))
}

pub(crate) fn save_controls(w: &mut World, row: NodeIdx, v: &Rc<Castle>, map: NodeIdx) {
    let id = super::super::super::field(w, row, "Draft name", "working", 120.);
    action(w, row, v, "Save draft", move |w, v, s| {
        let path = path(&string(w, id))?;
        let bytes = prepare(&s.work.library, string(w, map))?;
        if let Some(old) = s.session.borrow().bytes_of(&path) {
            if old == bytes {
                return Ok(format!("Draft kept · {path} is current."));
            }
            restore(old).map_err(|_| {
                format!(
                    "{path} is occupied by another or unreadable source. Choose a new draft name."
                )
            })?;
        }
        apply_edit(
            w,
            v,
            s,
            &format!("Draft kept · {path} · save the project to carry this draft"),
            ProjectEdit::Source { path, bytes },
        );
        Ok(String::new())
    });
    action(w, row, v, "Restore draft", move |w, _, s| {
        let path = path(&string(w, id))?;
        let saved = restore(
            s.session
                .borrow()
                .bytes_of(&path)
                .ok_or_else(|| format!("No component draft at {path}."))?,
        )?;
        let lib = &s.work.library;
        let message = format!(
            "Restored {} · {} pins · {} pads",
            saved.draft.name,
            saved.draft.pins.len(),
            saved.draft.pads.len()
        );
        w.set_field_text(map, &saved.map);
        lib.component.replace(Some(saved.draft));
        lib.model.replace(saved.selected);
        lib.composer.replace(saved.editor);
        lib.refused.replace(saved.refused);
        lib.terminal.take();
        lib.previewed.take();
        Ok(message)
    });
}

#[derive(PartialEq, Eq, Debug)]
pub(super) struct Permission {
    digest: String,
    credit: String,
    terms: String,
}
impl Permission {
    fn review(editor: &Editor, [credit, terms]: [String; 2]) -> Result<Self, String> {
        let a = editor.checked()?;
        let source = &a.definition.provenance;
        if [&credit, &terms]
            .into_iter()
            .any(|s| s.trim().is_empty() || s.len() > 320 || s.chars().any(char::is_control))
        {
            return Err(
                "Supply the author and permitted reuse terms before approving a community copy."
                    .into(),
            );
        }
        if source.reuse_terms.is_some()
            || source.digest.is_some()
            || !matches!(
                source.origin.as_str(),
                "Behavior editor" | "authored in New component → Behavior"
            )
        {
            return Err("This copy carries third-party provenance. Review its source and permission through Parts before distributing it.".into());
        }
        Ok(Self {
            digest: sha256_hex(&a.bytes),
            credit,
            terms,
        })
    }
    fn copy(&self, editor: &Editor) -> Result<String, String> {
        if editor.share.as_ref() != Some(self) || editor.current()? != self.digest {
            return Err(
                "Review and approve this exact graph, author and reuse terms first.".into(),
            );
        }
        let mut doc = editor.graph()?.document().clone();
        doc["provenance"]["origin"] = format!("Community copy by {}", self.credit).into();
        doc["provenance"]["reuse_terms"] = self.terms.clone().into();
        doc["provenance"]["digest"] = self.digest.clone().into();
        let a = super::super::read_back(&editor.id()?.0, &doc)?;
        text(a.bytes)
    }
}
pub(super) fn distribution(w: &mut World, parent: NodeIdx, v: &Rc<Castle>) {
    let row = look::wrap_row(w, parent);
    let view = v.clone();
    look::button(w, row, "Open personal model", move |w| {
        let Some(s) = view.shared(w) else {
            return view.say(w, "Open a project first.");
        };
        let ask = Ask::BehaviorModel {
            attachment: w.get(view.attached),
            turn: w.get(s.turn),
        };
        pick(w, view.item, ask);
    });
    action(w, row, v, "Publish personal revision", move |w, v, s| {
        let a = s.work.library.composer.borrow().checked()?;
        let id = format!("{}-r{}", a.definition.id, a.definition.revision);
        studies::export::request(w, v, &id, vec![("behavior.json", text(a.bytes)?)]);
        Ok(String::new())
    });
    records::section(w, parent, v, "Community copy", |w, p, v| {
        look::status(w, p, "Community rights", |_| {
            "Only approve your own work with permission to distribute it. A copy includes the credit and terms you choose. Export writes to the folder you select.".into()
        });
        let rights = fields(w, p, [("Credit", "", 170.), ("Reuse terms", "", 240.)]);
        let row = look::wrap_row(w, p);
        action(w, row, v, "Approve community copy", move |w, _, s| {
            let mut ed = s.work.library.composer.borrow_mut();
            ed.share = Some(Permission::review(&ed, values(w, rights))?);
            Ok("Community copy approved for this revision. Choose Export community copy to make it.".into())
        });
        action(w, row, v, "Cancel sharing", move |_, _, s| {
            s.work.library.composer.borrow_mut().share = None;
            Ok("Community approval cleared.".into())
        });
        action(w, row, v, "Export community copy", move |w, v, s| {
            let mut ed = s.work.library.composer.borrow_mut();
            let approval = Permission::review(&ed, values(w, rights))?;
            let copy = approval.copy(&ed)?;
            let (id, rev) = ed.id()?;
            ed.share = None;
            drop(ed);
            studies::export::request(
                w,
                v,
                &format!("{id}-r{rev}"),
                vec![("community.json", copy)],
            );
            Ok(String::new())
        });
        show_value(w, p, v, "Sharing decision", |ed| {
            Ok(match &ed.share {
                Some(a) => format!("Approved · {} · {} · {}", a.credit, a.terms, a.digest),
                None => "Private".into(),
            })
        });
    });
}

pub(crate) fn granted(
    w: &mut World,
    v: &Rc<Castle>,
    source: &str,
    name: &str,
    attachment: u64,
    turn: u64,
) {
    let v = v.clone();
    let name = name.to_owned();
    crate::driver::ailuros_project::fetch_bounded(
        w,
        source,
        model::MAX_DOCUMENT_BYTES as u64,
        move |w, reply| {
            if v.gone.get() {
                return;
            }
            let Some(s) = v.shared(w) else { return };
            if w.get(v.attached) != attachment || w.get(s.turn) != turn {
                return v.say(w, "The project or component changed. Open the model again.");
            }
            let opened=reply.map_err(|e|e.to_string()).and_then(|bytes|{
            let g=Draft::read(&bytes)?;
            let d=g.definition()?;
            d.check(&model::Limits::default()).map_err(|e|e.to_string())?;
            let note=format!("{name} · {} revision {} · {} · {} · review the generated model and terminal order before choosing Use graph.",d.id,d.revision,d.provenance.origin,d.provenance.reuse_terms.as_deref().unwrap_or("no reuse terms"));
            Ok((g,note))
        });
            match opened {
                Ok((g, note)) => {
                    let mut ed = s.work.library.composer.borrow_mut();
                    ed.replace(g);
                    ed.inspected = true;
                    drop(ed);
                    s.changed(w);
                    v.say(w, note)
                }
                Err(why) => v.say(w, format!("Could not open {name} · {why}")),
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contact() -> Library {
        let lib = Library::new();
        let mut c = ComponentDraft::new("Contact", "S").unwrap();
        c.add_pin("1", "A", "passive", "left").unwrap();
        c.add_pin("2", "B", "passive", "right").unwrap();
        lib.component.replace(Some(c));
        let g = Draft::new(
            "contact",
            "1",
            vec!["A".into(), "B".into()],
            model::EVALUATORS[0],
        )
        .unwrap();
        lib.composer.borrow_mut().replace(g);
        lib
    }
    const MAP: &str = "1=A,2=B";
    fn wire(lib: &Library) {
        lib.composer
            .borrow_mut()
            .edit(Edit::Element {
                key: "body".into(),
                kind: "resistor".into(),
                pins: ["A".into(), "B".into()],
                values: vec![Term::Constant(99.)],
                gate: None,
            })
            .unwrap();
        attach(lib, MAP).unwrap();
    }
    #[test]
    fn pending_graph_and_selected_revision_survive_separately() {
        let lib = contact();
        let empty = restore(&prepare(&lib, MAP.into()).unwrap()).unwrap();
        assert!(empty.editor.pending());
        assert!(empty.editor.checked().is_err());
        assert!(empty.draft.model.is_none());
        wire(&lib);
        lib.composer
            .borrow_mut()
            .edit(Edit::Reconnect {
                key: "body".into(),
                pins: ["B".into(), "A".into()],
            })
            .unwrap();
        let bytes = prepare(&lib, MAP.into()).unwrap();
        let saved = restore(&bytes).unwrap();
        assert!(saved.editor.pending());
        assert_eq!(saved.selected.unwrap().definition.elements[0].pins[0], "A");
        assert_eq!(
            saved.editor.checked().unwrap().definition.elements[0].pins[0],
            "B"
        );
        let mut doc: Saved = serde_json::from_slice(&bytes).unwrap();
        doc.component.model.as_mut().unwrap().digest = "a".repeat(64);
        assert!(restore(&serde_json::to_vec(&doc).unwrap()).is_err());
        lib.composer.borrow_mut().history(false).unwrap();
        assert!(!lib.composer.borrow().pending());
        let a = lib.model.borrow();
        publishable(&lib, a.as_ref().unwrap()).unwrap();
    }

    #[test]
    fn community_copy_needs_current_consent_and_keeps_the_source_private() {
        let lib = contact();
        wire(&lib);
        let rights = || ["Example builder".into(), "Example grant".into()];
        let consent = Permission::review(&lib.composer.borrow(), rights()).unwrap();
        assert!(consent.copy(&lib.composer.borrow()).is_err());
        lib.composer.borrow_mut().share = Some(
            Permission::review(
                &Editor {
                    graph: Some(Draft::read(&lib.model.borrow().as_ref().unwrap().bytes).unwrap()),
                    ..Editor::default()
                },
                rights(),
            )
            .unwrap(),
        );
        let copy = consent.copy(&lib.composer.borrow()).unwrap();
        let d = model::parse(copy.as_bytes()).unwrap();
        assert_eq!(d.provenance.reuse_terms.as_deref(), Some("Example grant"));
        assert_eq!(
            d.provenance.digest.as_deref(),
            Some(consent.digest.as_str())
        );
        assert!(
            lib.model
                .borrow()
                .as_ref()
                .unwrap()
                .definition
                .provenance
                .reuse_terms
                .is_none()
        );
        assert!(
            restore(&prepare(&lib, MAP.into()).unwrap())
                .unwrap()
                .editor
                .share
                .is_none()
        );
        let edited = Permission::review(
            &lib.composer.borrow(),
            ["Another".into(), "Example grant".into()],
        )
        .unwrap();
        assert!(edited.copy(&lib.composer.borrow()).is_err());
        lib.composer
            .borrow_mut()
            .edit(Edit::Disconnect("body".into()))
            .unwrap();
        assert!(consent.copy(&lib.composer.borrow()).is_err());
    }
}
