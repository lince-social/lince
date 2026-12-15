//! Owner-narrowed site views. Knowing the ID gives no access outside the
//! original principal, Cell and branch. A change to the branch invalidates
//! the projection, including cached aliases and evidence of an empty area.
use super::*;

const MAX_MS:i64=86_400_000;
const UNAVAILABLE:&str="Unavailable region";

pub(super) fn describe()->Value {
    json!({
        "scope":"A saved private site, exact head, task, local metre box, fields and page budget. Includes fully enclosed proxies only.",
        "read":{"owner":"laboratory","member":"site","version":1,"subject":"site branch",
            "args":{"do":"region","grant":"Owner receipt","cursor":null}},
        "grant":{"do":"grant","ticket":"Unique review ID","head":"Current saved head",
            "until_ms":"Absolute expiry in Unix milliseconds, up to one day",
            "query":{"task":"Inspect proposed clearances","limit":32,"bytes":16384,
                "token_limit":8192,"reply_tokens":1024,
                "projection":{"Region":{"bounds_m":[[-5,-5,0],[5,5,4]],"centres":true,
                    "extents":true,"names":false}}}},
        "revoke":{"do":"revoke","grant":"Owner receipt"},
        "scope_change":"Review a new projection. Revocation prevents replay of the previous grant.",
    })
}

#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    version:u8,
    principal:Digest,
    head:Digest,
    query:project::SiteQuery,
    until_ms:i64,
    issued_ms:i64,
    revoked:bool,
}

impl Grant {
    fn active(&self,principal:Digest,head:Digest,at:i64)->Result<(),String> {
        if self.principal!=principal || self.head!=head || self.version!=1 || self.revoked
            || self.issued_ms>at || self.until_ms<=at || self.until_ms-self.issued_ms>MAX_MS
        {return Err(UNAVAILABLE.into());}
        self.query.validate_region()
    }
}

fn at()->i64 {nucleus::execution::now().timestamp_millis()}

fn location(store:&Private,id:&str)->Result<std::path::PathBuf,String> {
    if id.len()!=64 || !id.bytes().all(|v|v.is_ascii_hexdigit()) {
        return Err(UNAVAILABLE.into());
    }
    Ok(store.0.join("site-regions").join(id))
}

fn save(store:&Private,id:&str,record:&Grant)->Result<(),String>{
    let seal=identity(&("region/v1",id,record))?;
    archive::write(&location(store,id)?,&(seal,record))
}

fn open(store:&Private,id:&str,principal:Digest)->Result<Grant,String> {
    let (seal,record):(Digest,Grant)=archive::load(&location(store,id)?)?.ok_or(UNAVAILABLE)?;
    if record.principal!=principal || seal!=identity(&("region/v1",id,&record))? {
        return Err(UNAVAILABLE.into());
    }
    Ok(record)
}

pub(super) fn grant(
    store:&Private,principal:Digest,head:Digest,query:project::SiteQuery,
    until_ms:i64,ticket:&str,authorize:impl Fn()->Result<(),String>,
)->Result<Value,String>{
    if ticket.trim().is_empty() || ticket.len()>256 {
        return Err("Choose a fresh review ticket for this region".into());
    }
    query.validate_region()?;
    let id=digest(&("private-site-region-1",principal,ticket))?;
    let _lock=store.lock(&format!("region-{id}"))?;
    authorize()?;
    let now=at();
    let replayed=location(store,&id)?.try_exists().map_err(error)?;
    if replayed {
        let saved=open(store,&id,principal)?;
        saved.active(principal,head,now)?;
        if saved.until_ms!=until_ms || identity(&saved.query)?!=identity(&query)? {
            return Err("The ticket already describes another region".into());
        }
    } else {
        if until_ms<=now || until_ms>now.saturating_add(MAX_MS) {
            return Err("Choose an expiry within the next day".into());
        }
        save(store,&id,&Grant {
            version:1,principal,head,query:query.clone(),until_ms,issued_ms:now,revoked:false,
        })?;
    }
    Ok(json!({"grant":id,"until_ms":until_ms,"query":query,"replayed":replayed,
        "operation":{"do":"region","grant":id,"cursor":null}}))
}

