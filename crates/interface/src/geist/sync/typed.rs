//! Operations with ordinary arguments. In particular, no typed field accepts
//! a file grant, password, invitation, private lease, or device authorization.
use super::*;
use ui::{blobs::Command as Blob, directory::Command as Directory, location::Command as Location,
    offers::Command as Offer, organ::Command as Organ, plugins::Command as Plugin,
    transfer::Command as Transfer, workspace::Command as Workspace};

pub(super) fn page(value:&str) -> Result<Page,String> {
    match value {
        "Directory" => Ok(Page::Directory), "Files" => Ok(Page::Files),
        "Offers" => Ok(Page::Offers), "Plugins" => Ok(Page::Plugins),
        "Workspace" => Ok(Page::Workspace), "Location" => Ok(Page::Location),
        "Access" => Ok(Page::Access), "Transfers" => Ok(Page::Transfers),
        "Organs" => Ok(Page::Organs), _ => Err("Choose an existing Sync page".into()),
    }
}

fn valid_name(value:&str) -> bool {
    !value.trim().is_empty() && value.len()<=512 && !value.chars().any(char::is_control)
}

fn format(name:&str,interval:&str)->bool {
    matches!(name,"markdown"|"lingua") && interval.parse::<u64>().is_ok_and(|s| (1..=86400).contains(&s))
}

