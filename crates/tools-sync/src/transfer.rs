//! The Program prepares renderer-independent transfer forms and validates each
//! transition. Editing a field never changes a Transfer before explicit submit.
use super::*;
use serde_json::json;
use lince_presentation_models::transfers as model;
use lince_controls::dropdown::{self,DropdownDef};
mod journeys;
#[derive(Clone,Default,PartialEq,serde::Serialize,serde::Deserialize)]
#[serde(default)]
pub struct Kept {pub selected:String,pub person:String,pub search:String,pub mine:bool,pub facet:String,pub sort:String,pub transport:bool,pub workflow:Value,pub form:Value}
#[derive(Clone)]
pub enum Command {
    Audience{source:String,person:String,revision:u64,op:Value},
    Karma{record:String,person:String,op:Value},
    Compose { person:String,preset:String },
    Forms { person:String,record:String,discussion:Option<String> },
    ResultForms{person:String,result:Value},
    Pick{query:String,kind:String},
    Edit { form:Value,op:String },
    ReceiptRead { source:String,person:String },
    ReceiptSave { source:String,person:String,record:String,version:Option<u64>,review:Value },
}
/// The old Castle's sizes: the caption over the title, the title, the summary's numbers, the
/// status line, the empty detail's sentence; the list's share of the body.
const CAPTION:f32=10.;const TITLE:f32=22.;const NUMBER:f32=24.;const SMALL:f32=12.;const DETAIL:f32=15.;
/// Transfers a page of the list.
const PAGE:usize=40;
/// What "Trust and contact paths" does: the Program places a Trust Sand (the old `OpenHere`).
pub struct OpenTrust(pub Rc<dyn Fn(&mut W)>);
/// Asks for a Trust Castle opened for `opening` (the old Trust controls given a subject: a claim,
/// an Organ's permitted Transfer experience, its owner identity); the Program adds it focused.
pub fn open_trust_for(w:&mut W,opening:&lince_tools_trust::Opening){
    let text:Arc<str>=opening.to_text().into();
    let (name,root)=(w.rt.event_name(lince_tools_trust::OPEN),w.rt.root());
    w.emit(root,name,Rc::new(text));
}

