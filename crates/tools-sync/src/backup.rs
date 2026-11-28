//! This form passes the passphrase directly to the local shutdown coordinator.
use super::*;
pub fn mount(w:&mut W,root:Node,submit:impl Fn(&mut W,&str,String)->Result<(),String>+'static){
    let item=w.rows.item[root as usize];
    title(w,root,"Encrypted owner backup");
    note(w,root,"Choose a new file outside the data folder. Lince closes the Cell, captures its database (up to 1 GiB) and owner keys, then reopens. The archive excludes external attachments, interface layouts and live messaging sessions.");
    let dest=w.signal(String::new());let name=w.signal(Arc::<str>::from(""));
    picker(w,root,"Choose archive destination",item,FileMode::Create,FileScope::File,move|w,g,n|{w.set(dest,g.into());w.set(name,n.into());});
    look::status(w,root,"Destination",move|w|w.get(name));
    let phrase=secret(w,root,"Backup passphrase");let confirm=secret(w,root,"Repeat passphrase");let status=w.signal(Arc::<str>::from(""));
    look::status(w,root,"Backup status",move|w|w.get(status));
    button(w,root,"Save, back up and reopen",move|w|{
        let pass=value(w,phrase);let same=pass==value(w,confirm);let dest=w.get(dest);
        if pass.is_empty()||!same||dest.is_empty(){w.set(status,"Choose a destination and enter matching passphrases".into());return;}
        w.set_field_text(phrase,"");w.set_field_text(confirm,"");
        match submit(w,&dest,pass){Ok(())=>w.set(status,"Closing the Cell…".into()),Err(e)=>w.set(status,e.into())}
    });
}
