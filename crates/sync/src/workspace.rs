//! Hosted workspace operations are evaluated against the chosen host. Drafts
//! stay local, including the host and base revision they were authored against.
use super::*;
use serde_json::json;
mod replica;
pub enum Command {
    Capture,
    BoardFeed {
        host: String,
        query: Value,
    },
    EditBoardField {
        host: String,
        lease: String,
        uid: String,
        field: String,
        baseline: Value,
        value: String,
    },
    FollowProtein {
        host: String,
        query: Value,
    },
    Follow {
        host: String,
        workspace: String,
        permitted: bool,
    },
    Connect {
        host: String,
        catalogue: bool,
    },
    Login {
        host: String,
        username: String,
        password: String,
        catalogue: bool,
    },
    Logout {
        host: String,
    },
    Operation {
        host: String,
        op: Value,
    },
    Protein {
        host: String,
        query: Value,
    },
    /// A change to another Organ's components from the Organ library (`organ::RemoteAsk::Act`):
    /// a new component, a component's name or document, its deletion; the adapter refuses the rest.
    Component {
        host: String,
        action: Value,
    },
}
/// What the Organ Castle's "Shared workspaces" does: the Program places a Sync Castle opened on
/// that Organ's shared workspaces (the old `workspace_sync::open_organ`).
pub struct OpenSharedWorkspaces(pub Rc<dyn Fn(&mut W, &str)>);
pub(super) fn mount(panel: &Rc<Panel>, w: &mut W, root: Node) {
    section(w, root, "Shared workspaces");
    let host = field(w, root, "Host Organ (empty for local)", "", 128);
    let username = field(w, root, "Username", "", 256);
    let password = secret(w, root, "Password");
    let destination = w.signal(String::new());
    let catalogue = w.signal(Value::Null);
    let selection = w.signal(None::<(String, String)>);
    let result = w.signal(Value::Null);
    let draft = w.signal(Value::Null);
    let p = panel.clone();
    let connect = move |w: &mut W| {
        let host = value(w, host);
        w.set(destination, host.clone());
        w.set(selection, None);
        w.set(catalogue, Value::Null);
        w.set(result, Value::Null);
        p.call(
            w,
            Request::Workspace(Command::Connect {
                host,
                catalogue: true,
            }),
            move |w, v| w.set(catalogue, v.clone()),
        );
    };
    let organ = panel.shared_host.borrow().clone();
    if let Some(organ) = organ {
        w.set_field_text(host, &organ);
        connect(w);
    }
    button(w, root, "Connect", connect);
    let p = panel.clone();
    button(w, root, "Sign in", move |w| {
        let host = w.get(destination);
        let username = value(w, username);
        let pw = value(w, password);
        w.set_field_text(password, "");
        p.call(
            w,
            Request::Workspace(Command::Login {
                host,
                username,
                password: pw,
                catalogue: true,
            }),
            move |w, v| w.set(catalogue, v.clone()),
        );
    });
    let p = panel.clone();
    button(w, root, "Sign out", move |w| {
        let host = w.get(destination);
        w.set(catalogue, Value::Null);
        w.set(selection, None);
        w.set(result, Value::Null);
        p.send(w, Request::Workspace(Command::Logout { host }));
    });
    panel.watch(w, Page::Workspace, move |w, v| {
        if w.peek(destination).is_some_and(|s| s.is_empty()) {
            w.set(catalogue, v.clone());
        }
    });
    let new_name = field(w, root, "Workspace name", "", 500);
    let policy = field(
        w,
        root,
        "Participants, permissions and ceiling",
        r#"{"required_capabilities":[],"ceiling":{"read":{"all":[]},"grants":[]}}"#,
        65536,
    );
    let layout = field(
        w,
        root,
        "Workspace layout for publication",
        r#"{"elements":[],"areas":{}}"#,
        262144,
    );
    super::policy::controls(w, root, policy, true, panel.status);
    let p = panel.clone();
    button(w, root, "Capture current local workspace", move |w| {
        p.call(w, Request::Workspace(Command::Capture), move |w, v| {
            w.set_field_text(layout, &pretty(v))
        })
    });
    let validated = w.signal(None::<(String, Value)>);
    for (name, op) in [
        ("Create shared workspace", "create"),
        ("Validate publication", "validate_import"),
        ("Publish reviewed workspace", "publish"),
        ("Host capabilities", "capabilities"),
        ("Refresh catalog", "list"),
        ("Local change drafts", "drafts"),
    ] {
        let p = panel.clone();
        button(w, root, name, move |w| {
            let mut host = w.get(destination);
            let mut v = json!({"operation":op});
            if matches!(op, "create" | "validate_import" | "publish") {
                v["name"] = json!(value(w, new_name));
                let Ok(policy) = serde_json::from_str(&value(w, policy)) else {
                    w.set(p.status, "Enter a valid sharing policy".into());
                    return;
                };
                v["policy"] = policy;
            }
            if matches!(op, "validate_import" | "publish") {
                let Ok(layout) = serde_json::from_str(&value(w, layout)) else {
                    w.set(p.status, "Enter a valid workspace layout".into());
                    return;
                };
                v["layout"] = layout;
            }
            let mut proof = v.clone();
            proof["operation"] = Value::Null;
            if op == "publish" && w.get(validated) != Some((host.clone(), proof.clone())) {
                w.set(
                    p.status,
                    "Validate this host, layout and policy first".into(),
                );
                return;
            }
            if op == "drafts" {
                host.clear();
            }
            let target = host.clone();
            p.call(
                w,
                Request::Workspace(Command::Operation { host, op: v }),
                move |w, v| {
                    if op == "validate_import" {
                        w.set(validated, Some((target.clone(), proof.clone())));
                    }
                    if op == "list" {
                        w.set(catalogue, v.clone());
                    } else {
                        w.set(result, v.clone());
                    }
                },
            );
        });
    }
    let query = field(
        w,
        root,
        "Remote Protein",
        r#"{"source":"record","limit":100}"#,
        16384,
    );
    let p = panel.clone();
    button(w, root, "Read remote Protein", move |w| {
        let Ok(query) = serde_json::from_str(&value(w, query)) else {
            w.set(p.status, "Enter a valid Protein".into());
            return;
        };
        let host = w.get(destination);
        p.call(
            w,
            Request::Workspace(Command::Protein { host, query }),
            move |w, v| w.set(result, v.clone()),
        );
    });
    w.effect(move |w| {
        let data = w.get(catalogue);
        let host = w.get(destination);
        if data["login_required"] == true {
            note(w, root, "Sign in to this Organ.");
        }
        for entry in rows(&data, "workspaces") {
            let uid = string(entry, "uid").to_owned();
            let host = host.clone();
            button(w, root, string(entry, "name"), move |w| {
                w.set(selection, Some((host.clone(), uid.clone())));
                w.set(result, Value::Null);
                w.set(draft, Value::Null);
            });
        }
    });
    let p = panel.clone();
    w.effect(move|w|{
        let Some((host,workspace))=w.get(selection)else{return};
        let current=w.signal(Value::Null);let permitted=toggle(w,root,"Show only permitted elements",true);
        let change=field(w,root,"Proposed change",r#"{"operation":"rename","name":""}"#,131072);let proposal=field(w,root,"Proposal or history cursor","",128);
        let target_id=field(w,root,"Placement or Record ID","",128);
        let body_text=field(w,root,"Text or referenced Record","",4096);
        let x=field(w,root,"Left","0",24);let y=field(w,root,"Top","0",24);let width=field(w,root,"Width","240",24);let height=field(w,root,"Height","160",24);
        for (label,op) in [("Add text","text"),("Add Record","record"),("Add Area","area"),("Move placement","move"),("Resize placement","resize"),("Remove placement","remove")]{
            button(w,root,label,move|w|{
                let coords=|a,b|->Option<[f64;2]>{Some([value(w,a).parse().ok()?,value(w,b).parse().ok()?])};
                let Some(position)=coords(x,y)else{return;};let Some(size)=coords(width,height)else{return;};let id=value(w,target_id);
                let change_value=match op{
                    "move"=>json!({"operation":"move","element":id,"position":position}),"resize"=>json!({"operation":"resize","element":id,"size":size}),
                    "remove"=>json!({"operation":"remove","element":id}),
                    _=>{let st=match op{"text"=>json!({"kind":"text","text":value(w,body_text)}),"record"=>json!({"kind":"record","record":value(w,body_text)}),_=>json!({"kind":"area","strength":0})};
                        json!({"operation":"add","element":{"id":id,"component":{"source":"builtin","state":st},"geometry":{"position":position,"size":size}}})}
                };w.set_field_text(change,&pretty(&change_value));
            });
        }
        replica::editor(w,root,target_id,change,p.status);
        let live_revision=w.signal(0_i64);let draft_base=w.signal(None::<i64>);
        let target=host.clone();let ws=workspace.clone();let watcher=p.clone();
        w.effect(move|w|{let permitted=w.get(permitted);let cmd=Command::Follow{host:target.clone(),workspace:ws.clone(),permitted};
            w.set(current,Value::Null);watcher.follow(w,Request::Workspace(cmd),move|w,v|{let data=v.get("workspace").unwrap_or(v);let rev=data["revision"].as_i64().unwrap_or(0);
                w.set(live_revision,rev);w.set(current,data.clone());
            });
        });
        let revision=live_revision;let reviewed=w.signal(None::<(i64,Value)>);let reviewed_proposal=w.signal(None::<(String,i64)>);let confirm=toggle(w,root,"Confirm deletion",false);
        w.effect(move|w|{let d=w.get(draft);if !d.is_null(){w.set_field_text(change,&pretty(&d["change"]));w.set(draft_base,d["base_revision"].as_i64());}});
        for (label,op) in [("Inspect hosted replica","inspect"),("Preview proposed change","preview"),("Submit reviewed change","propose"),("Preview policy","preview_policy"),("Save draft locally","save_draft"),("History","history"),("Review proposal","preview_proposal"),("Approve proposal","approve"),("Reject proposal","reject"),("Delete hosted workspace","delete")]{
            let p=p.clone();let workspace=workspace.clone();let host=host.clone();
            button(w,root,label,move|w|{
                let mut target=host.clone();let base=w.get(draft_base).unwrap_or_else(||w.get(revision));let mut v=json!({"operation":op,"workspace":workspace});
                match op{
                    "inspect"=>v["permitted_view"]=json!(w.get(permitted)),"history"=>v["before"]=json!(Some(value(w,proposal)).filter(|s|!s.is_empty())),
                    "preview"|"propose"|"save_draft"=>{let parsed=match serde_json::from_str(&value(w,change)){Ok(v)=>v,Err(e)=>{w.set(p.status,e.to_string().into());return;}};v["change"]=parsed;w.set(draft_base,Some(base));
                        if op=="propose"{if w.get(reviewed)!=Some((base,v["change"].clone())){w.set(p.status,"Preview this revision and change before submitting".into());return;}v["base_revision"]=json!(base);}
                        if op=="save_draft"{v["base_revision"]=json!(base);v["host"]=json!(Some(target.clone()).filter(|s|!s.is_empty()));target.clear();}
                    }
                    "preview_policy"=>{let Ok(parsed)=serde_json::from_str(&value(w,policy))else{return;};v["policy"]=parsed;}
                    "preview_proposal"=>v["proposal"]=json!(value(w,proposal)),
                    "approve"|"reject"=>{let uid=value(w,proposal);let revision=w.get(revision);
                        if w.get(reviewed_proposal)!=Some((uid.clone(),revision)){w.set(p.status,"Review this proposal at the current host revision first".into());return;}
                        v["operation"]=json!("review");v["proposal"]=json!(uid);v["expected_revision"]=json!(revision);v["approve"]=json!(op=="approve");}
                    "delete"=>{if !w.get(confirm){return;}v["expected_revision"]=json!(base);}
                    _=>{}
                }
                let proposal=v["proposal"].as_str().map(str::to_owned);let change=v["change"].clone();p.call(w,Request::Workspace(Command::Operation{host:target,op:v}),move|w,v|{
                    if !w.rt.signal_alive(current.id){return;}if op=="inspect"{if let Some(r)=v["revision"].as_i64().or(v["workspace"]["revision"].as_i64()){w.set(revision,r);}w.set(current,v.clone());}
                    if op=="preview"{let rev=v["base_revision"].as_i64().unwrap_or(base);w.set(reviewed,Some((rev,change.clone())));w.set(draft_base,Some(rev));}
                    if op=="preview_proposal"&&let Some(uid)=&proposal&&let Some(r)=v["base_revision"].as_i64(){w.set(reviewed_proposal,Some((uid.clone(),r)));}
                    w.set(result,v.clone());
                });
            });
        }
        w.effect(move|w|{
            let snap=w.get(current);if snap.is_null(){return;}
            title(w,root,"Hosted elements");let layout=&snap["layout"];
            replica::draw(w,root,layout,change,target_id);
        });
    });
    let p = panel.clone();
    w.effect(move |w| {
        let v = w.get(result);
        if !v.is_null() {
            info(w, root, &v);
        }
        for d in rows(&v, "drafts") {
            let row = d.clone();
            button(w, root, "Load saved draft", move |w| {
                let host = string(&row, "host").to_owned();
                w.set(destination, host.clone());
                w.set(selection, Some((host, string(&row, "workspace").into())));
                w.set(draft, row.clone());
            });
            let id = string(d, "uid").to_owned();
            let p = p.clone();
            button(w, root, "Discard draft", move |w| {
                p.send(
                    w,
                    Request::Workspace(Command::Operation {
                        host: String::new(),
                        op: json!({"operation":"discard_draft","uid":id}),
                    }),
                )
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::testing::double;

    #[test]
    fn a_sync_castle_opened_on_an_organ_types_its_host_and_connects() {
        let sent: Rc<RefCell<Vec<(String, bool)>>> = Rc::default();
        let s = sent.clone();
        let d = double(move |w, item, root| {
            let s = s.clone();
            w.set_ext(Rc::new(Host(Rc::new(move |_, _, req| {
                if let Request::Workspace(Command::Connect { host, catalogue }) = req {
                    s.borrow_mut().push((host, catalogue));
                }
                Ok(1)
            }))));
            let p = Panel::new(w, item, Page::Workspace);
            *p.shared_host.borrow_mut() = Some("r_organ".into());
            mount(&p, w, root);
        });
        assert_eq!(*sent.borrow(), vec![("r_organ".to_owned(), true)]);
        let host = d
            .find(Role::TextInput, "Host Organ (empty for local)")
            .expect("the host field");
        assert_eq!(d.c.w.field_text(host), Some("r_organ"));
    }
}
