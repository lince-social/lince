use super::*;
use ui::organ::Command;
use std::sync::LazyLock;
const GROUPS:&[(&str,&[&str])]=&[
    ("Contacts",&["rename-organ-contact","set-contact-trust","set-contact-proximity","forget-organ-contact","audit-contact","grant-organ-login","revoke-organ-login","set-contact-scope","set-contact-delivery","set-sync-policy","sync-now","file-sync-status","start-conversation","reconnect-contact","hide-record-from-contact"]),
    ("Device roster",&["roster-status","roster-create-organ","roster-enrol-token","roster-join-organ","roster-rename-cell","roster-revoke-cell","roster-set-karma-execution","root-key-export","root-key-detach"]),
    ("Pairing",&["add-known-organ","mailbox-requests","mailbox-answer-request","mailbox-retry-saved","mailbox-set-copies","mailbox-use-invite","mailbox-issue-invite"]),
];
fn variants(schema:&Value)->&[Value]{schema["oneOf"].as_array().or(schema["anyOf"].as_array()).map(Vec::as_slice).unwrap_or_default()}
fn resolve<'a>(schema:&'a Value,v:&'a Value)->&'a Value{
    v["$ref"].as_str().and_then(|r|r.strip_prefix('#')).and_then(|r|schema.pointer(r)).unwrap_or(v)
}
fn fields(schema:&Value,v:&Value,social:bool)->Value{
    let k=if social{"command"}else{"action"};let mut properties=v["properties"].clone();
    if let Some(fields)=properties.as_object_mut(){for f in fields.values_mut(){
        let resolved=resolve(schema,f);
        if let Some(alt)=resolved["anyOf"].as_array().and_then(|a|a.iter().find(|p|p["type"]!="null")){*f=resolve(schema,alt).clone();}else{*f=resolved.clone();}
    }}
    json!({"name":v["properties"][k]["const"],"social":social,"required":v["required"],"properties":properties})
}
static FORMS:LazyLock<Value>=LazyLock::new(||{
    let schema=json!(schemars::schema_for!(Action));let social=json!(schemars::schema_for!(nucleus::social::Command));let mut forms=json!({});
    for(g,names)in GROUPS{forms[*g]=Value::Array(variants(&schema).iter().filter(|v|v["properties"]["action"]["const"].as_str().is_some_and(|n|names.contains(&n))).map(|v|fields(&schema,v,false)).collect());}
    forms["Social"]=Value::Array(variants(&social).iter().map(|v|fields(&social,v,true)).collect());forms
});
pub(super) async fn snapshot(cell:&CellRuntime)->Result<Value,String>{
    let mut v=json!({"commands":&*FORMS});
    for topic in ["organs","roster","pairing","nearby"]{
        let q=match topic{"nearby"=>json!({"source":"nearby"}),"organs"=>json!({"source":"record","where":[{"kind_eq":"organ"}],"include":{"contact":true,"conversations":true,"extension":{"namespace":"lince.file_sync"}},"order":[{"asc":"head"}]}),_=>json!({"source":"record","where":[{"kind_eq":"organ"}],"include":{"extension":{"namespace":format!("lince.{topic}")}}})};v[topic]=json!(query(cell,q).await?);
    }
    Ok(v)
}
pub(super) async fn execute(cell:&CellRuntime,cmd:Command,physical:bool)->Result<Value,String>{
    match cmd{
        Command::Act(payload)=>{let action=payload["action"].as_str().ok_or("Missing Organ operation")?;
            if action!="social"&&!GROUPS.iter().any(|(_,names)|names.contains(&action)){return Err("Unknown Organ operation".into());}
            act(cell,serde_json::from_value(payload).map_err(strerr)?).await
        }
        Command::Nearby{node,name,pair}=>if pair{Ok(json!({"organ":cell.pair_nearby(&node,&name).await.map_err(strerr)?}))}else{let(organ,conversation)=cell.chat_nearby(&node,&name).await.map_err(strerr)?;Ok(json!({"organ":organ,"conversation":conversation}))},
        Command::ScanFile(key)=>{
            granted(cell,&key,Mode::Read,Some(Scope::File))?;let bytes=cell.engine.fetch_bytes(None,&key,16*1024*1024).await.map_err(strerr)?;
            let reader=image::ImageReader::new(std::io::Cursor::new(bytes.as_ref())).with_guessed_format().map_err(strerr)?;
            let (w,h)=reader.into_dimensions().map_err(strerr)?;if u64::from(w)*u64::from(h)>16_000_000{return Err("QR image exceeds 16 million pixels".into());}
            Ok(json!({"scanned":engine::pairing::decode_qr(&bytes).map_err(strerr)?.ok_or("No QR code found")?}))
        }
        Command::Qr(raw)=>{
            let(w,pixels)=lince_presentation_models::qr::pixels(&raw)?;
            let mut cursor=std::io::Cursor::new(Vec::new());let image=image::RgbaImage::from_raw(w,w,pixels).ok_or("Could not display QR code")?;
            image.write_to(&mut cursor,image::ImageFormat::Png).map_err(strerr)?;Ok(json!(cursor.into_inner()))
        }
        Command::Cameras if physical=>Ok(json!(crate::media::devices::cameras().list()?.into_iter().map(|c|json!({"index":c.index,"name":c.name})).collect::<Vec<_>>())),
        Command::ScanCamera(index) if physical=>{
            let camera=crate::media::devices::cameras().camera(index).map_err(strerr)?;let frames=camera.frames([640,480],None).map_err(strerr)?;
            tokio::time::timeout(Duration::from_secs(20),async move{loop{
                if let Some(frame)=frames.take(){let pixels=frame.rgb.chunks_exact(3).map(|rgb|((u16::from(rgb[0])*77+u16::from(rgb[1])*150+u16::from(rgb[2])*29)>>8) as u8).collect();
                    let code=engine::pairing::decode_qr_luma(frame.size[0],frame.size[1],pixels).map_err(strerr)?;frames.give_back(frame);if let Some(s)=code{return Ok(json!({"scanned":s}));}}
                if let lince_av::camera::CameraState::Failed(e)=camera.state(){return Err(e);}
                tokio::time::sleep(Duration::from_millis(100)).await;
            }}).await.map_err(|_|"No QR code found before the camera timed out")?
        }
        Command::Cameras|Command::ScanCamera(_)=>Err("The practice Cell has no physical camera".into()),
    }
}
