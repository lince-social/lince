use super::*;

pub struct ManageAccounts(pub Rc<dyn Fn(&mut W, bool)>);

fn restrict(mut doc: Value, person: Option<&str>, edit: bool) -> Result<Value, &'static str> {
    if !doc["ceiling"].is_object() || !doc["required_capabilities"].is_array() {
        return Err("Load or enter a workspace policy first");
    }
    if person.is_some_and(|uid| !nucleus::valid_uid(uid, "r")) {
        return Err("Choose a Person or paste the Person UID issued by the host");
    }
    for key in ["viewers", "editors", "managers"] {
        let actors: Vec<_> = person
            .filter(|_| key == "viewers" || key == "editors" && edit)
            .into_iter()
            .collect();
        doc[key] = json!({"everyone":false,"actors":actors,"roles":[]});
    }
    doc["visitors"] = json!(false);
    Ok(doc)
}

fn previewers(mut doc: Value, allowed: bool) -> Result<Value, &'static str> {
    if !doc["ceiling"].is_object() || !doc["required_capabilities"].is_array() {
        return Err("Load or enter a workspace policy first");
    }
    doc["previewers"] = json!({"everyone": allowed, "actors": [], "roles": []});
    Ok(doc)
}

pub(super) fn private() -> String {
    restrict(
        json!({"required_capabilities":[],"ceiling":{"read":{"all":[]},"grants":[]}}),
        None,
        false,
    )
    .unwrap()
    .to_string()
}

pub(super) fn choose(
    p: &Rc<Panel>,
    w: &mut W,
    root: Node,
    host: Signal<String>,
    policy: Node,
    status: Signal<Arc<str>>,
) {
    section(w, root, "Workspace access");
    note(
        w,
        root,
        "A new draft starts host-only. Grant the contact an Organ login or choose a user on the host. Their Roles must also permit workspace reading or editing.",
    );
    if let Some(open) = w.ext::<ManageAccounts>() {
        let row = look::wrap_row(w, root);
        for (label, organ) in [("Organ logins", true), ("Users and Roles", false)] {
            let open = open.clone();
            button(w, row, label, move |w| (open.0)(w, organ));
        }
    }
    let contact = field(w, root, "Host Person UID", "", 96);
    let choose = toggle(w, root, "Choose a local user or Organ login", false);
    let panel = p.clone();
    let users = look::wrap_row(w, root);
    w.effect(move |w| {
        let host = w.get(host);
        w.set_field_text(contact, "");
        if !host.is_empty() || !w.get(choose) {
            return;
        }
        let directory = w.signal(Vec::<(String, String)>::new());
        panel.watch(w, Page::Access, move |w, data| {
            let entries = data
                .as_array()
                .into_iter()
                .flatten()
                .filter(|v| matches!(string(v, "kind"), "person" | "user") && v["active"] != false)
                .filter_map(|v| {
                    let uid = v["uid"].as_str().or_else(|| v["id"].as_str())?;
                    let name = ["name", "head", "username"]
                        .iter()
                        .map(|k| string(v, k))
                        .find(|n| !n.is_empty())
                        .unwrap_or("Person");
                    nucleus::valid_uid(uid, "r").then(|| (uid.to_owned(), name.to_owned()))
                })
                .collect();
            w.set(directory, entries);
        });
        w.effect(move |w| {
            for (uid, name) in w.get(directory) {
                let suffix = &uid[uid.len() - 5..];
                button(w, users, &format!("{name} · {suffix}"), move |w| {
                    w.set_field_text(contact, &uid)
                });
            }
        });
    });
    let row = look::wrap_row(w, root);
    for (title, selected, edit) in [
        ("Only this viewer", true, false),
        ("Only this editor", true, true),
        ("Host only", false, false),
    ] {
        button(w, row, title, move |w| {
            let raw = value(w, policy);
            let actor = value(w, contact);
            let draft = serde_json::from_str(&raw)
                .map_err(|_| "Enter valid policy JSON")
                .and_then(|v| restrict(v, selected.then_some(actor.trim()), edit));
            match draft {
                Ok(v) => {
                    w.set_field_text(policy, &pretty(&v));
                    w.set(status,"Audience draft updated. Review the host and permissions before publishing or submitting a change.".into());
                }
                Err(reason) => w.set(status, reason.into()),
            }
        });
    }
    let row = look::wrap_row(w, root);
    for (title, allowed) in [
        ("Let viewers preview doorways", true),
        ("Host-only previews", false),
    ] {
        button(w, row, title, move |w| {
            let update = serde_json::from_str(&value(w, policy))
                .map_err(|_| "Enter valid policy JSON")
                .and_then(|doc| previewers(doc, allowed));
            match update {
                Ok(doc) => {
                    w.set_field_text(policy, &pretty(&doc));
                    w.set(status, "Preview draft updated. Submit the policy to apply it.".into());
                }
                Err(reason) => w.set(status, reason.into()),
            }
        });
    }
}

pub(super) fn roster(w: &mut W, root: Node, current: Signal<Value>) {
    let roster = look::wrap_row(w, root);
    w.effect(move|w|{
        let data=w.get(current);
        if data.is_null(){return}
        if data["separate_view"]==true{
            note(w,roster,"Turn off Show only permitted elements to join the full workspace and see who is here.");
            return
        }
        look::label(w,roster,look::SMALL,look::MUTED,"Here now");
        if data["self_participant"].is_null(){look::name_tag(w,roster,"You · host");}
        for id in rows(&data,"participants").iter().filter_map(Value::as_str){
            let suffix:String=id.chars().rev().take(5).collect::<Vec<_>>().into_iter().rev().collect();
            let name=if data["self_participant"]==id {"You".into()}else if let Some(name)=data["participant_names"].get(id).and_then(Value::as_str){
                format!("{name} · {suffix}")
            }else{format!("Guest · {suffix}")};
            look::name_tag(w,roster,&name);
        }
    });
}

#[test]
fn doorway_preview_changes_preserve_the_workspace_audience() {
    let uid = nucleus::new_uid("r");
    let restricted = restrict(serde_json::from_str(&private()).unwrap(), Some(&uid), false).unwrap();
    for allow in [true, false] {
        let mut draft = previewers(restricted.clone(), allow).unwrap();
        assert_eq!(draft["previewers"]["everyone"], allow);
        draft.as_object_mut().unwrap().remove("previewers");
        assert_eq!(draft, restricted);
    }
}

#[test]
fn one_contact_preserves_the_ceiling_and_does_not_admit_other_actors() {
    let mut policy: Value = serde_json::from_str(&private()).unwrap();
    policy["required_capabilities"] = json!(["workspace:read"]);
    policy["visitors"] = json!(true);
    let id = nucleus::new_uid("r");
    for edit in [false, true] {
        let one = restrict(policy.clone(), Some(&id), edit).unwrap();
        assert_eq!(one["ceiling"], policy["ceiling"]);
        assert_eq!(
            one["required_capabilities"],
            policy["required_capabilities"]
        );
        assert_eq!(one["viewers"]["actors"], json!([id]));
        assert_eq!(
            one["editors"]["actors"].as_array().unwrap().len(),
            usize::from(edit)
        );
        assert_eq!(one["managers"]["actors"], json!([]));
        assert_eq!(one["visitors"], false);
        for audience in ["viewers", "editors", "managers"] {
            assert_eq!(one[audience]["everyone"], false);
            assert_eq!(one[audience]["roles"], json!([]));
        }
        assert_eq!(
            restrict(one, None, false).unwrap()["viewers"]["actors"],
            json!([])
        );
    }
    assert!(restrict(policy, Some("untrusted"), false).is_err());
}