/// The old Transfer Castle (`native/transfer_castle.rs`): "COMMITMENTS" over "Transfers", "+ New
/// transfer", "Use preset…", "Search transfers" and "Refresh"; the controls (Transport, the
/// counts of All and Mine, each status with its count, "Sort: …", "List" or "● Tree", "Acting
/// Person: …"); the four counts on the canvas colour; the status; then the list beside the
/// chosen transfer's detail.
pub(super) fn mount(p:&Rc<Panel>,w:&mut W,root:Node){
    let snap=w.signal(Value::Null);let generation=w.signal(0u32);
    let panel=p.clone();w.effect(move|w|{w.get(generation);w.untrack(|w|panel.watch(w,Page::Transfers,move|w,v|w.set(snap,v.clone())));});
    let initial=w.get(p.transfer);let selected=w.signal(initial.selected);let form=w.signal(initial.form);let offered=w.signal(Vec::<Value>::new());
    let result=w.signal(Arc::<str>::from(""));let person=w.signal(initial.person);let outcome=w.signal(Value::Null);
    let header=look::wrap_row(w,root);
    let headings=w.node(header,NodeKind::Box,LayoutStyle::column(),Visual::NONE);
    look::label(w,headings,CAPTION,look::INK,"COMMITMENTS");look::label(w,headings,TITLE,look::INK,"Transfers");
    let presets=w.signal(false);button(w,header,"+ New transfer",move|w|{let on=w.peek(presets).unwrap_or(false);w.set(presets,!on);});
    let compose={let panel=p.clone();Rc::new(move|w:&mut W,preset:String|{let who=w.get(person);panel.call(w,Request::Transfer(Command::Compose{person:who,preset}),move|w,v|{w.set(form,v.clone());w.set(presets,false);});})};
    let names=w.memo(move|w|rows(&w.get(snap),"presets").iter().filter_map(Value::as_str).map(str::to_owned).collect::<Vec<String>>());
    let chosen=compose.clone();
    dropdown::dropdown(w,root,DropdownDef{name:"Use preset",placeholder:"Use preset…"},move|w|w.read(names).iter().map(|n|Arc::from(n.as_str())).collect(),|_|None,move|w,i|{if let Some(preset)=w.untrack(|w|w.read(names)).get(i).cloned(){chosen(w,preset);}});
    let presets_at=look::wrap_row(w,root);
    w.effect(move|w|{if !w.get(presets){return;}let names=w.read(names);let compose=compose.clone();w.untrack(|w|for preset in names{let compose=compose.clone();button(w,presets_at,&preset.clone(),move|w|compose(w,preset.clone()));});});
    let find=look::wrap_row(w,root);
    let search=w.node(find,NodeKind::Box,LayoutStyle::column().w(Sizing::Fixed(200.)),Visual::NONE);
    let search=field(w,search,"Search transfers",&initial.search,256);let query=w.signal(initial.search);
    w.effect(move|w|{let t=w.field_value(search).map(|(t,_)|t.to_string()).unwrap_or_default();w.untrack(|w|if w.peek(query).as_deref()!=Some(t.as_str()){w.set(query,t);});});
    button(w,find,look::tr(look::Tr::Refresh),move|w|{let n=w.peek(generation).unwrap_or(0);w.set(generation,n.wrapping_add(1));});
    let page_no=w.signal(0usize);let facet=w.signal(if initial.facet.is_empty(){"all".to_owned()}else{initial.facet});let mine=w.signal(initial.mine);
    let transport=w.signal(initial.transport);let workflow=w.signal(initial.workflow);let sort=w.signal(if initial.sort.is_empty(){"attention".into()}else{initial.sort});let tree=w.signal(false);
    let controls=look::wrap_row(w,root);
    w.effect(move|w|{
        let data=w.get(snap);let (own,f,q)=(w.get(mine),w.get(facet),w.get(query).trim().to_lowercase());let all=rows(&data,"transfers");
        w.untrack(|w|{
            button(w,controls,"Transport",move|w|{let on=w.peek(transport).unwrap_or(false);w.set(transport,!on);});
            // The old "Trust and contact paths": a Trust Sand at the centre of the view.
            button(w,controls,"Trust and contact paths",|w|if let Some(open)=w.ext::<OpenTrust>(){(open.0)(w);});
            for (key,label) in [(false,"All"),(true,"Mine")]{
                let n=model::filtered_ref(all,key,"all",&q,"attention").len();
                button(w,controls,&format!("{}{label} {n}",if own==key{"● "}else{""}),move|w|{w.set(mine,key);w.set(page_no,0);});
            }
            for (key,label) in model::FILTERS{
                let n=model::filtered_ref(all,own,key,&q,"attention").len();
                button(w,controls,&format!("{}{label} {n}",if f==key{"● "}else{""}),move|w|{w.set(facet,key.to_owned());w.set(page_no,0);});
            }
        });
    });
    let sorts=["attention","name","status"];
    dropdown::dropdown(w,root,DropdownDef{name:"Sort",placeholder:"Sort"},move|w|{let now=w.get(sort);sorts.iter().map(|s|Arc::from(if *s==now{format!("Sort: {s}")}else{(*s).to_owned()}.as_str())).collect()},move|w|{let now=w.get(sort);sorts.iter().position(|s|*s==now)},move|w,i|w.set(sort,sorts[i].to_owned()));
    let mode=look::wrap_row(w,root);
    look::bound_button(w,mode,"List or tree",move|w|if w.get(tree){"● Tree".into()}else{"List".into()},move|w|{let on=w.peek(tree).unwrap_or(false);w.set(tree,!on);});
    let people=w.memo(move|w|{let data=w.get(snap);let ctx=&data["context"];if ctx["viewer"]["local"]!=true{return Vec::new();}rows(ctx,"people").iter().map(|r|(string(r,"uid").to_owned(),string(r,"head").to_owned())).collect::<Vec<(String,String)>>()});
    let acting=look::stack(w,root);
    w.effect(move|w|{if w.read(people).is_empty(){return;}w.untrack(|w|{
        dropdown::dropdown(w,acting,DropdownDef{name:"Acting Person",placeholder:"Acting Person: Choose"},move|w|{let now=w.get(person);w.read(people).iter().map(|(uid,head)|Arc::from(if *uid==now{format!("Acting Person: {head}")}else{head.clone()}.as_str())).collect()},move|w|{let now=w.get(person);w.read(people).iter().position(|(uid,_)|*uid==now)},move|w,i|{if let Some((uid,_))=w.untrack(|w|w.read(people)).get(i).cloned(){w.set(person,uid);}});
    });});
    w.effect(move|w|{
        let data=w.get(snap);let ctx=&data["context"];
        if w.peek(person).is_none_or(|s|s.is_empty()){if let Some(s)=ctx["viewer"]["person"].as_str().or_else(||rows(ctx,"people").first().and_then(|r|r["uid"].as_str())){w.set(person,s.into());}}
    });
    // The four counts, each on the canvas colour, 23 % of the row, padding 10.
    let summary=look::row(w,root,look::PANEL_GAP);
    w.effect(move|w|{
        let data=w.get(snap);let (own,q)=(w.get(mine),w.get(query).trim().to_lowercase());let all=rows(&data,"transfers");
        w.untrack(|w|for (label,key) in [("Total","all"),("Awaiting me","awaiting_me"),("Active","active"),("Completed","completed")]{
            let card=w.node(summary,NodeKind::Box,LayoutStyle::column().w(Sizing::Fill(23.)).pad(look::PANEL_PAD),Visual{fill:lince_controls::theme::token(lince_controls::theme::Token::CanvasBackground),..Visual::NONE});
            look::label(w,card,SMALL,look::INK,label);look::label(w,card,NUMBER,look::INK,&model::filtered_ref(all,own,key,&q,"attention").len().to_string());
        });
    });
    let status=p.status;let line=w.bound_label(root,LayoutStyle::default().w(Sizing::Fill(1.)),look::text(SMALL,look::INK),move|w|{let s=w.get(status);if s.is_empty()&&!w.with(snap,Value::is_null){"Connected · live transfers".into()}else{s}});
    w.semantics(line,Semantics{role:Role::Label,name:Some("Status".into()),live:Some(lince_content::rows::Live::Polite),..Default::default()});
    let kept=p.transfer;w.effect(move|w|{let f=w.get(form);let state=Kept{selected:w.get(selected),person:w.get(person),search:w.get(query),mine:w.get(mine),facet:w.get(facet),sort:w.get(sort),transport:w.get(transport),workflow:w.get(workflow),form:if f["step"].is_number(){f}else{Value::Null}};w.set(kept,state);});
    journeys::mount(p,w,root,snap,person,selected,form,transport,workflow);
    // The list (36 %) beside the chosen transfer's detail (64 %).
    let body=look::row(w,root,look::PANEL_GAP);w.set_layout(body,LayoutStyle::row().w(Sizing::Fill(1.)).gap(look::PANEL_GAP).align(lince_content::style::Align::Start,lince_content::style::Align::Start));
    let list=w.node(body,NodeKind::Box,look::column_layout().w(Sizing::Fill(36.)).gap(5.),Visual::NONE);
    let detail=w.node(body,NodeKind::Box,look::column_layout().w(Sizing::Fill(64.)).gap(look::PANEL_GAP),Visual::NONE);
    w.effect(move|w|{let data=w.get(snap);let q=w.get(query).trim().to_lowercase();let f=w.get(facet);let own=w.get(mine);let tree=w.get(tree);
        if w.get(transport){return;}let sort=w.get(sort);let current=w.get(page_no);w.untrack(|w|{
        let all=rows(&data,"transfers");let hierarchy=model::Hierarchy::new(all);
        let shown=model::filtered_ref(all,own,&f,&q,&sort);
        if shown.is_empty(){look::paragraph(w,list,look::BODY,look::INK,if data.is_null(){"Waiting for transfers…"}else if all.is_empty(){"No transfers yet. Create your first commitment."}else{"No transfers match this view."});return;}
        let max_page=shown.len().saturating_sub(1)/PAGE;let current=current.min(max_page);
        if max_page>0{let pages=look::wrap_row(w,list);
            if current>0{button(w,pages,"Previous transfers",move|w|w.set(page_no,current-1));}
            look::label(w,pages,SMALL,look::INK,&format!("Transfers {}–{} of {}",current*PAGE+1,((current+1)*PAGE).min(shown.len()),shown.len()));
            if current<max_page{button(w,pages,"More transfers",move|w|w.set(page_no,current+1));}
        }
        let chosen=w.peek(selected).unwrap_or_default();
        for r in shown.into_iter().skip(current*PAGE).take(PAGE){
            let path=hierarchy.path(r);let name=if tree{path.iter().map(|v|v.as_ref()).collect::<Vec<_>>().join(" / ")}else{path.last().map(|v|v.as_ref().to_owned()).unwrap_or_default()};
            let uid=string(r,"uid").to_owned();let mark=if uid==chosen{"› "}else{""};
            button(w,list,&format!("{mark}{name} · {}",string(r,"primary_status")),move|w|{w.set(selected,uid.clone());w.set(offered,vec![]);});
        }
    });});
    let root=detail;
    let panel=p.clone();w.effect(move|w|{
        let data=w.get(snap);let uid=w.get(selected);let Some(row)=rows(&data,"transfers").iter().find(|r|r["uid"]==uid)else{look::paragraph(w,root,DETAIL,look::INK,"Select a transfer to review its terms, people, progress, and proof.");return;};
        info(w,root,row);
        super::transfer_policy::mount(&panel,w,root,row,person);
        let expand=toggle(w,root,"Journey location controls",false);let record=model::transport::sharing_record(row,&w.peek(person).unwrap_or_default());let transfer_uid=uid.clone();let p=panel.clone();
        w.effect(move|w|if w.get(expand){let who=w.get(person);super::location::record_panel(&p,w,root,&record,&who,&transfer_uid);});
        let from=row.clone();let id=uid.clone();let group=rows(&data,"transfers").to_vec();
        if !rows(row,"children").is_empty(){button(w,root,"Simulate work in required children",move|w|{
            let person=w.get(person);if let Some(h)=w.ext::<lince_tool_hosts::TransferSimulation>(){(h.0)(w,lince_tool_hosts::TransferSimulationRequest::Group{rows:group.clone(),root:id.clone(),person});}
        });}
        let records=model::workspace::Workspace::records(row);
        if model::workspace::is_transport(row)&&!records.is_empty(){button(w,root,"Map this journey",move|w|{let actor=w.get(person);if let Some(h)=w.ext::<lince_tool_hosts::OpenMap>(){(h.0)(w,lince_tool_hosts::MapTarget{records:records.clone(),person:actor,authority:None,invitation:None});}});}
        for promise in rows(row,"promises"){
            for (name,loan) in [("Simulate promise",false),("Simulate loan schedule",true)]{
                let promise_uid=string(promise,"uid").to_owned();let row=from.clone();button(w,root,&format!("{name} · {}",string(promise,"title")),move|w|{
                    let who=w.get(person);if let Some(h)=w.ext::<lince_tool_hosts::TransferSimulation>(){(h.0)(w,lince_tool_hosts::TransferSimulationRequest::Promise{transfer:row.clone(),promise_uid:promise_uid.clone(),person:who,shared:None,assumption:0,loan});}
                });
            }
        }
        for thread in rows(row,"threads"){for message in rows(thread,"messages"){if let Some(body)=message["body"].as_str().filter(|s|s.len()<131072)
            &&let Ok(shared)=serde_json::from_str::<Value>(body)&&shared["transfer"]==uid{
            for(index,a)in rows(&shared,"assumptions").iter().enumerate(){let row=from.clone();let body=body.to_owned();let promise=a["source"]["promise"].as_str().unwrap_or("").to_owned();button(w,root,"Simulate shared assumption",move|w|{
                let who=w.get(person);if let Some(h)=w.ext::<lince_tool_hosts::TransferSimulation>(){(h.0)(w,lince_tool_hosts::TransferSimulationRequest::Promise{transfer:row.clone(),promise_uid:promise.clone(),person:who,shared:Some(body.clone()),assumption:index,loan:false});}
            });}
        }}}
        for occurrence in rows(row,"occurrences"){for application in rows(occurrence,"applications"){if application["balance"].is_object(){
            let mut balance=application["balance"].clone();balance["selected_transfer"]=json!(uid);button(w,root,"Simulate remaining balance and future dates",move|w|if let Some(h)=w.ext::<lince_tool_hosts::TransferSimulation>(){(h.0)(w,lince_tool_hosts::TransferSimulationRequest::Balance(balance.clone()));});
        }}}
        let panel=panel.clone();
        button(w,root,"Transfer actions",move|w|{let who=w.get(person);let discussion=w.get(panel.discussion);panel.call(w,Request::Transfer(Command::Forms{person:who,record:uid.clone(),discussion}),move|w,v|w.set(offered,v.as_array().cloned().unwrap_or_default()));});
    });
    w.effect(move|w|{for f in w.get(offered){button(w,root,string(&f,"title").to_owned().as_str(),move|w|w.set(form,f.clone()));}});
    let panel=p.clone();w.effect(move|w|{
        let f=w.get(form);if f.is_null(){return;}title(w,root,string(&f,"title"));if !f["review"].is_null(){info(w,root,&f["review"]);}
        if f["step"]==4{info(w,root,&f["summary"]);let viewer=w.signal(String::new());let mut choices=vec![("".into(),"Public preview".into())];for uid in rows(&f["data"],"invitees").iter().filter_map(Value::as_str).chain(f["data"]["creator"].as_str()){choices.push((uid.into(),format!("View as {uid}")));}choice(w,root,choices,viewer);let data=f["data"].clone();w.effect(move|w|{let viewer=w.get(viewer);info(w,root,&model::disclosure_preview(&data,(!viewer.is_empty()).then_some(viewer.as_str()),true));});}
        let mut inputs=Vec::new();for (index,input) in rows(&f,"fields").iter().enumerate(){
            let kind=&input["kind"];let n=field(w,root,string(input,"label"),string(input,"value"),8192);inputs.push((index,n));
            if let Some(reference)=kind["Reference"].as_str(){
                let choices=w.signal(Vec::<Value>::new());let p=panel.clone();let kind=reference.to_owned();
                button(w,root,"Find matching Records",move|w|{let query=value(w,n);p.call(w,Request::Transfer(Command::Pick{query,kind:kind.clone()}),move|w,v|w.set(choices,v.as_array().cloned().unwrap_or_default()));});
                w.effect(move|w|for row in w.get(choices){let id=string(&row,"uid").to_owned();button(w,root,row["head"].as_str().unwrap_or(&id).to_owned().as_str(),move|w|w.set_field_text(n,&id));});
            }
            for options in [kind.get("Choice"),kind.get("DataChoice"),kind.get("OptionalChoice"),kind.get("Selections")].into_iter().flatten(){
                for v in options.as_array().into_iter().flatten(){let data=if v.is_array(){&v[0]}else{v};let raw=if let Some(s)=data.as_str(){s.to_owned()}else{data.to_string()};
                    let many=kind.get("Selections").is_some();
                    button(w,root,v.get(1).and_then(Value::as_str).unwrap_or(&raw).to_owned().as_str(),move|w|{
                        if many{let current=value(w,n);let mut items=current.split(',').map(str::trim).filter(|s|!s.is_empty()).collect::<Vec<_>>();if items.contains(&raw.as_str()){items.retain(|s|*s!=raw.as_str());}else{items.push(&raw);}w.set_field_text(n,&items.join(", "));}
                        else{w.set_field_text(n,&raw);}
                    });
                }
            }
        }
        let lesson=match (f["data"]["action"].as_str(),f["data"]["level"].as_u64()){
            (Some("set-transfer-agreement-level"),Some(1))=>Some(("Check transfer","check a transfer")),
            (Some("set-transfer-agreement-level"),Some(2))=>Some(("Agree to transfer","agree to a transfer")),
            (Some("activate-transfer-occurrence"),_)=>Some(("Activate occurrence","activate a transfer")),
            _=>None
        };
        let mut controls=vec![];if let Some(step)=f["step"].as_u64(){if step>0{controls.push(("Previous","previous"));}if step<4{controls.push(("Next","next"));}else{controls.push(("Submit reviewed terms","submit"));}if step==2{controls.extend([("Add promise","promise"),("Add dependency","dependency")]);}}else if f["data"]["request"]["kind"]=="authorize_participation"&&f["mode"]!="participation-reviewed"{controls.push(("Review private participation request","review_participation"));}else{controls.push((lesson.map_or("Submit reviewed action",|(name,_)|name),"submit"));}
        for (label,op) in controls{let mut_f=f.clone();let inputs=inputs.clone();let panel=panel.clone();
            button(w,root,label,move|w|{if op=="submit"&&lesson.is_some_and(|(_,event)|!w.operation_allowed(event)){return;}let item=panel.item;let mut edited=mut_f.clone();for(index,n)in &inputs{edited["fields"][*index]["value"]=json!(value(w,*n));}
                panel.call(w,Request::Transfer(Command::Edit{form:edited,op:op.into()}),move|w,v|{if op=="submit"{w.set(form,Value::Null);w.set(result,pretty(v).into());w.set(outcome,v.clone());if v["confirmed"]==true && let Some((_,event))=lesson{w.report_operation(item,event);}}else{w.set(form,v.clone());}});
            });
        }
        button(w,root,"Close transfer form",move|w|w.set(form,Value::Null));
    });
    let panel=p.clone();picker(w,root,"Open signed receipt",panel.item,FileMode::Read,FileScope::File,move|w,g,_|{
        let who=w.get(person);panel.call(w,Request::Transfer(Command::ReceiptRead{source:g.into(),person:who}),move|w,v|w.set(form,v.clone()));
    });
    let panel=p.clone();button(w,root,"Receipt library and signing keys",move|w|{let person=w.get(person);panel.call(w,Request::Transfer(Command::ResultForms{person,result:Value::Null}),move|w,v|w.set(offered,v.as_array().cloned().unwrap_or_default()));});
    let panel=p.clone();w.effect(move|w|{
        let v=w.get(outcome);if v.is_null(){return;}
        let p=panel.clone();let result=v.clone();button(w,root,"Actions for this result",move|w|{let person=w.get(person);p.call(w,Request::Transfer(Command::ResultForms{person,result:result.clone()}),move|w,v|w.set(offered,v.as_array().cloned().unwrap_or_default()));});
        let receipt=&v["receipt"];if let (Some(record),Some(document))=(receipt["record"].as_str(),receipt.get("document")){
            let uid=record.to_owned();let review=document.clone();let version=receipt["historical"].as_bool().filter(|on|*on).and_then(|_|receipt["version"].as_u64());let p=panel.clone();
            picker(w,root,"Export reviewed signed receipt",panel.item,FileMode::Create,FileScope::File,move|w,g,_|{let who=w.get(person);p.send(w,Request::Transfer(Command::ReceiptSave{source:g.into(),person:who,record:uid.clone(),version,review:review.clone()}));});
        }
    });
    look::status(w,root,"Transfer result",move|w|w.get(result));
}
