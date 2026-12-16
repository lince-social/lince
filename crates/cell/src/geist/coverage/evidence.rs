//! Compiled only in the acceptance CI debug build. Never serialize a Call,
//! target, grant, reply, failure text, time or any other subject information.
//! Count each static key, boundary and result at most once per process.
use super::*;
use std::{fs, io::Write, path::Path, sync::Mutex};

struct Log {
    file: fs::File,
    seen: BTreeSet<(String,&'static str,bool)>,
}

fn open() -> Option<Mutex<Log>> {
    let name = std::env::var("LINCE_GEIST_OWNER_RECEIPTS").ok()?;
    if (name != "headless" && !name.starts_with("test-")) || name.len() > 120
        || !name.bytes().all(|v| v.is_ascii_alphanumeric() || matches!(v, b'-' | b'_')) {
        return None;
    }
    let token = Path::new(env!("RUNNER_TEMP")).join("geist-audit-key");
    if !fs::symlink_metadata(&token).ok()?.file_type().is_file()
        || fs::metadata(&token).ok()?.len() != 32 { return None; }
    let key = fs::read(token).ok()?;
    if nucleus::fact::sha256_hex(&key) != env!("LINCE_GEIST_AUDIT_DIGEST") { return None; }
    let root = Path::new(env!("GITHUB_WORKSPACE")).join("target/geist-actions");
    if !root.is_absolute() || root.canonicalize().ok()? != root { return None; }
    let output = root.join(format!("owner-receipts-{name}-{}.jsonl", std::process::id()));
    let file = fs::OpenOptions::new().write(true).create_new(true).open(output).ok()?;
    Some(Mutex::new(Log {file,seen:BTreeSet::new()}))
}

type Keys = Fields<Fields<String>>;
fn operations() -> &'static Keys {
    static TABLE: OnceLock<Keys> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut keys = Keys::new();
        // Only directly callable names. A parent command returning Ok does
        // not establish that a particular nested operation was performed.
        for family in ["engine","protein","selection","desktop-reads","workspace",
            "presentation","document","component","controls","bench","media",
            "shortcuts","services","design","laboratory-members","organ","castle",
            "placement","mesh","transfer-simulation","imported","desk","files","display",
            "desktop-preferences","desktop-opening","desktop-mode","desktop-session",
            "board-arrangement","topology","area-drawing",
            "insight","insight-control","insight-panel","insight-update","fiote-voice",
            "space-configuration","space-map","space-navigation","space-view",
            "simulation-native","simulation-command",
            "studio","controller","controller-file","controller-service",
            "media-request","speech","video","call","call-start",
            "simulation","simulation-edits","simulation-reads"].into_iter()
            .chain(sync_panel::families().iter().copied())
        {
            let owner = client(family).expect("Known source family");
            for member in inventory()[family]["fields"].as_object().expect("Source operations").keys() {
                let Some(address) = route::address(family,member) else { continue };
                let key = route::key(owner,family,member).expect("Static operation key");
                let scope = if family=="desktop-reads" || matches!((family,member.as_str()),
                    ("topology","read")|("insight-panel","park-waits"|"checks-disabled")) {
                    "desktop-read"
                } else {owner};
                assert!(keys.entry(scope.to_owned()).or_default().insert(address,key).is_none(),
                    "Resolve ambiguous owner address in {family}");
            }
        }
        // Other reply variants share the events cursor. A read of events
        // cannot attest to any one of those frame types, but notifications
        // has a separate operator-only read.
        let key = route::key("services","replies","notifications").expect("Operator notifications key");
        assert!(keys.entry("services".into()).or_default().insert("notifications".into(),key).is_none());
        keys
    })
}

pub(in crate::geist) fn observe(actor: Option<&str>, phase: &'static str, call: &Call, ok: bool) {
    if actor.is_some() || engine::operation_origin::current_fiote().is_some()
        || !matches!(call.owner.as_str(), "engine" | "protein" | "desktop" | "laboratory" | "services" | "design")
        || call.version != 1 { return; }
    static WRITER: OnceLock<Option<Mutex<Log>>> = OnceLock::new();
    let Some(writer) = WRITER.get_or_init(open) else {return};
    let scope = if call.owner == "desktop" && phase == "read" { "desktop-read" } else { &call.owner };
    let Some(key) = operations().get(scope).and_then(|m|m.get(&call.member)) else { return };
    let mut log = writer.lock().unwrap_or_else(|e|e.into_inner());
    if !log.seen.insert((key.clone(),phase,ok)) { return; }
    let row = json!({"key":key,"boundary":phase,"returned_ok":ok});
    writeln!(log.file,"{row}").expect("Record the isolated owner result");
}
