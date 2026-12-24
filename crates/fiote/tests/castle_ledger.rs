//! Nothing left behind (institute/trails/final/design/30-Direction.md, F4 and "Where everything goes"):
//! every Fiote request, connection request and voice or speech operation has a home in the new
//! Castle, or the reason none sends it. A request added without a line here fails, and so does a
//! line whose control no longer exists in the Castle's source.
//!
//! The requests are the keys of `fiote::communication::requests::arguments()`, read when the test
//! runs, so the test lives where requests are added. The controls are looked for in the source of
//! the Fiote Castle, Boards (the conversation and composer) and the media components (dictation),
//! read when the test runs: moving a control to another file keeps the test passing and removing
//! it does not.
use std::{collections::BTreeSet, fs, path::Path};

/// Where a request is sent from.
enum Home {
    /// A control sends it: its name as the source spells it, and where it is.
    Control(&'static str, &'static str),
    /// A control whose name comes from data (an agent program's option or sign-in method): what
    /// names it, and where. Its request must be named in the Castle's source.
    Named(&'static str, &'static str),
    /// A run started by a control sends it while it lives: that control, and when.
    Run(&'static str, &'static str),
    /// No control sends it: why.
    Nothing(&'static str),
}
use Home::*;

/// One line per request, `family.Key`, in the order of `requests::arguments()`.
const LEDGER: &[(&str, Home)] = &[
    // Fiote requests (`fiote::config::Request`).
    (
        "fiote.Connections",
        Control(
            "Check",
            "Settings → Providers → an account (the operations are below)",
        ),
    ),
    (
        "fiote.Activate",
        Control("Run now", "Settings → Fiotes → a Fiote → What it is doing"),
    ),
    (
        "fiote.CancelActivations",
        Control(
            "Stop all its work",
            "Settings → Fiotes → a Fiote → What it is doing",
        ),
    ),
    (
        "fiote.SessionReset",
        Control(
            "Use Fiote's settings again",
            "… → Thread details → Who answers, for an agent program's session",
        ),
    ),
    (
        "fiote.AgentLogout",
        Control(
            "Log out of agent",
            "Settings → Providers → an agent program's account, its sign-in part",
        ),
    ),
    (
        "fiote.Directory",
        Nothing("The Castle's own status watch asks for it while no Fiote is chosen."),
    ),
    (
        "fiote.AssistantDirectory",
        Control(
            "More recipients",
            "New thread with Automatic when a local model decides (Settings → Threads)",
        ),
    ),
    (
        "fiote.AssistantSend",
        Control(
            "Send assistant request",
            "New thread with Automatic when a local model decides (Settings → Threads)",
        ),
    ),
    (
        "fiote.AssistantContinue",
        Nothing(
            "A reply in the Castle is an ordinary message in its thread; only the Geist and outside callers continue an assistant conversation by request.",
        ),
    ),
    (
        "fiote.AssistantInspect",
        Control(
            "Inspect last request",
            "New thread with Automatic when a local model decides (Settings → Threads)",
        ),
    ),
    (
        "fiote.Delete",
        Control(
            "Delete this Fiote",
            "Settings → Fiotes → a Fiote → Advanced",
        ),
    ),
    ("fiote.Create", Control("Create", "Settings → Fiotes → Add")),
    (
        "fiote.InspectThread",
        Nothing("The Castle's status watch asks for the shown thread by itself."),
    ),
    (
        "fiote.Behavior",
        Control(
            "Save changes",
            "Settings → Fiotes → a Fiote, after Inherits from or Assigned work changed",
        ),
    ),
    (
        "fiote.WorkingDirectory",
        Control(
            "Change",
            "Settings → Fiotes → a Fiote → What it may touch: the folder picker; Use parent's clears it",
        ),
    ),
    (
        "fiote.RefreshInstructions",
        Control(
            "Use the new instructions",
            "The asking strip, and … → Thread details → Instructions",
        ),
    ),
    (
        "fiote.RetryAssignment",
        Control("Retry", "Settings → Fiotes → a Fiote → What it is doing"),
    ),
    (
        "fiote.AgentConfigure",
        Control(
            "Save agent",
            "Settings → Providers → an agent program's account → Advanced",
        ),
    ),
    (
        "fiote.AgentOptions",
        Control(
            "Reset choices to agent defaults",
            "Settings → Providers → an agent program's account; also sent by itself when that page opens",
        ),
    ),
    (
        "fiote.AgentSetOption",
        Named(
            "each option the agent program offers (a dropdown, “Agent default” when unset)",
            "Settings → Providers → an agent program's account → Advanced",
        ),
    ),
    (
        "fiote.SessionOptions",
        Control(
            "Load conversation choices · no tokens",
            "… → Thread details, for an agent program's session",
        ),
    ),
    (
        "fiote.SessionDirectories",
        Control(
            "Save session directories",
            "… → Thread details, for an agent program's session",
        ),
    ),
    (
        "fiote.SessionSetOption",
        Named(
            "each option the agent program's session offers",
            "… → Thread details, for an agent program's session",
        ),
    ),
    (
        "fiote.AgentDiscover",
        Control(
            "Discover agent",
            "Settings → Providers → Add → More ways → Another agent program",
        ),
    ),
    (
        "fiote.AgentCheck",
        Control(
            "Check agent",
            "Settings → Providers → an agent program's account, its sign-in part",
        ),
    ),
    (
        "fiote.AgentCancelLogin",
        Control(
            "Cancel agent login",
            "Settings → Providers → an agent program's account, its sign-in part",
        ),
    ),
    (
        "fiote.AgentAuthenticate",
        Named(
            "each sign-in method the agent program offers",
            "Settings → Providers → an agent program's account, its sign-in part",
        ),
    ),
    (
        "fiote.AgentQuestionAnswer",
        Control("Decline", "The asking strip, a Fiote's private question"),
    ),
    (
        "fiote.AgentPermission",
        Control(
            "Dismiss permission request",
            "The asking strip, an agent's permission (with each option it offers)",
        ),
    ),
    (
        "fiote.OpenTools",
        Control(
            "Open a connection for another app",
            "… → Thread details → Outside access, while it is closed",
        ),
    ),
    (
        "fiote.CloseTools",
        Control(
            "Close the connection",
            "… → Thread details → Outside access, while it is open, and Revoke in Settings → Permissions",
        ),
    ),
    (
        "fiote.Prepare",
        Nothing(
            "Prepare conversation is gone (ledger): a Fiote is prepared with its first message, and a Record never becomes one.",
        ),
    ),
    (
        "fiote.Reauthenticate",
        Control("Sign in again", "Providers → saved ChatGPT account"),
    ),
    (
        "fiote.AccountName",
        Control("Save account name", "Providers → local account name"),
    ),
    (
        "fiote.ManualModel",
        Control("Add model ID", "Providers → Models"),
    ),
    (
        "fiote.RefreshModels",
        Control("Refresh models", "The model picker"),
    ),
    (
        "fiote.ThreadProject",
        Control("Choose project folder", "Thread details → Folders"),
    ),
    (
        "fiote.BrowserStart",
        Control(
            "Continue with ChatGPT",
            "Settings → Providers → Add → Connect a provider, and Sign in again",
        ),
    ),
    (
        "fiote.BrowserPoll",
        Run(
            "Continue with ChatGPT",
            "every 3 s while “Finish in your browser” shows: it notices completion by itself",
        ),
    ),
    (
        "fiote.BrowserCancel",
        Control(
            "Cancel",
            "Connect a provider while “Finish in your browser” shows",
        ),
    ),
    (
        "fiote.Inspect",
        Nothing(
            "The Castle's status watch asks for the whole Fiote while a Settings page is open.",
        ),
    ),
    (
        "fiote.InspectDashboard",
        Nothing("The Castle's status watch asks for it beside a conversation or New thread."),
    ),
    (
        "fiote.InspectToolHistory",
        Nothing(
            "A message's plan, steps and tool output open from the message itself; only the Geist asks for a saved tool history.",
        ),
    ),
    (
        "fiote.Configure",
        Control("Save changes", "Settings → Fiotes → a Fiote"),
    ),
    (
        "fiote.Stop",
        Control(
            "Stop",
            "Settings → Fiotes → a Fiote → What it is doing, a working row",
        ),
    ),
    (
        "fiote.StopChild",
        Control(
            "Stop",
            "Settings → Fiotes → a Fiote → What it is doing, a delegated row",
        ),
    ),
    (
        "fiote.StopFiote",
        Control(
            "Stop all",
            "Stop beside the activity line, one Fiote or all of them",
        ),
    ),
    (
        "fiote.AskAgain",
        Control("Ask again", "A failed reply, under the last message"),
    ),
    (
        "fiote.Accounts",
        Control("Providers", "Settings → Providers; New thread asks too"),
    ),
    (
        "fiote.UseAccount",
        Control(
            "Use it",
            "Settings → Providers; Use for … from now on in New thread; Save changes on a Fiote",
        ),
    ),
    (
        "fiote.Connect",
        Control(
            "Connect endpoint",
            "Settings → Providers → Add → Connect a provider: a service that takes a key, or More ways → Custom endpoint",
        ),
    ),
    (
        "fiote.AccountModel",
        Control(
            "Use for new Fiotes",
            "Settings → Providers → an account → Models (Favorite, Type an identifier too)",
        ),
    ),
    (
        "fiote.StopAll",
        Control(
            "Stop everything",
            "Settings → Advanced, and /stop-all in the composer",
        ),
    ),
    (
        "fiote.ThreadList",
        Run(
            "Search",
            "the sidebar's run keeps its rows current; Search and the filters change its query",
        ),
    ),
    (
        "fiote.ThreadMark",
        Control("Pin", "… in the header; opening a row marks it read"),
    ),
    ("fiote.NewThread", Control("Send", "New thread")),
    (
        "fiote.Recipients",
        Control(
            "When mentioned",
            "To above the message → each Fiote or person",
        ),
    ),
    (
        "fiote.ThreadChoose",
        Control(
            "Use Fiote's settings again",
            "… → Thread details → Who answers (model, thinking, speed and Chat only)",
        ),
    ),
    (
        "fiote.Writing",
        Run(
            "Message",
            "typing in a thread's message field; Show others when I'm writing turns it off",
        ),
    ),
    (
        "fiote.Picture",
        Control(
            "Change picture",
            "Settings → Fiotes → a Fiote → Who it is → Picture; Remove picture clears it",
        ),
    ),
    // Connection requests (`fiote::connection::Request`), sent inside `fiote.Connections`.
    (
        "connections.inspect",
        Control(
            "Check",
            "Settings → Providers → an account: read before Check, Send a test message, Log out and Remove",
        ),
    ),
    (
        "connections.discover",
        Control(
            "Look again",
            "Settings → Advanced → Agent programs, and Add → More ways (Update it refreshes the registry)",
        ),
    ),
    (
        "connections.deselect",
        Control(
            "Remove",
            "Settings → Providers → an account, when a Fiote uses it",
        ),
    ),
    (
        "connections.save",
        Control(
            "Use an outside app",
            "Settings → Providers → Add → More ways",
        ),
    ),
    (
        "connections.remove",
        Control("Remove", "Settings → Providers → an account"),
    ),
    (
        "connections.select",
        Control(
            "Use an outside app",
            "Settings → Providers → Add → More ways, after saving the connection",
        ),
    ),
    (
        "connections.replace-key",
        Control(
            "Replace key",
            "Settings → Providers → an account that takes an API key",
        ),
    ),
    (
        "connections.check",
        Control("Check", "Settings → Providers → an account"),
    ),
    (
        "connections.test",
        Control("Send a test message", "Settings → Providers → an account"),
    ),
    (
        "connections.logout",
        Control("Log out", "Settings → Providers → an account"),
    ),
    // Speech operations (`fiote::speech::Request`).
    (
        "speech.ConfigureWake",
        Control(
            "Clear wake reference",
            "Settings → Voice → Hey Fiote (Save wake examples and Import wake reference set it)",
        ),
    ),
    (
        "speech.WokenSegment",
        Run(
            "Voice conversation",
            "each segment heard after “Hey Fiote” while it listens",
        ),
    ),
    (
        "speech.Voice",
        Control(
            "English voice",
            "Settings → Voice → Spoken replies, its download row",
        ),
    ),
    (
        "speech.StartListening",
        Control("Voice conversation", "+ in a thread's composer"),
    ),
    (
        "speech.StopListening",
        Control("Stop listening", "The listening line above the composer"),
    ),
    (
        "speech.PauseListening",
        Run(
            "Voice conversation",
            "while a spoken reply plays, so Fiote does not hear itself",
        ),
    ),
    (
        "speech.ResumeListening",
        Run("Voice conversation", "when the spoken reply ends"),
    ),
    (
        "speech.ListeningSegment",
        Run("Voice conversation", "each segment it hears"),
    ),
    (
        "speech.SelectMode",
        Control(
            "Dictation runs",
            "Settings → Voice → Dictation: On this computer or A saved endpoint",
        ),
    ),
    (
        "speech.SelectLocal",
        Control(
            "Speech model",
            "Settings → Voice → Dictation, on this computer: Phonon-2, Moonshine Tiny or Small",
        ),
    ),
    (
        "speech.InstallLocal",
        Control(
            "Speech model",
            "Settings → Voice → Dictation, on this computer: Download or Import on its download row",
        ),
    ),
    (
        "speech.StartLocal",
        Control("Stop and transcribe", "Dictation, on this computer"),
    ),
    (
        "speech.InstallDecision",
        Control(
            "Decision model",
            "Settings → Threads → When I choose Automatic → A local model decides, its download row",
        ),
    ),
    (
        "speech.SelectDecision",
        Control(
            "Local model",
            "Settings → Threads → When I choose Automatic → A local model decides",
        ),
    ),
    (
        "speech.Decide",
        Run(
            "Send assistant request",
            "when a local model decides who answers",
        ),
    ),
    (
        "speech.ConfigureEndpoint",
        Control(
            "Save endpoint",
            "Settings → Voice → Dictation, with a saved endpoint",
        ),
    ),
    (
        "speech.Inspect",
        Control(
            "Check wake reference",
            "Settings → Voice → Hey Fiote (opening Voice or Threads asks too, quietly)",
        ),
    ),
    (
        "speech.StartEndpoint",
        Control("Stop and transcribe", "Dictation, with a saved endpoint"),
    ),
    (
        "speech.Poll",
        Run("Dictate", "while a transcription or a model download runs"),
    ),
    (
        "speech.Cancel",
        Control("Cancel", "Dictation, and a download row while it works"),
    ),
    // Voice operations (`fiote::speech::voice::Request`), sent inside `speech.Voice`.
    (
        "voice.Inspect",
        Control(
            "English voice",
            "Settings → Voice → Spoken replies: Check on its download row",
        ),
    ),
    (
        "voice.Install",
        Control(
            "English voice",
            "Settings → Voice → Spoken replies: Download on its download row",
        ),
    ),
    (
        "voice.Speak",
        Run(
            "Read replies aloud",
            "each completed reply while the switch is on",
        ),
    ),
    (
        "voice.Poll",
        Run(
            "Read replies aloud",
            "while a reply is spoken or the voice downloads",
        ),
    ),
    (
        "voice.Cancel",
        Control(
            "Mute spoken replies",
            "Settings → Voice → Spoken replies; it stops the reply being spoken",
        ),
    ),
];

/// The repository's `crates` folder.
fn crates() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/fiote sits in crates")
}

