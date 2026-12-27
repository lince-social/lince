use super::*;
use ui::workspace::Expectation;
use ui::{access,blobs,directory,location,offers,organ,plugins,transfer,workspace};

#[derive(Clone, Copy)]
pub(super) struct Target {
    pub parent: &'static str,
    pub family: &'static str,
    pub member: &'static str,
    pub page: Page,
}

impl Target {
    pub fn matches(&self,family:&str,name:&str) -> bool {
        (family=="sync-request" && name==self.parent) ||
            (family==self.family && name==self.member)
    }
    pub fn stream(&self) -> bool {
        matches!((self.family,self.member),
            ("sync-request","Watch") |
            ("sync-location","Reference"|"FollowController") |
            ("sync-transfer","SettlementPreview"|"BulkCompletionPreview") |
            ("sync-workspace","Follow"|"FollowProtein"|"BoardFeed"))
    }
}

macro_rules! declarations {
    ($($family:literal => $wrapper:ident($module:ident,$page:ident) {
        units [$($unit:ident),*];
        tuples [$($tuple:ident($ty:ty)),*];
        named [$($named:ident { $($field:ident:$kind:ty),+ }),* $(,)?];
    })+) => {
        pub(super) fn identify(request:&Request)->Target {
            match request {
                Request::Watch(page) => Target {parent:"Watch", family:"sync-request",member:"Watch",page:*page},
                Request::Access(_) => Target {parent:"Access",family:"sync-request",member:"Access",page:Page::Access},
                $(Request::$wrapper(op) => {
                    use $module::Command;
                    let member = match op {
                        $(Command::$unit => stringify!($unit),)*
                        $(Command::$tuple(_) => stringify!($tuple),)*
                        $(Command::$named{..} => stringify!($named),)*
                    };
                    Target {parent:stringify!($wrapper),family:$family,member,page:Page::$page}
                })+
            }
        }
        pub(super) fn describe()->Value {
            let mut declarations = json!({});
            let mut signatures = json!({});
            let mut requests = json!({"Watch":{"0":"Page"},"Access":{"0":"access::Command"}});
            $({
                use $module::Command;
                let mut fields = json!({});
                $(fields[stringify!($unit)] = json!({});)*
                $(
                    const _:fn(Command) = |r| {
                        if let Command::$tuple(v) = r { let _: $ty = v; }
                    };
                    fields[stringify!($tuple)] = json!({"0":stringify!($ty)});
                )*
                $(
                    const _:fn(Command) = |r| {
                        if let Command::$named{$($field),+} = r { $(let _: $kind = $field;)+ }
                    };
                    fields[stringify!($named)] = json!({$((stringify!($field)):stringify!($kind)),+});
                )*
                declarations[$family] = json!(fields.as_object().unwrap().keys().collect::<Vec<_>>());
                signatures[$family] = fields;
                requests[stringify!($wrapper)] = json!({"0":concat!(stringify!($module),"::Command")});
            })+
            const _:fn(Request) = |r| match r {
                Request::Watch(p) => {let _:Page=p;}
                Request::Access(v) => {let _:access::Command=v;}
                $(Request::$wrapper(v) => {let _: $module::Command=v;})+
            };
            declarations["sync-request"] = json!(requests.as_object().unwrap().keys().collect::<Vec<_>>());
            signatures["sync-request"] = requests;
            declarations["sync_arguments"] = signatures;
            declarations
        }
    };
}

declarations! {
    "sync-directory" => Directory(directory,Directory) {
        units [];
        tuples [Enable(bool),Remove(String)];
        named [
            PracticeFile{edit:bool},
            Save{protein:String,folder:Option<String>,format:String,interval:String},
            Binding{uid:String,create:bool,name:String,folder:Option<String>,protein:Option<String>,
                format:String,enabled:bool,interval:String},
            SetEnabled{uid:String,enabled:bool},
        ];
    }
    "sync-blob" => Blob(blobs,Files) {
        units [];
        tuples [Stop(String)];
        named [Send{recipient:String,sources:Vec<String>},Accept{id:String,directory:String}];
    }
    "sync-offer" => Offer(offers,Offers) {
        units [];
        tuples [CancelMove(String)];
        named [
            Preview{record:String,target:String},Send{record:String,target:String,hash:String},
            Thread{id:String,accept:bool},Replica{root:String,target:String},Move{id:String,accept:bool},
            Transfer{id:String,transfer:String,person:String,revision:u64,accept:bool},
        ];
    }
    "sync-plugin" => Plugin(plugins,Plugins) {
        units [];
        tuples [Install(String),Operation(Value)];
        named [];
    }
    "sync-transfer" => Transfer(transfer,Transfers) {
        units [];
        tuples [];
        named [
            Audience{source:String,person:String,revision:u64,op:Value},
            Karma{record:String,person:String,op:Value},Compose{person:String,preset:String},
            Forms{person:String,record:String,discussion:Option<String>},
            ResultForms{person:String,result:Value},Pick{query:String,kind:String},Edit{form:Value,op:String},
            ReceiptRead{source:String,person:String},
            ReceiptSave{source:String,person:String,record:String,version:Option<u64>,review:Value},
            SettlementPreview{occurrence:String,quantity:f64},
            BulkCompletionPreview{transfer:String,occurrences:Vec<String>},
        ];
    }
    "sync-location" => Location(location,Location) {
        units [];
        tuples [Live(Value),Saved(Value)];
        named [
            Place{record:String,lat:f64,lon:f64},FollowController{record:String,person:String},
            Resolve{reference:String,person:String},Reference{reference:String,person:String},
            Authenticate{node:String,record:String,person:String,expected:Option<String>,username:String,password:String},
            Publish{person:String,record:String,session:String,sequence:u64,lat:f64,lon:f64},
        ];
    }
    "sync-organ" => Organ(organ,Organs) {
        units [Cameras];
        tuples [Act(Value),ScanFile(String),ScanCamera(u32),Qr(String)];
        named [Identity{host:String},Share{host:String,record:String},Claims{subject:String,before:Option<String>},
            Nearby{node:String,name:String,pair:bool}];
    }
    "sync-workspace" => Workspace(workspace,Workspace) {
        units [];
        tuples [];
        named [
            Capture{selected_only:bool,host:String,colours:bool,expected:Option<Expectation>},
            CompareSelection{baseline:Value,host:String,colours:bool,expected:Option<Expectation>},
            BoardFeed{host:String,query:Value},
            EditBoardField{host:String,lease:String,uid:String,field:String,baseline:Value,value:String},
            FollowProtein{host:String,query:Value},
            Follow{host:String,workspace:String,permitted:bool},Connect{host:String,catalogue:bool},
            Login{host:String,username:String,password:String,catalogue:bool},Logout{host:String},
            Operation{host:String,op:Value},Protein{host:String,query:Value},Component{host:String,action:Value},
        ];
    }
}
