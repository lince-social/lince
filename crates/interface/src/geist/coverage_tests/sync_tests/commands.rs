use super::{ui,Page,Value,json};
use ui::{Request as Native,blobs::Command as B,directory::Command as D,
    location::Command as L,offers::Command as O,organ::Command as G,
    plugins::Command as P,transfer::Command as T,workspace::Command as W};

pub(super) struct Trial {
    pub wrapper:&'static str,
    pub family:&'static str,
    pub member:&'static str,
    pub args:Value,
    pub private:Option<Native>,
    pub stream:bool,
}

impl Trial {
    pub fn wrapped(&self)->Option<Self> {
        if self.private.is_some() || self.family=="sync-request" {return None;}
        Some(Self {
            wrapper:self.wrapper,family:"sync-request",member:self.wrapper,
            args:json!({"command":self.member,"args":self.args}),private:None,stream:self.stream,
        })
    }
}

pub(super) fn pages()->Vec<(Page,Vec<Native>)> {
    use Native::*;
    let hidden=||"private-fixture".to_owned();
    let data=||json!({"action":"private-fixture"});
    let query=||json!({"source":"record","fields":["uid"]});
    vec![
        (Page::Directory,vec![
            Watch(Page::Directory),
            Directory(D::Enable(true)),
            Directory(D::Remove("folder".into())),
            Directory(D::Save{protein:"all".into(),folder:None,format:"markdown".into(),interval:"17".into()}),
            Directory(D::Binding{uid:"a".into(),create:false,name:"records".into(),folder:None,
                protein:Some("notes".into()),format:"lingua".into(),enabled:true,interval:"41".into()}),
            Directory(D::SetEnabled{uid:"folder".into(),enabled:false}),
            Blob(B::Stop("file".into())),
            Blob(B::Send{recipient:"person".into(),sources:vec![hidden()]}),
            Blob(B::Accept{id:"file".into(),directory:hidden()}),
            Offer(O::Preview{record:"diary".into(),target:"recipient".into()}),
            Offer(O::Send{record:"page".into(),target:"person".into(),hash:"a3".repeat(32)}),
            Offer(O::Thread{id:"thread".into(),accept:false}),
            Offer(O::Replica{root:"root".into(),target:"peer".into()}),
            Offer(O::Move{id:"movement".into(),accept:true}),
            Offer(O::CancelMove("record".into())),
            Offer(O::Transfer{id:"move".into(),transfer:"transfer".into(),person:"recipient".into(),revision:4,accept:true}),
            Plugin(P::Install(hidden())),
            Plugin(P::Operation(json!({"operation":"inspect"}))),
            Workspace(W::Capture{selected_only:true,host:"host".into(),colours:true,expected:None}),
            Workspace(W::CompareSelection{baseline:data(),host:"host".into(),colours:false,expected:None}),
            Workspace(W::Connect{host:"host".into(),catalogue:true}),
            Workspace(W::Login{host:"host".into(),username:"test".into(),password:hidden(),catalogue:false}),
            Workspace(W::Logout{host:"host".into()}),
            Workspace(W::Operation{host:"host".into(),op:json!({"operation":"capabilities"})}),
            Workspace(W::Protein{host:"host".into(),query:query()}),
            Workspace(W::FollowProtein{host:"host".into(),query:query()}),
            Workspace(W::BoardFeed{host:"host".into(),query:query()}),
            Workspace(W::Follow{host:"host".into(),workspace:hidden(),permitted:true}),
            Workspace(W::Component{host:"host".into(),action:data()}),
            Workspace(W::EditBoardField{host:"host".into(),lease:hidden(),uid:"id".into(),
                field:"head".into(),baseline:json!("old"),value:"new".into()}),
            Directory(D::PracticeFile{edit:false}),
        ]),
        (Page::Transfers,vec![
            Transfer(T::Compose{person:"fixture-author".into(),preset:"Trade".into()}),
            Transfer(T::Forms{person:"person".into(),record:"debt".into(),discussion:None}),
            Transfer(T::Pick{query:"effort".into(),kind:"record".into()}),
            Transfer(T::ReceiptRead{source:"source".into(),person:"reader".into()}),
            Transfer(T::SettlementPreview{occurrence:"occurrence".into(),quantity:2.5}),
            Transfer(T::BulkCompletionPreview{transfer:"transfer".into(),occurrences:vec!["a".into(),"b".into()]}),
            Transfer(T::Audience{source:"source".into(),person:"person".into(),revision:2,op:data()}),
            Transfer(T::Karma{record:"record".into(),person:"person".into(),op:data()}),
            Transfer(T::ResultForms{person:"person".into(),result:data()}),
            Transfer(T::Edit{form:data(),op:"edit".into()}),
            Transfer(T::ReceiptSave{source:"source".into(),person:"person".into(),record:"record".into(),
                version:Some(3),review:data()}),
        ]),
        (Page::Location,vec![
            Location(L::FollowController{record:"place".into(),person:"observer".into()}),
            Location(L::Live(data())),Location(L::Saved(data())),
            Location(L::Place{record:"place".into(),lat:1.,lon:2.}),
            Location(L::Resolve{reference:hidden(),person:"person".into()}),
            Location(L::Reference{reference:hidden(),person:"person".into()}),
            Location(L::Authenticate{node:"node".into(),record:"record".into(),person:"person".into(),
                expected:None,username:"test".into(),password:hidden()}),
            Location(L::Publish{person:"person".into(),record:"record".into(),session:hidden(),sequence:1,lat:1.,lon:2.}),
        ]),
        (Page::Organs,vec![
            Organ(G::Identity{host:"host".into()}),
            Organ(G::Share{host:"host".into(),record:"record".into()}),
            Organ(G::Claims{subject:"subject".into(),before:Some("older".into())}),
            Organ(G::Act(data())),Organ(G::ScanFile(hidden())),Organ(G::ScanCamera(4)),
            Organ(G::Cameras),Organ(G::Qr(hidden())),
            Organ(G::Nearby{node:hidden(),name:"fixture".into(),pair:false}),
        ]),
        (Page::Access,vec![Access(ui::access::Command(data()))]),
    ]
}

