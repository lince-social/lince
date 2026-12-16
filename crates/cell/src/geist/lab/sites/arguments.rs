use super::*;

pub(super) fn describe()->Value {
    let commands=lince_laboratory::geist_owner_arguments!(Edit {
        "inspect" => Inspect {head:Option<Digest>},
        "export" => Export {head:Digest,format:exchange::Format},
        "draft" => Draft {package:Box<project::SitePackage>,ledger_branch:u64},
        "page" => Page {query:project::SiteQuery,cursor:Option<project::SiteCursor>},
        "grant" => Grant {head:Digest,query:project::SiteQuery,until_ms:i64,ticket:String},
        "region" => Region {grant:String,cursor:Option<project::SiteCursor>},
        "revoke" => Revoke {grant:String},
        "preview" => Preview {head:Option<Digest>,input:Box<project::Request>},
        "continue" => Continue {head:Digest,operations:Vec<project::Operation>},
        "keep" => Keep {candidate:String,ticket:String,replay:Option<Box<project::Request>>,parent:Option<Digest>},
        "undo" => Undo {head:Digest,ticket:String},
    });
    json!({"commands":commands,"operations":project::operation_arguments()})
}
