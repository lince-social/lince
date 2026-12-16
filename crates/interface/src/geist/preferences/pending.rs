//! A command draft is a short-lived local capability. Never place the
//! executable, arguments or working directory in a Call, receipt or history.
use super::*;
use lince_content::reactive::ScopeId;
use std::time::Instant;

pub(super) struct Prepared {
    nonce:String,
    issued:Instant,
    scope:ScopeId,
    change:Change,
    before:model::Command,
}

pub(super) fn install(w:&mut World,owner:&Rc<Owner>) {
    let weak=Rc::downgrade(owner);
    w.set_ext(Rc::new(lince_desktop_settings::commands::Prepare(Rc::new(move |w,change|{
        let owner=weak.upgrade().ok_or("The desktop settings were replaced")?;
        let (id,external)=match &change {
            Change::Program{id,..}=>(id,false),
            Change::External{id,..}=>(id,true),
            _=>return Err("Open a command editor first".into()),
        };
        let (live,before)=current(w,&owner,id,external)?;
        if live!=change {return Err("The command was edited. Prepare it again.".into());}
        let nonce=Pid::generate().ulid();
        let scope=w.current_scope();
        owner.prepared.replace(Some(Prepared{nonce:nonce.clone(),scope,issued:Instant::now(),change,before}));
        let weak=Rc::downgrade(&owner);
        w.within(w.rt.root(),|w|w.after(60_000_000_000,move |_| {
            if let Some(owner)=weak.upgrade() {
                let mut slot=owner.prepared.borrow_mut();
                if slot.as_ref().is_some_and(|p|p.nonce==nonce){slot.take();}
            }
        }));
        Ok(())
    }))));
}

fn current(w:&World,owner:&Owner,id:&str,external:bool)->Result<(Change,model::Command),String> {
    let shared=owner.editor.shared();
    let (editing,table)=if external {
        (shared.editing_external,&shared.external)
    } else {(shared.editing_program,&shared.programs)};
    if w.peek(editing).as_deref()!=Some(id) || id.is_empty() {
        return Err("Keep the same command editor open".into());
    }
    let row=table.get(id).ok_or("The chosen command no longer exists")?;
    let before=w.peek(row.saved).ok_or("The command row closed")?;
    let command=model::Command::of(&row.form.peek(w))?;
    if !external && command.allow_when_locked {
        return Err("A session program cannot run on the lock screen".into());
    }
    let id=id.into();
    Ok((if external {Change::External{id,command}} else {Change::Program{id,command}},before))
}

pub(super) fn verify(w:&World,owner:&Owner,id:&str,external:bool)->Result<(Change,Value),String> {
    let prepared=owner.prepared.borrow();
    let private=prepared.as_ref().ok_or("Prepare this command in its desktop settings editor")?;
    let (live,before)=current(w,owner,id,external)?;
    if !w.rt.scope_alive(private.scope) || private.issued.elapsed()>=Duration::from_secs(60)
        || private.change!=live || private.before!=before {
        return Err("The command or its preparation changed".into());
    }
    Ok((live,json!(private.nonce)))
}
