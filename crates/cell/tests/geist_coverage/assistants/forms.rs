use super::*;

pub(super) fn samples() -> Vec<(&'static str,Value)> {
    let agent = json!({"command":"/fixture/agent","args":[],"directory":"/fixture",
        "session_meta":{},"options":{},"additional_directories":[],"environment":{}});
    let settings = json!({"enabled":false,"provider":"local","model":"fixture",
        "endpoint":"http://127.0.0.1:1/","directory":"/fixture"});
    let endpoint = json!({"url":"http://127.0.0.1:1/","model":"fixture",
        "allow_cloud":false,"requires_key":false});
    let entry = json!({"request_id":"private","target":"agent","text":"List the sample","content":[]});
    let mut all = vec![];
    for value in [
        json!("Directory"),
        json!({"Activate":{"record":"agent","value":"sample","request_id":"test"}}),
        json!({"CancelActivations":{"record":"agent"}}),
        json!({"SessionReset":{"thread":"thread"}}),
        json!({"AgentLogout":{"record":"agent"}}),
        json!({"AssistantDirectory":{"record":"agent","offset":0,"limit":8}}),
        json!({"AssistantSend":{"request":entry}}),
        json!({"AssistantContinue":{"conversation":{"target":"agent","thread":"thread"},"request":entry}}),
        json!({"AssistantInspect":{"request_id":"private"}}),
        json!({"Delete":{"record":"agent"}}),
        json!({"Create":{"head":"Example"}}),
        json!({"InspectThread":{"thread":"thread"}}),
        json!({"InspectParticipant":{"thread":"thread","record":"agent"}}),
        json!({"Behavior":{"record":"agent","prompt_parent":null,"run_assigned":false}}),
        json!({"WorkingDirectory":{"record":"agent","directory":"/fixture"}}),
        json!({"ProjectAccess":{"record":"agent","thread":null,"directory":"/fixture","scope":"folder","confirmed":false}}),
        json!({"ContextSettings":{"record":"agent","settings":{}}}),
        json!({"RefreshInstructions":{"record":"agent","thread":"thread"}}),
        json!({"RetryAssignment":{"record":"agent","thread":"thread"}}),
        json!({"AgentConfigure":{"record":"agent","config":agent}}),
        json!({"AgentOptions":{"record":"agent","config":agent}}),
        json!({"AgentSetOption":{"record":"agent","option":"brief","value":true}}),
        json!({"SessionOptions":{"thread":"thread"}}),
        json!({"SessionDirectories":{"thread":"thread","directories":["/fixture"]}}),
        json!({"SessionSetOption":{"thread":"thread","option":"brief","value":true}}),
        json!({"AgentDiscover":{"record":"agent","config":agent}}),
        json!({"AgentCheck":{"record":"agent","config":agent}}),
        json!({"AgentCancelLogin":{"record":"agent"}}),
        json!({"AgentAuthenticate":{"record":"agent","method":"fixture"}}),
        json!({"AgentQuestionAnswer":{"record":"agent","request":"question","answer":{"action":"decline"}}}),
        json!({"AgentPermission":{"record":"agent","thread":"thread","request":"permission","option":null}}),
        json!({"OpenTools":{"record":"agent","thread":"thread"}}),
        json!({"CloseTools":{"record":"agent","thread":"thread"}}),
        json!({"Prepare":{"record":"agent"}}),
        json!({"ThreadProject":{"record":"agent","thread":"thread","directory":"/fixture","access":"read"}}),
        json!({"Reauthenticate":{"account":"example"}}),
        json!({"AccountName":{"account":"example","name":"Work"}}),
        json!({"ManualModel":{"account":"example","model":"example"}}),
        json!({"RefreshModels":{"account":"example"}}),
        json!({"BrowserStart":{"record":"agent","settings":settings}}),
        json!({"BrowserPoll":{"record":"agent","attempt":"login-1"}}),
        json!({"BrowserCancel":{"record":"agent","attempt":"login-1"}}),
        json!({"Inspect":{"record":"agent"}}),
        json!({"InspectDashboard":{"record":"agent"}}),
        json!({"InspectToolHistory":{"thread":"thread","message":"one"}}),
        json!({"Configure":{"record":"agent","settings":settings,"api_key":null}}),
        json!({"Stop":{"thread":"thread"}}),
        json!({"StopChild":{"record":"agent","thread":"thread"}}),
        json!({"StopFiote":{"thread":"thread","fiote":"agent"}}),
        json!({"AskAgain":{"thread":"thread","fiote":"agent"}}),
        json!("Accounts"),
        json!({"UseAccount":{"record":"agent","account":"local:default:http://127.0.0.1:1/:","model":"fixture"}}),
        json!({"Connect":{"record":"agent","provider":"openai","auth_method":"none","endpoint":"http://127.0.0.1:1/v1/","api_key":null}}),
        json!({"AccountModel":{"account":"local:default:http://127.0.0.1:1/:","model":"fixture","favorite":true,"default":false}}),
        json!("StopAll"),
        json!({"ThreadList":{"query":{"search":"","offset":0,"limit":8}}}),
        json!({"ThreadMove":{"thread":"thread","quantity":0,"order":[]}}),
        json!({"ThreadMark":{"thread":"thread","pinned":true,"read":true}}),
        json!({"NewThread":{"source":null,"title":"Example","recipients":[{"id":"agent","mode":"always"}],"choices":[]}}),
        json!({"Recipients":{"thread":"thread","recipients":[{"id":"agent","mode":"mentioned"}]}}),
        json!({"ThreadChoose":{"thread":"thread","choice":{"fiote":"agent","model":"fixture"}}}),
        json!({"Writing":{"thread":"thread","writing":false}}),
        json!({"Picture":{"record":"agent","picture":null}}),
    ] {
        all.push(("fiote",value));
    }
    for value in [
        json!({"operation":"inspect"}),
        json!({"operation":"discover","refresh_registry":false}),
        json!({"operation":"deselect"}),
        json!({"operation":"save","profile":{"id":"example","name":"Private","connection":{"route":"external"}}}),
        json!({"operation":"remove","id":"example"}),
        json!({"operation":"select","id":"example","api_key":null}),
        json!({"operation":"replace-key","id":"example","account":"local","api_key":"fixture"}),
        json!({"operation":"check","id":"example"}),
        json!({"operation":"test","id":"example"}),
        json!({"operation":"logout","id":"example"}),
    ] {
        all.push(("fiote",json!({"Connections":{"record":"agent","request":value}})));
    }
    for value in [
        json!("Inspect"),
        json!({"ConfigureWake":{"profile":null}}),
        json!({"WokenSegment":{"owner":"private","generation":1,"segment":2,"audio":"sample"}}),
        json!({"StartListening":{"mode":"Addressed","owner":"private","target":"agent","routing":false}}),
        json!({"StopListening":{"owner":"private","generation":1}}),
        json!({"PauseListening":{"owner":"private","generation":1}}),
        json!({"ResumeListening":{"owner":"private","generation":1}}),
        json!({"ListeningSegment":{"owner":"private","generation":1,"segment":1,"audio":"sample"}}),
        json!({"SelectMode":{"mode":"Local"}}),
        json!({"SelectLocal":{"model":"Phonon"}}),
        json!({"InstallLocal":{"job":"local","source":null}}),
        json!({"StartLocal":{"job":"local","audio":"sample"}}),
        json!({"InstallDecision":{"job":"logic","source":null}}),
        json!({"SelectDecision":{"model":"Laya"}}),
        json!({"Decide":{"job":"decision","input":{"request_id":"sample","generation":1,
            "text":"Hello","context":"{}","candidates":[],"admission":true,"routing":false}}}),
        json!({"ConfigureEndpoint":{"settings":endpoint,"credential":null}}),
        json!({"StartEndpoint":{"job":"endpoint","settings":endpoint,"audio":"sample"}}),
        json!({"Poll":{"job":"local"}}),
        json!({"Cancel":{"job":"local"}}),
    ] {
        all.push(("speech",value));
    }
    for value in [
        json!("Inspect"),
        json!({"Install":{"job":"voice","source":null}}),
        json!({"Speak":{"job":"voice","text":"Example","voice":"af_heart"}}),
        json!({"Poll":{"job":"voice"}}),
        json!({"Cancel":{"job":"voice"}}),
    ] {
        all.push(("speech",json!({"Voice":{"request":value}})));
    }
    all
}