pub(super) fn unpack(request:Native)->Trial {
    use Native::*;
    macro_rules! named {
        ($member:ident {$($name:ident),*}) => {
            (stringify!($member),json!({$((stringify!($name)):$name),*}))
        }
    }
    let (wrapper,family,(member,args))=match &request {
        Watch(page) => {
            assert!(*page==Page::Directory);
            ("Watch","sync-request",("Watch",json!({"page":"Directory"})))
        }
        Access(_) => ("Access","sync-request",("Access",Value::Null)),
        Directory(cmd) => ("Directory","sync-directory",match cmd {
            D::Enable(enabled)=>named!(Enable{enabled}),
            D::Remove(uid)=>named!(Remove{uid}),
            D::PracticeFile{edit}=>named!(PracticeFile{edit}),
            D::Save{protein,format,interval,folder:None}=>named!(Save{protein,format,interval}),
            D::Binding{uid,create:false,name,folder:None,protein,format,enabled,interval}=>
                named!(Binding{uid,name,protein,format,enabled,interval}),
            D::SetEnabled{uid,enabled}=>named!(SetEnabled{uid,enabled}),
            _=>panic!("A public request introduced an unreviewed directory"),
        }),
        Blob(cmd)=>("Blob","sync-blob",match cmd {
            B::Stop(id)=>named!(Stop{id}),
            B::Send{..}=>("Send",Value::Null),
            B::Accept{..}=>("Accept",Value::Null),
        }),
        Offer(cmd)=>("Offer","sync-offer",match cmd {
            O::Preview{record,target}=>named!(Preview{record,target}),
            O::Send{record,target,hash}=>named!(Send{record,target,hash}),
            O::Thread{id,accept}=>named!(Thread{id,accept}),
            O::Replica{root,target}=>named!(Replica{root,target}),
            O::Move{id,accept}=>named!(Move{id,accept}),
            O::CancelMove(record)=>named!(CancelMove{record}),
            O::Transfer{id,transfer,person,revision,accept}=>named!(Transfer{id,transfer,person,revision,accept}),
        }),
        Plugin(cmd)=>("Plugin","sync-plugin",match cmd {
            P::Install(_)=>("Install",Value::Null),
            P::Operation(args)=>("Operation",args.clone()),
        }),
        Transfer(cmd)=>("Transfer","sync-transfer",match cmd {
            T::Compose{person,preset}=>named!(Compose{person,preset}),
            T::Forms{person,record,discussion:None}=>named!(Forms{person,record}),
            T::Forms{..}=>panic!("A public request introduced a private discussion"),
            T::Pick{query,kind}=>named!(Pick{query,kind}),
            T::ReceiptRead{source,person}=>named!(ReceiptRead{source,person}),
            T::SettlementPreview{occurrence,quantity}=>named!(SettlementPreview{occurrence,quantity}),
            T::BulkCompletionPreview{transfer,occurrences}=>named!(BulkCompletionPreview{transfer,occurrences}),
            T::Audience{..}=>("Audience",Value::Null),
            T::Karma{..}=>("Karma",Value::Null),
            T::ResultForms{..}=>("ResultForms",Value::Null),
            T::Edit{..}=>("Edit",Value::Null),
            T::ReceiptSave{..}=>("ReceiptSave",Value::Null),
        }),
        Location(cmd)=>("Location","sync-location",match cmd {
            L::FollowController{record,person}=>named!(FollowController{record,person}),
            L::Live(_)=>("Live",Value::Null),
            L::Saved(_)=>("Saved",Value::Null),
            L::Place{..}=>("Place",Value::Null),
            L::Resolve{..}=>("Resolve",Value::Null),
            L::Reference{..}=>("Reference",Value::Null),
            L::Authenticate{password,..}=>{
                assert_eq!(password,"private-fixture");
                ("Authenticate",Value::Null)
            }
            L::Publish{..}=>("Publish",Value::Null),
        }),
        Organ(cmd)=>("Organ","sync-organ",match cmd {
            G::Identity{host}=>named!(Identity{host}),
            G::Share{host,record}=>named!(Share{host,record}),
            G::Claims{subject,before}=>named!(Claims{subject,before}),
            G::Act(_)=>("Act",Value::Null),
            G::ScanFile(_)=>("ScanFile",Value::Null),
            G::ScanCamera(n)=>{assert_eq!(*n,4);("ScanCamera",Value::Null)}
            G::Cameras=>("Cameras",Value::Null),
            G::Qr(_)=>("Qr",Value::Null),
            G::Nearby{..}=>("Nearby",Value::Null),
        }),
        Workspace(cmd)=>("Workspace","sync-workspace",match cmd {
            W::Capture{selected_only,host,colours,..}=>named!(Capture{selected_only,host,colours}),
            W::CompareSelection{baseline,..}=>{
                assert_eq!(baseline["action"],"private-fixture");
                ("CompareSelection",Value::Null)
            }
            W::Connect{host,catalogue}=>named!(Connect{host,catalogue}),
            W::Logout{host}=>named!(Logout{host}),
            W::BoardFeed{host,query}=>named!(BoardFeed{host,query}),
            W::FollowProtein{host,query}=>named!(FollowProtein{host,query}),
            W::Protein{host,query}=>named!(Protein{host,query}),
            W::Login{password,..}=>{
                assert_eq!(password,"private-fixture");
                ("Login",Value::Null)
            }
            W::Operation{..}=>("Operation",Value::Null),
            W::Follow{..}=>("Follow",Value::Null),
            W::Component{..}=>("Component",Value::Null),
            W::EditBoardField{..}=>("EditBoardField",Value::Null),
        }),
    };
    let stream=matches!(member,"Watch"|"Follow"|"BoardFeed"|"FollowProtein"|"SettlementPreview"|
        "BulkCompletionPreview"|"Reference"|"FollowController");
    Trial {wrapper,family,member,private:args.is_null().then_some(request),args,stream}
}
