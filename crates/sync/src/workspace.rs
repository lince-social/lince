use super::*;
use serde_json::json;
mod catalog;
mod replica;
mod participants;
pub use participants::ManageAccounts;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Expectation {
    pub workspace: u64,
    pub canvas: String,
    pub selected: std::collections::BTreeSet<String>,
}

pub enum Command {
    Capture {
        selected_only: bool,
        host: String,
        colours: bool,
        expected: Option<Expectation>,
    },
    CompareSelection {
        baseline: Value,
        host: String,
        colours: bool,
        expected: Option<Expectation>,
    },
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
    Component {
        host: String,
        action: Value,
    },
}
pub struct OpenSharedWorkspaces(pub Rc<dyn Fn(&mut W, &str)>);

fn access_changed(previous: &Value, next: &Value) -> bool {
    !previous.is_null()
        && (["access", "host", "uid", "can_edit", "can_review", "policy_unavailable", "separate_view"]
            .iter()
            .any(|key| previous[*key] != next[*key])
            || previous["revision"] == next["revision"] && previous["layout"] != next["layout"])
}

pub(super) fn mount(panel: &Rc<Panel>, w: &mut W, root: Node) {
    let feedback = panel.feedback();
    if panel.page_status.get().is_none() {
        section(w, root, "Shared workspaces");
    }
    let host = field(w, root, "Host Organ (empty for local)", "", 128);
    let username = field(w, root, "Username", "", 256);
    let password = secret(w, root, "Password");
    let destination = w.signal(String::new());
    let catalogue = w.signal(Value::Null);
    let selection = w.signal(None::<(String, String)>);
    let result = w.signal(Value::Null);
    let draft = w.signal(Value::Null);
    let validated = w.signal(None::<(String, Value)>);
    let reset = move |w: &mut W| {
        w.set(selection, None);
        w.set(catalogue, Value::Null);
        w.set(result, Value::Null);
        w.set(draft, Value::Null);
        w.set(validated, None);
    };
    let p = panel.clone();
    let connect = move |w: &mut W| {
        let host = value(w, host);
        w.set(destination, host.clone());
        reset(w);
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
        reset(w);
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
        reset(w);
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
        &participants::private(),
        65536,
    );
    let layout = field(
        w,
        root,
        "Workspace layout for publication",
        r#"{"elements":[],"areas":{}}"#,
        262144,
    );
    participants::choose(panel,w,root,destination,policy,feedback);
    button(w,root,"Draft a shared Lynx window",move|w|{
        let id=nucleus::new_uid("placement");
        let draft=json!({"elements":[{"id":id,"geometry":{"position":[0,0],"size":[240,240]},
            "component":{"source":"native","kind":"lynx","settings":{"lynx.style":"white"},"bindings":[]}}],"areas":{}});
        w.set_field_text(new_name,"Desk window");
        w.set_field_text(layout,&pretty(&draft));
        w.set(validated,None);
        w.set(feedback,"Only the Lynx appearance is in the draft. Choose the audience, then validate before publishing.".into());
    });
    super::policy::controls(w, root, policy, true, feedback);
    note(
        w,
        root,
        "Capture fills a private draft. Plain notes become text. Local themes and Area recipes stay private. Review the layout before sending it to the host for validation.",
    );
    let colours = toggle(
        w,
        root,
        "Include static note background and border colours",
        false,
    );
    for (label, selected_only) in [
        ("Capture selected items", true),
        ("Capture current local workspace", false),
    ] {
        let p = panel.clone();
        button(w, root, label, move |w| {
            let host = w.get(destination);
            let colours = w.get(colours);
            p.call(
                w,
                Request::Workspace(Command::Capture {
                    selected_only,
                    host,
                    colours,
                    expected: None,
                }),
                move |w, v| w.set_field_text(layout, &pretty(v)),
            )
        });
    }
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
                    w.set(feedback, "Enter a valid sharing policy".into());
                    return;
                };
                v["policy"] = policy;
            }
            if matches!(op, "validate_import" | "publish") {
                let Ok(layout) = serde_json::from_str(&value(w, layout)) else {
                    w.set(feedback, "Enter a valid workspace layout".into());
                    return;
                };
                v["layout"] = layout;
            }
            let mut proof = v.clone();
            proof["operation"] = Value::Null;
            if op == "publish" && w.get(validated) != Some((host.clone(), proof.clone())) {
                w.set(
                    feedback,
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
                        w.set(
                            validated,
                            (v["ready"] == true).then(|| (target.clone(), proof.clone())),
                        );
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
    catalog::mount(panel, w, root, destination, selection, result);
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
            w.set(feedback, "Enter a valid Protein".into());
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
        participants::roster(w,root,current);
        let change=field(w,root,"Proposed change",r#"{"operation":"rename","name":""}"#,131072);let proposal=field(w,root,"Proposal or history cursor","",128);
        let target_id=field(w,root,"Placement or Record ID","",128);
        let body_text=field(w,root,"Text or referenced Record","",4096);
        let x=field(w,root,"Centre X","0",24);let y=field(w,root,"Centre Y","0",24);let width=field(w,root,"Width","240",24);let height=field(w,root,"Height","160",24);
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
        replica::editor(w,root,target_id,change,feedback);
        let revision = w.signal(0_i64);
        let draft_base = w.signal(None::<i64>);
        let baseline = w.signal(Value::Null);
        let reviewed = w.signal(None::<(i64,Value,String)>);
        let reviewed_proposal = w.signal(None::<(String,i64,String)>);
        button(w,root,"Load current permissions",move |w|{
            let data=w.get(current);
            if data["policy"].is_object() && data["can_review"]==true {
                w.set_field_text(policy,&pretty(&data["policy"]));
                w.set(feedback,"Loaded the current host policy. Edit its audience, then prepare a permission change.".into());
            }else{w.set(feedback,"Open a full replica with permission to manage its policy.".into());}
        });
        button(w,root,"Prepare permission change",move|w|{
            if w.get(current)["can_review"]!=true || w.get(permitted){w.set(feedback,"Choose a full workspace you manage.".into());return;}
            let Ok(doc)=serde_json::from_str::<Value>(&value(w,policy)) else{w.set(feedback,"Check the policy draft.".into());return;};
            w.set_field_text(change,&pretty(&json!({"operation":"policy","policy":doc})));
            let rev=w.get(revision);
            w.set(draft_base,Some(rev));
            w.set(reviewed,None);
            w.set(feedback,"Preview the proposed change, then submit it to the host.".into());
        });
        let confirm_rejection = toggle(w,root,"Confirm rejection without a current preview",false);
        let confirm = toggle(w,root,"Confirm deletion",false);
        let target = host.clone();
        let ws = workspace.clone();
        let watcher = p.clone();
        let revoke = move |w: &mut W| {
            w.set(current,Value::Null);
            w.set(baseline,Value::Null);
            w.set(reviewed,None);
            w.set(reviewed_proposal,None);
            reset(w);
        };
        w.effect(move |w| {
            let filtered = w.get(permitted);
            let cmd = Command::Follow { host: target.clone(), workspace: ws.clone(), permitted: filtered };
            w.set(current,Value::Null);
            w.set(baseline,Value::Null);
            w.set(result,Value::Null);
            w.set(revision,0);
            w.set(reviewed,None);
            w.set(reviewed_proposal,None);
            w.set(draft_base,None);
            if filtered {
                w.set_field_text(change,"");
                w.set_field_text(proposal,"");
                w.set_field_text(body_text,"");
                w.set_field_text(target_id,"");
            }
            watcher.follow(w,Request::Workspace(cmd),move |w,v| {
                let data=v.get("workspace").unwrap_or(v);
                let rev=data["revision"].as_i64().unwrap_or(0);
                if rev <= 0 {
                    revoke(w);
                    return;
                }
                if w.peek(current).is_some_and(|old| access_changed(&old,data)) {
                    revoke(w);
                    w.set(feedback,"Your workspace access changed. Refresh the catalog and reopen the workspace.".into());
                    return;
                }
                if w.peek(revision) != Some(rev) {
                    w.set(reviewed,None);
                    w.set(reviewed_proposal,None);
                    w.set(result,Value::Null);
                }
                w.set(revision,rev);
                w.set(current,data.clone());
            });
        });
        note(w,root,"Open a full editable replica to compare selected notes and Record cards. Comparison keeps unselected items. Review the host preview before submitting.");
        button(w,root,"Use current host revision for comparison",move |w| {
            let snap = w.get(current);
            if w.get(permitted) || snap["separate_view"] != false || snap["can_edit"] != true {
                w.set(feedback,"Open the full editable replica first.".into());
                return;
            }
            w.set(baseline,snap);
            w.set(reviewed,None);
            w.set(draft_base,None);
            w.set_field_text(change,"");
            w.set(feedback,"Select published items on your local canvas, then compare.".into());
        });
        let compare_host = host.clone();
        let compare_panel = p.clone();
        button(w,root,"Compare selected items",move |w| {
            let base = w.get(baseline);
            if w.get(permitted) || base["revision"].as_i64() != Some(w.get(revision)) {
                w.set(feedback,"Review and choose the current full revision first.".into());
                return;
            }
            let cmd = Command::CompareSelection { baseline:base, host:compare_host.clone(), colours:w.get(colours), expected:None };
            compare_panel.call(w,Request::Workspace(cmd),move |w,v| {
                if !w.rt.signal_alive(current.id) || w.get(permitted) || v["base_revision"].as_i64() != Some(w.get(revision)) {
                    w.set(feedback,"The host changed. Compare the selection again.".into());
                    return;
                }
                w.set_field_text(change,&pretty(&v["change"]));
                w.set(draft_base,v["base_revision"].as_i64());
                w.set(reviewed,None);
                w.set(feedback,"Preview the proposed presentation change on the host.".into());
            });
        });
        w.effect(move|w|{let d=w.get(draft);if !d.is_null(){w.set_field_text(change,&pretty(&d["change"]));w.set(draft_base,d["base_revision"].as_i64());}});
        for (label,op) in [("Inspect hosted replica","inspect"),("Preview proposed change","preview"),("Submit reviewed change","propose"),("Preview policy","preview_policy"),("Save draft locally","save_draft"),("History","history"),("Review proposal","preview_proposal"),("Approve proposal","approve"),("Reject proposal","reject"),("Delete hosted workspace","delete")]{
            let p=p.clone();let workspace=workspace.clone();let host=host.clone();
            button(w,root,label,move|w|{
                let mut target=host.clone();let base=w.get(draft_base).unwrap_or_else(||w.get(revision));let mut v=json!({"operation":op,"workspace":workspace});
                let filtered = w.get(permitted);
                if filtered && !matches!(op,"inspect"|"save_draft") {
                    w.set(feedback,"Open the full replica to change or review the hosted workspace.".into());
                    return;
                }
                match op{
                    "inspect"=>v["permitted_view"]=json!(w.get(permitted)),"history"=>v["before"]=json!(Some(value(w,proposal)).filter(|s|!s.is_empty())),
                    "preview"|"propose"|"save_draft"=>{let parsed=match serde_json::from_str(&value(w,change)){Ok(v)=>v,Err(e)=>{w.set(feedback,e.to_string().into());return;}};v["change"]=parsed;w.set(draft_base,Some(base));
                        if op=="propose" {
                            let Some((_,_,id))=w.get(reviewed).filter(|(rev,change,_)| *rev == base && *rev == w.get(revision) && *change == v["change"]) else {
                                w.set(feedback,"Preview this revision and change before submitting".into());
                                return;
                            };
                            v["base_revision"]=json!(base);
                            v["request_id"]=json!(id);
                        }
                        if op=="save_draft"{v["base_revision"]=json!(base);v["host"]=json!(Some(target.clone()).filter(|s|!s.is_empty()));target.clear();}
                    }
                    "preview_policy"=>{let Ok(parsed)=serde_json::from_str(&value(w,policy))else{return;};v["policy"]=parsed;}
                    "preview_proposal"=>v["proposal"]=json!(value(w,proposal)),
                    "approve"|"reject"=>{let uid=value(w,proposal);let revision=w.get(revision);
                        let reviewed=w.get(reviewed_proposal).filter(|(proposal,rev,_)| *proposal==uid && *rev == revision);
                        if op=="approve" {
                            let Some((_,_,id))=reviewed else {w.set(feedback,"Review this proposal at the current host revision first".into());return;};
                            v["request_id"]=json!(id);
                        } else {
                            if reviewed.is_none() && !w.get(confirm_rejection) {
                                w.set(feedback,"Review this proposal or confirm rejection without a preview.".into());
                                return;
                            }
                            w.set(confirm_rejection,false);
                        }
                        v["operation"]=json!("review");v["proposal"]=json!(uid);v["expected_revision"]=json!(revision);v["approve"]=json!(op=="approve");}
                    "delete"=>{if !w.get(confirm){return;}v["expected_revision"]=json!(base);}
                    _=>{}
                }
                let proposal=v["proposal"].as_str().map(str::to_owned);let change=v["change"].clone();p.call(w,Request::Workspace(Command::Operation{host:target,op:v}),move|w,v|{
                    if !w.rt.signal_alive(current.id) || filtered != w.get(permitted) {return;}
                    if op=="inspect" {
                        let data=v.get("workspace").unwrap_or(v);
                        if data["revision"].as_i64().is_none_or(|r| r < w.get(revision)) || data["separate_view"] != filtered {return;}
                        if w.peek(current).is_some_and(|old| access_changed(&old,data)) {
                            revoke(w);
                            w.set(feedback,"Your workspace access changed. Refresh the catalog and reopen the workspace.".into());
                            return;
                        }
                        w.set(revision,data["revision"].as_i64().unwrap_or_default());
                        w.set(current,data.clone());
                    }
                    if matches!(op,"preview"|"preview_proposal") && v["base_revision"].as_i64()!=Some(w.get(revision)) {
                        w.set(feedback,"The host changed during review. Preview the new revision.".into());
                        return;
                    }
                    if op=="preview" {
                        let rev=w.get(revision);
                        let request = v["request_id"].as_str().map(str::to_owned).unwrap_or_else(||nucleus::new_uid("request"));
                        w.set(reviewed,Some((rev,change.clone(),request)));
                        w.set(draft_base,Some(rev));
                    }
                    if op=="preview_proposal"&&let Some(uid)=&proposal&&let Some(r)=v["base_revision"].as_i64(){let request = v["request_id"].as_str().map(str::to_owned).unwrap_or_else(||nucleus::new_uid("request"));
                        w.set(reviewed_proposal,Some((uid.clone(),r,request)));}
                    if matches!(op,"propose"|"approve"|"reject") {
                        w.set(reviewed,None);
                        w.set(reviewed_proposal,None);
                        w.set(draft_base,None);
                        w.set(baseline,Value::Null);
                    }
                    w.set(result,v.clone());
                });
            });
        }
        let drawing=w.memo(move|w|w.get(current)["layout"].clone());
        w.effect(move|w|{
            let layout=w.read(drawing);if layout.is_null(){return;}
            title(w,root,"Hosted elements");
            replica::draw(w,root,&layout,change,target_id);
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
    fn current_access_is_independent_of_presence_and_workspace_revision() {
        let view = json!({"uid":"first","revision":9,"access":"current","can_review":true,
            "layout":{"elements":[1]},"participants":[]});
        let mut next = view.clone();
        next["participants"] = json!(["new"]);
        assert!(!access_changed(&view, &next));
        next["layout"]["elements"] = json!([]);
        assert!(access_changed(&view, &next));
        next["revision"] = json!(10);
        assert!(!access_changed(&view, &next));
        next["can_review"] = json!(false);
        assert!(access_changed(&view, &next));
        let mut refreshed = view.clone();
        refreshed["access"] = json!("revoked");
        assert!(access_changed(&view, &refreshed));
    }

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

pub fn visit(w: &mut W,root: Node,item: ItemId,host: String,workspace: String,arrival:[f32;3],leave:impl Fn(&mut W) + 'static) {
    let current = w.signal(Value::Null);
    let panel = Panel::new(w,item,Page::Workspace);
    let request = Command::Follow { host,workspace:workspace.clone(),permitted:false };
    let exit = Rc::new(leave);
    let lost = exit.clone();
    panel.follow(w,Request::Workspace(request),move |w,v| {
        let data = v.get("workspace").unwrap_or(v);
        let revision=data["revision"].as_u64().unwrap_or_default();
        if revision==0 || data["hosted_workspace"].as_str()!=Some(workspace.as_str()) || !data["layout"]["elements"].is_array() {
            w.set(current,Value::Null);
            lost(w);
            return;
        }
        if let Some(previous)=w.peek(current) && revision<previous["revision"].as_u64().unwrap_or_default(){return}
        w.set(current,data.clone());
    });
    w.after(10_000_000_000,move|w|{
        if w.peek(current).is_some_and(|v|v.is_null()){exit(w);}
    });
    let local=w.signal(true);
    let row=look::row(w,root,6.);
    look::button(w,row,"Arrival",move|w|w.set(local,true));
    look::button(w,row,"Fit workspace",move|w|w.set(local,false));
    w.effect(move|w|{
        let scene=w.get(current);
        if scene.is_null(){
            note(w,root,"Waiting for access. Check your Organ session and workspace permissions.");
            return;
        }
        let selection=field(w,root,"Hosted selection","",128);
        let change=field(w,root,"Proposed change","",4096);
        let area=w.get(local).then_some(arrival);
        replica::draw_near(w,root,&scene["layout"],change,selection,area);
    });
}
