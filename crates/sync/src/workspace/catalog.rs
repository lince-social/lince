use super::*;

pub(super) fn mount(
    panel: &Rc<Panel>,
    w: &mut W,
    root: Node,
    destination: Signal<String>,
    selection: Signal<Option<(String, String)>>,
    result: Signal<Value>,
) {
    let open = toggle(w, root, "Workspace catalog Records", false);
    let panel = panel.clone();
    w.effect(move |w| {
        if !w.get(open) {
            return;
        }
        let host = w.get(destination);
        let selected = w.get(selection);
        let feedback = panel.feedback();
        let item = field(w, root, "Catalog Record UID", "", 128);
        let p = panel.clone();
        let target = host.clone();
        button(w,root,"Open catalog listing",move |w| {
            let record = value(w,item);
            let op = json!({"operation":"open_listing","record":record});
            let host = target.clone();
            p.call(w,Request::Workspace(Command::Operation { host:host.clone(),op }),move |w,reply| {
                if host != w.get(destination) { return; }
                w.set(result,reply.clone());
                if let Some(uid) = reply["destination"]["workspace"].as_str() {
                    w.set(selection,Some((host.clone(),uid.to_owned())));
                }
            });
        });
        note(w,root,"Publish a separate Record for the selected hosted workspace or a portable template already on this Organ. Its title, description, tags and reference are visible to readers of that Record. Deleting the Record leaves the workspace intact.");
        let title = field(w,root,"Catalog title","",80);
        let description = field(w,root,"Public description","",4096);
        let tags = field(w,root,"Tag UIDs separated by spaces","",2048);
        let template = field(w,root,"Template Record UID (leave empty for the selected workspace)","",128);
        let uid = w.signal(nucleus::new_uid("r"));
        let approved = w.signal(None::<(Value,String)>);
        for (label,publish) in [("Preview catalog Record", false),("Publish reviewed catalog Record",true)] {
            let p = panel.clone();
            let host = host.clone();
            let selected = selected.clone();
            button(w,root,label,move |w| {
                let record=value(w,template);
                let target = if record.trim().is_empty() {
                    let Some((_,workspace)) = selected.as_ref().filter(|(organ,_)| organ == &host) else {
                        w.set(feedback,"Select a hosted workspace or enter a template UID.".into());
                        return;
                    };
                    json!({"kind":"hosted","workspace":workspace})
                } else {
                    json!({"kind":"template","record":record.trim()})
                };
                let listing = json!({"uid":w.get(uid),"title":value(w,title),"description":value(w,description),"tags":value(w,tags).split_whitespace().collect::<Vec<_>>(),"target":target});
                let op = if publish {
                    let Some((_,proof)) = w.get(approved).filter(|(reviewed,_)| reviewed == &listing) else {
                        w.set(feedback,"Preview these catalog fields before publication.".into());
                        return;
                    };
                    json!({"operation":"publish_listing","listing":listing,"proof":proof})
                } else {
                    w.set(approved,None);
                    json!({"operation":"preview_listing","listing":listing})
                };
                let target=host.clone();
                p.call(w,Request::Workspace(Command::Operation { host:host.clone(),op }),move |w,reply| {
                    if target != w.get(destination) || !w.rt.signal_alive(approved.id) { return; }
                    if publish {
                        w.set(approved,None);
                        w.set(uid,nucleus::new_uid("r"));
                        w.set_field_text(item,string(reply,"record"));
                    } else if let Some(proof)=reply["proof"].as_str() {
                        w.set(approved,Some((listing.clone(),proof.into())));
                    }
                    w.set(result,reply.clone());
                });
            });
        }
    });
}