/// Every `.rs` file under `dir`, read and joined.
fn source(dir: &Path, out: &mut String) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            source(&path, out);
        } else if path.extension().is_some_and(|x| x == "rs") {
            out.push_str(
                &fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())),
            );
            out.push('\n');
        }
    }
}

/// The source of the controls: the Fiote Castle, Boards' conversation and composer, and the
/// media components' dictation.
fn controls() -> String {
    let mut all = String::new();
    for dir in ["fiote-castle/src", "boards/src", "media-components/src"] {
        source(&crates().join(dir), &mut all);
    }
    all
}

/// Every request `arguments()` names, as `family.Key`.
fn requests() -> BTreeSet<String> {
    let all = fiote::communication::requests::arguments();
    let families = all
        .as_object()
        .expect("the requests are an object of families");
    let mut out = BTreeSet::new();
    for (family, keys) in families {
        let keys = keys
            .as_object()
            .unwrap_or_else(|| panic!("family {family} is an object of requests"));
        out.extend(keys.keys().map(|key| format!("{family}.{key}")));
    }
    out
}

#[test]
fn every_request_has_exactly_one_home() {
    let known = requests();
    for family in ["fiote", "connections", "speech", "voice"] {
        assert!(
            known.iter().any(|k| k.starts_with(&format!("{family}."))),
            "the requests have no family {family}"
        );
    }
    let mut listed = BTreeSet::new();
    let mut twice = Vec::new();
    for (key, _) in LEDGER {
        if !listed.insert((*key).to_owned()) {
            twice.push(*key);
        }
    }
    let homeless: Vec<&String> = known.difference(&listed).collect();
    let gone: Vec<&String> = listed.difference(&known).collect();
    assert!(
        homeless.is_empty() && gone.is_empty() && twice.is_empty(),
        "every Fiote, connection, speech and voice request needs one line in LEDGER \
         (Fiote.md, Where everything goes):\n  without a home: {homeless:?}\n  \
         no longer a request: {gone:?}\n  listed twice: {twice:?}"
    );
}

#[test]
fn every_home_is_in_the_castle() {
    let ui = controls();
    let castle = {
        let mut s = String::new();
        source(&crates().join("fiote-castle/src"), &mut s);
        s
    };
    let mut missing = Vec::new();
    for (key, home) in LEDGER {
        let (what, found) = match home {
            Control(label, page) | Run(label, page) => (
                format!("“{label}” ({page})"),
                ui.contains(&format!("\"{label}\"")),
            ),
            Named(what, page) => {
                let request = key.rsplit('.').next().unwrap_or(key);
                (
                    format!("{what} ({page}): the request “{request}” in the Castle"),
                    castle.contains(&format!("\"{request}\"")),
                )
            }
            Nothing(reason) => (format!("a reason ({reason})"), !reason.trim().is_empty()),
        };
        if !found {
            missing.push(format!("{key}: {what}"));
        }
    }
    assert!(
        missing.is_empty(),
        "{} homes are not in the Fiote Castle, Boards or the media components' source:\n  {}",
        missing.len(),
        missing.join("\n  ")
    );
}