pub(super) fn parse(family:&str,name:&str,args:&Value) -> Result<Request,String> {
    if nucleus::json::encoded_len(args).map_err(|e|e.to_string())?>65536 {
        return Err("Sync arguments exceed 64 KiB".into());
    }
    let malformed = || format!("Check arguments for {family}/{name}");
    if family=="sync-request" {
        if name=="Watch" {
            if args.as_object().is_none_or(|m|m.len()!=1) {return Err(malformed());}
            return Ok(Request::Watch(page(args["page"].as_str().ok_or_else(malformed)?)?));
        }
        if args.as_object().is_none_or(|m|m.len()!=2 || !m.contains_key("args")) {
            return Err(malformed());
        }
        let family = match name {
            "Directory"=>"sync-directory", "Offer"=>"sync-offer", "Plugin"=>"sync-plugin",
            "Blob"=>"sync-blob", "Transfer"=>"sync-transfer", "Location"=>"sync-location",
            "Workspace"=>"sync-workspace", "Organ"=>"sync-organ", _=>return Err(malformed()),
        };
        return parse(family,args["command"].as_str().ok_or_else(malformed)?,&args["args"]);
    }
    // Only the listed keys can reach a native constructor. Reject a misspelled
    // or extra field instead of changing the meaning of a reviewed request.
    macro_rules! fields {
        ($($key:ident:$ty:ty),+ $(,)?) => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args { $($key:$ty),+ }
            let Args { $($key),+ } = serde_json::from_value(args.clone()).map_err(|_|malformed())?;
        }
    }
    macro_rules! command {
        ($family:ident::$kind:ident { $($key:ident:$ty:ty),+ }) => {{
            fields!($($key:$ty),+);
            Request::$family($family::$kind{$($key),+})
        }}
    }
    let request = match (family,name) {
        ("sync-directory","PracticeFile") => command!(Directory::PracticeFile{edit:bool}),
        ("sync-directory","Enable") => {
            fields!(enabled:bool); Request::Directory(Directory::Enable(enabled))
        }
        ("sync-directory","Remove") => {
            fields!(uid:String); Request::Directory(Directory::Remove(uid))
        }
        ("sync-directory","Save") => {
            fields!(protein:String, format:String, interval:String);
            Request::Directory(Directory::Save{protein,format,interval,folder:None})
        }
        ("sync-directory","Binding") => {
            fields!(uid:String, name:String, protein:Option<String>, format:String, enabled:bool, interval:String);
            Request::Directory(Directory::Binding{uid,create:false,name,protein,format,enabled,interval,folder:None})
        }
        ("sync-directory","SetEnabled") => command!(Directory::SetEnabled{uid:String,enabled:bool}),
        ("sync-blob","Stop") => { fields!(id:String); Request::Blob(Blob::Stop(id)) }
        ("sync-offer","Preview") => command!(Offer::Preview{record:String,target:String}),
        ("sync-offer","Send") => command!(Offer::Send{record:String,target:String,hash:String}),
        ("sync-offer","Thread") => command!(Offer::Thread{id:String,accept:bool}),
        ("sync-offer","Replica") => command!(Offer::Replica{root:String,target:String}),
        ("sync-offer","Move") => command!(Offer::Move{id:String,accept:bool}),
        ("sync-offer","CancelMove") => {
            fields!(record:String); Request::Offer(Offer::CancelMove(record))
        }
        ("sync-offer","Transfer") =>
            command!(Offer::Transfer{id:String,transfer:String,person:String,revision:u64,accept:bool}),
        ("sync-plugin","Operation") => {
            use nucleus::plugins::Command;
            let op:Command = serde_json::from_value(args.clone()).map_err(|_|malformed())?;
            if matches!(op,Command::Install{..}|Command::Invoke{..}|Command::Preview{..}|Command::SaveBinding{..}) {
                return Err("Prepare plugin input in the current Sync panel".into());
            }
            Request::Plugin(Plugin::Operation(args.clone()))
        }
        ("sync-transfer","Compose") => command!(Transfer::Compose{person:String,preset:String}),
        ("sync-transfer","Forms") => {
            fields!(person:String,record:String);
            Request::Transfer(Transfer::Forms{person,record,discussion:None})
        }
        ("sync-transfer","Pick") => command!(Transfer::Pick{query:String,kind:String}),
        ("sync-transfer","ReceiptRead") => command!(Transfer::ReceiptRead{source:String,person:String}),
        ("sync-transfer","SettlementPreview") =>
            command!(Transfer::SettlementPreview{occurrence:String,quantity:f64}),
        ("sync-transfer","BulkCompletionPreview") =>
            command!(Transfer::BulkCompletionPreview{transfer:String,occurrences:Vec<String>}),
        ("sync-location","FollowController") =>
            command!(Location::FollowController{record:String,person:String}),
        ("sync-organ","Identity") => command!(Organ::Identity{host:String}),
        ("sync-organ","Share") => command!(Organ::Share{host:String,record:String}),
        ("sync-organ","Claims") => command!(Organ::Claims{subject:String,before:Option<String>}),
        ("sync-workspace","Capture") if args==&json!({}) => Request::Workspace(Workspace::Capture),
        ("sync-workspace","Connect") => command!(Workspace::Connect{host:String,catalogue:bool}),
        ("sync-workspace","Logout") => command!(Workspace::Logout{host:String}),
        ("sync-workspace","BoardFeed"|"FollowProtein"|"Protein") => {
            fields!(host:String,query:Value);
            let parsed:protein::Protein = serde_json::from_value(query.clone()).map_err(|_|malformed())?;
            Request::Workspace(match name {
                "BoardFeed" if parsed.source==protein::Source::Record && parsed.aggregate.is_none() =>
                    Workspace::BoardFeed{host,query},
                "FollowProtein" => Workspace::FollowProtein{host,query},
                "Protein" => Workspace::Protein{host,query},
                _ => return Err(malformed()),
            })
        }
        _ => return Err("Prepare this private operation in the matching Sync panel".into()),
    };
    let valid = match &request {
        Request::Directory(Directory::Binding{uid,name,format:f,interval,..}) =>
            valid_name(uid) && valid_name(name) && format(f,interval),
        Request::Directory(Directory::Save{format:f,interval,..}) => format(f,interval),
        Request::Offer(Offer::Send{hash,..}) => hash.len()==64 && hash.bytes().all(|n| n.is_ascii_hexdigit()),
        Request::Transfer(Transfer::SettlementPreview{quantity,..}) => quantity.is_finite() && *quantity>0.,
        Request::Transfer(Transfer::BulkCompletionPreview{occurrences,..}) =>
            !occurrences.is_empty() && occurrences.iter().all(|s|valid_name(s)),
        _ => true,
    };
    if !valid || args.as_object().is_some_and(|values| values.iter().any(|(k,v)|
        v.as_str().is_some_and(|s| !matches!(k.as_str(),"query"|"preset"|"protein"|"host") && !valid_name(s)))) {
        return Err(malformed());
    }
    Ok(request)
}