pub(super) fn revoke(
    store:&Private,pages:&mut Pages,principal:Digest,id:&str,
)->Result<Value,String>{
    location(store,id)?;
    let _lock=store.lock(&format!("region-{id}"))?;
    let mut entry=open(store,id,principal)?;
    let replayed=entry.revoked;
    if !replayed {
        entry.revoked=true;
        save(store,id,&entry)?;
    }
    let key=identity(&(principal,id))?;
    pages.entries.retain(|((scope,_,_),_)|*scope!=key);
    Ok(json!({"grant":id,"revoked":true,"replayed":replayed}))
}

pub(super) fn region(
    store:&Private,pages:&mut Pages,principal:Digest,head:Digest,id:&str,
    cursor:Option<project::SiteCursor>,cancel:&Cancel,
    load:impl FnOnce()->Result<project::Reply,String>,authorize:impl Fn()->Result<(),String>,
)->Result<Value,String>{
    authorize()?;
    let saved=open(store,id,principal)?;
    saved.active(principal,head,at())?;
    let key=identity(&(principal,id))?;
    let mut value=pages.page(key,head,saved.query,cursor,load,cancel)?;
    authorize()?;
    open(store,id,principal)?.active(principal,head,at())?;
    if cancel.is_cancelled(){return Err(UNAVAILABLE.into());}
    let map=value.as_object_mut().ok_or(UNAVAILABLE)?;
    for private in ["head","revision","epoch","inspected","cache_hit","index_rows","index_bytes"] {
        map.remove(private);
    }
    map.insert("grant".into(),json!(id));
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_regions_bind_the_query_head_principal_expiry_and_revocation() {
        let root=tempfile::tempdir().unwrap();
        let store=Private(root.path().to_path_buf());
        let mut query:project::SiteQuery=serde_json::from_value(describe()["grant"]["query"].clone()).unwrap();
        query.limit=1;
        let mut world=project::World::empty("studio","east north up",1);
        for (id,x,label) in [(1,1.,"inside"),(2,2.,"inside"),(3,4.9,"crosses"),(4,7.,"outside")] {
            world.parts.insert(id,project::Part::proxy(id,label,[x,1.,1.],[1.,1.,1.]));
        }
        let reply=project::Reply{source:[8;32],world,receipts:vec![]};
        let actor=[1;32];
        let head=[2;32];
        let deadline=at()+60_000;
        let issue=|query:project::SiteQuery|grant(&store,actor,head,query,deadline,"choose",||Ok(()));
        let opened=issue(query.clone()).unwrap();
        let id=opened["grant"].as_str().unwrap();
        assert_eq!(issue(query.clone()).unwrap()["replayed"],true);
        let mut wider=query.clone();
        wider.limit=2;
        assert!(issue(wider).is_err());
        let mut pages=Pages::default();
        let cancel=Cancel::new().unwrap();
        let page=|pages:&mut Pages,actor,head,cursor|region(&store,pages,actor,head,id,cursor,&cancel,
            ||Ok(reply.clone()),||Ok(()));
        let first=page(&mut pages,actor,head,None).unwrap();
        assert!(!first.to_string().contains("inside"));
        assert_eq!(first["rows"][0]["Region"]["centre_m"],json!([1.,1.,1.]));
        assert!(first.get("index_rows").is_none() && first.get("head").is_none());
        let resume=||Some(serde_json::from_value(first["next"].clone()).unwrap());
        let second=page(&mut pages,actor,head,resume()).unwrap();
        assert_eq!(second["complete"],true);
        assert_eq!(second["covered"],2);
        assert_ne!(first["rows"][0]["Region"]["alias"],second["rows"][0]["Region"]["alias"]);
        assert!(page(&mut pages,[4;32],head,resume()).is_err());
        assert!(page(&mut pages,actor,[9;32],resume()).is_err());
        assert!(open(&store,id,actor).unwrap().active(actor,head,deadline).is_err());
        assert!(revoke(&store,&mut pages,[4;32],id).is_err());
        assert_eq!(revoke(&store,&mut pages,actor,id).unwrap()["revoked"],true);
        assert!(pages.entries.is_empty());
        assert!(page(&mut pages,actor,head,resume()).is_err());
        assert!(issue(query).is_err());
    }
}
