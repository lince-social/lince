//! The mounted Sync panel owns private arguments. Describe the native
//! signatures separately from the public fields an author can supply.
use super::*;

pub(super) fn families() -> &'static [&'static str] {
    &["sync-request","sync-directory","sync-blob","sync-offer","sync-plugin",
      "sync-transfer","sync-location","sync-organ","sync-workspace"]
}

pub(super) fn private(family:&str,member:&str)->bool {
    !matches!((family,member),
        ("sync-request","Watch"|"Directory"|"Blob"|"Offer"|"Plugin"|"Transfer"|"Location"|"Organ"|"Workspace")
        | ("sync-directory","PracticeFile"|"Enable"|"Remove"|"Save"|"Binding"|"SetEnabled")
        | ("sync-blob","Stop")
        | ("sync-offer","Preview"|"Send"|"Thread"|"Replica"|"Move"|"CancelMove"|"Transfer")
        | ("sync-plugin","Operation")
        | ("sync-transfer","Compose"|"Forms"|"Pick"|"ReceiptRead"|"SettlementPreview"|"BulkCompletionPreview")
        | ("sync-location","FollowController")
        | ("sync-organ","Identity"|"Share"|"Claims")
        | ("sync-workspace","Capture"|"Connect"|"Logout"|"BoardFeed"|"FollowProtein"|"Protein"))
}

pub(super) fn arguments(family:&str, member:&str, native:&Value)->Value {
    if private(family,member) { return Value::Null; }
    match (family,member) {
        ("sync-request","Watch")=>json!({"page":"Page"}),
        ("sync-request",_)=>json!({"command":"String","args":"typed public Sync operation"}),
        ("sync-blob","Stop")=>json!({"id":"String"}),
        ("sync-directory","Enable")=>json!({"enabled":"bool"}),
        ("sync-directory","Remove")=>json!({"uid":"String"}),
        ("sync-offer","CancelMove")=>json!({"record":"String"}),
        ("sync-plugin","Operation")=>json!({"operation":"restricted plugin command"}),
        _=>{
            let mut fields=native.clone();
            if let Some(fields)=fields.as_object_mut() {
                match family {
                    "sync-directory"=>{fields.remove("folder");fields.remove("create");}
                    "sync-transfer"=>{fields.remove("discussion");}
                    _=>{}
                }
            }
            fields
        }
    }
}
