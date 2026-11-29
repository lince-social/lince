//! Saved directory bindings and the primary flat-file export.
use super::*;

pub enum Command{
    PracticeFile{edit:bool},
    Enable(bool),
    Save{protein:String,folder:Option<String>,format:String},
    Binding{uid:String,create:bool,name:String,folder:Option<String>,protein:Option<String>,format:String,enabled:bool},
    SetEnabled{uid:String,enabled:bool}, Remove(String),
}
/// The old Personal folder's buttons (`information::action_button`): "Panel background", a 1 px
/// accent line, padding 10 × 7, a 15 px label; the column's width.
fn action(w:&mut W,p:Node,label:&str,f:impl Fn(&mut W)+'static)->Node{
    let n=w.label(p,LayoutStyle::default().pad_xy(10.,7.),look::text(15.,look::INK),label);
    w.set_visual(n,Visual{fill:look::SURFACE,border:look::LINE,border_colour:look::ACCENT,..Visual::NONE});
    look::make_button(w,n,Some(label.into()),f);
    n
}

pub(super) fn mount(p:&Rc<Panel>,w:&mut W,body:Node){
    section(w,body,"Personal folder");
    if w.cell_source(p.item).is_some(){
        for (name,operation,edit) in [("Export practice Records","export Records to files",false),("Apply the example file edit","apply a file edit",true)]{
            let panel=p.clone();button(w,body,name,move|w|{
                if !w.operation_allowed(operation){return;}
                let item=panel.item;panel.call(w,Request::Directory(Command::PracticeFile{edit}),move|w,v|if v["confirmed"]==true{w.report_operation(item,operation);});
            });
        }
    }
    let edit=w.signal(None::<(bool,String)>);
    let snap=Rc::new(RefCell::new(Value::Null));
    let generation=w.signal(0u32);
    let target=snap.clone();let panel=p.clone();let watcher=p.clone();
    w.effect(move|w|{w.get(generation);let panel=panel.clone();let target=target.clone();w.untrack(|w|watcher.watch(w,Page::Directory,move|w,data|{
        target.replace(data.clone());let cfg=&data["config"];let enabled=cfg["enabled"]==true;
        let current=string(cfg,"path");
        // The old switch "File sync: on / off", the directory's settings while on, the status;
        // then "Folder syncs".
        let panel2=panel.clone();
        action(w,body,if enabled{"File sync: on"}else{"File sync: off"},move|w|{
            if enabled&&!w.operation_allowed("stop a folder sync"){return;}
            let item=panel2.item;panel2.call(w,Request::Directory(Command::Enable(!enabled)),move|w,_|if enabled{w.report_operation(item,"stop a folder sync");});
        });
        if enabled{button(w,body,"Configure directory",move|w|w.set(edit,Some((false,String::new()))));}
        action(w,body,"Reload settings",move|w|{let n=w.peek(generation).unwrap_or(0);w.set(generation,n.wrapping_add(1));});
        look::label(w,body,look::BODY,look::INK,&if current.is_empty(){(if enabled{"Running"}else{"Stopped"}).to_owned()}else{format!("{} · {current}",if enabled{"Running"}else{"Stopped"})});
        section(w,body,"Folder syncs");
        button(w,body,"Add folder sync",move|w|w.set(edit,Some((true,String::new()))));
        for entry in rows(data,"directories"){
            let s=&entry["settings"];let id=string(s,"uid").to_owned();let name=string(s,"name");
            note(w,body,&format!("{name} · {} · {} · {}",string(s,"path"),string(s,"format"),if entry["checked"]==true{"checked"}else{"waiting"}));
            for conflict in rows(entry,"conflicts"){info(w,body,conflict);}
            let bar=look::row(w,body,4.);let picked=id.clone();button(w,bar,"Edit folder sync",move|w|w.set(edit,Some((true,picked.clone()))));
            let panel2=panel.clone();let uid=id.clone();let on=s["enabled"]==true;
            button(w,bar,if on{"Stop folder sync"}else{"Start folder sync"},move|w|{
                if on&&!w.operation_allowed("stop a folder sync"){return;}let item=panel2.item;
                panel2.call(w,Request::Directory(Command::SetEnabled{uid:uid.clone(),enabled:!on}),move|w,_|if on{w.report_operation(item,"stop a folder sync");});
            });
            let confirmation=w.signal(false);button(w,bar,"Remove…",move|w|w.set(confirmation,true));
            let panel2=panel.clone();w.effect(move|w|if w.get(confirmation){
                let panel=panel2.clone();let id=id.clone();button(w,bar,"Confirm removal",move|w|panel.send(w,Request::Directory(Command::Remove(id.clone()))));
                button(w,bar,"Keep folder sync",move|w|w.set(confirmation,false));
            });
        }
    }));});
    let panel=p.clone();w.effect(move|w|{
        let Some((binding,uid))=w.get(edit) else{return};let data=snap.borrow();let create=binding&&uid.is_empty();
        let s=if binding{rows(&data,"directories").iter().map(|e|&e["settings"]).find(|s|s["uid"]==uid).unwrap_or(&Value::Null)}else{&data["config"]};
        let enabled=toggle(w,body,"Enabled",s["enabled"].as_bool().unwrap_or(true));
        let name=binding.then(||field(w,body,"Name",string(s,"name"),256));
        let id=create.then(||field(w,body,"Folder sync identifier","",128));
        let format=w.signal(s["format"].as_str().unwrap_or("markdown").to_owned());choice(w,body,vec![("markdown".into(),"Markdown".into()),("lingua".into(),"Lingua".into())],format);
        let protein=w.signal(string(s,"protein").to_owned());let mut proteins=vec![("".into(),"All Records".into())];proteins.extend(rows(&data,"proteins").iter().map(|r|(string(r,"uid").into(),string(r,"head").into())));choice(w,body,proteins,protein);
        let folder:Signal<Option<String>>=w.signal(None);let label=w.signal(Arc::<str>::from(string(s,"path")));
        look::status(w,body,"Directory",move|w|w.get(label));
        picker(w,body,"Choose directory",panel.item,FileMode::ReadWrite,FileScope::Folder,move|w,g,n|{w.set(folder,Some(g.into()));w.set(label,n.into());});
        let p=panel.clone();button(w,body,"Save directory",move|w|{
            let op=if binding{Command::Binding{uid:id.map(|n|value(w,n)).unwrap_or_else(||uid.clone()),create,name:name.map(|n|value(w,n)).unwrap_or_default(),folder:w.get(folder),protein:Some(w.get(protein)).filter(|s|!s.is_empty()),format:w.get(format),enabled:w.get(enabled)}}
            else{Command::Save{protein:w.get(protein),folder:w.get(folder),format:w.get(format)}};
            p.call(w,Request::Directory(op),move|w,_|w.set(edit,None));
        });
        button(w,body,"Close directory settings",move|w|w.set(edit,None));
    });
}
