use super::{Capability, Description, Desktop, WHILE_LOCKED};
use crate::commands;
use engine::actions::Action;
use lince_content::world::World;
use lince_workspace::keys::{self, Bindings, CommandDef, ModKey, Scope};
use nucleus::command::Command;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, atomic::Ordering};

const PREFIX: &str = "park.";

#[cfg(target_os = "linux")]
mod import;
#[cfg(target_os = "linux")]
pub use import::park_commands;

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Run {
    Local(Command),
    Saved { karma: String },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    run: Run,
    #[serde(default)]
    shortcut: Option<String>,
    #[serde(default)]
    repeat: bool,
    #[serde(default)]
    clipboard: bool,
}

impl Entry {
    fn definition(&self, key: &str) -> Result<CommandDef, String> {
        if key.len() > 96 || key.contains('.') || !nucleus::valid_slug(key) {
            return Err(
                "Use a short command ID with lowercase letters, digits and hyphens.".into(),
            );
        }
        if self.name.trim().is_empty()
            || self.name.len() > 256
            || self.name.contains(char::is_control)
        {
            return Err("Choose a name of up to 256 bytes without control characters.".into());
        }
        match &self.run {
            Run::Local(command) => {
                command.validate()?;
                if matches!(command, Command::Shell { script } if script.len() > 65536) {
                    return Err("Use a shell script of up to 64 KiB or run a script file.".into());
                }
            }
            Run::Saved { karma } => {
                if karma.trim_start_matches('@').trim().is_empty()
                    || karma.len() > 256
                    || karma.contains(char::is_whitespace)
                    || karma.contains(char::is_control)
                {
                    return Err("Choose a saved Karma Command by ID or @slug.".into());
                }
                if self.clipboard {
                    return Err("Only a local program can request Park clipboard access.".into());
                }
            }
        }
        let default = self
            .shortcut
            .as_deref()
            .map(keys::parse)
            .transpose()?
            .flatten();
        if let Some(chord) = &default {
            keys::check(chord, Scope::Park, false, ModKey::Super)?;
        }
        Ok(CommandDef {
            id: Arc::from(format!("{PREFIX}{key}")),
            name: Arc::from(self.name.as_str()),
            scope: Scope::Park,
            default,
            mouse: false,
        })
    }

    fn program(&self, command: &Command) -> Description {
        let (program, arguments) = match command {
            Command::Process { program, arguments } => (program.clone(), arguments.clone()),
            Command::Shell { script } => ("sh".into(), vec!["-c".into(), script.clone()]),
        };
        Description {
            program,
            arguments,
            directory: None,
            capabilities: if self.clipboard {
                vec![Capability::Clipboard]
            } else {
                Vec::new()
            },
        }
    }
}

#[derive(Default)]
pub(crate) struct Registry(BTreeMap<String, Entry>);

impl Registry {
    fn parse(doc: &Map<String, Value>) -> Result<Self, String> {
        let Some(value) = doc.get("commands") else {
            return Ok(Self::default());
        };
        let entries = value
            .as_object()
            .ok_or("Park commands must be a map of named commands.")?;
        if entries.len() > 512 {
            return Err("Use at most 512 Park commands.".into());
        }
        let mut commands = BTreeMap::new();
        for (key, value) in entries {
            let entry =
                Entry::deserialize(value).map_err(|e| format!("Park command {key}: {e}"))?;
            commands.insert(key.clone(), entry);
        }
        Ok(Self(commands))
    }

    fn table(&self) -> Result<Vec<CommandDef>, String> {
        let mut table = commands::table();
        for (key, entry) in &self.0 {
            table.push(
                entry
                    .definition(key)
                    .map_err(|e| format!("Park command {key}: {e}"))?,
            );
        }
        Ok(table)
    }

    fn checked(doc: &Map<String, Value>, data: &Path) -> Result<(Self, Vec<CommandDef>), String> {
        let registry = Self::parse(doc)?;
        let mut table = registry.table()?;
        if !registry.0.is_empty() {
            let bindings = commands::read(&table, &commands::bindings_path(data))?;
            for ids in bindings.conflicts(&table) {
                if ids.iter().any(|id| custom(id)) {
                    for cmd in &mut table {
                        if cmd.id.starts_with("record.")
                            && ids.contains(&cmd.id)
                            && !bindings.set.contains_key(&cmd.id)
                        {
                            cmd.default = None;
                        }
                    }
                }
            }
            check_shortcuts(&table, &bindings)?;
        }
        Ok((registry, table))
    }

    pub(crate) fn load(data: &Path) -> (Self, Vec<CommandDef>, Option<String>) {
        match super::document(data).and_then(|doc| Self::checked(&doc, data)) {
            Ok((registry, table)) => (registry, table, None),
            Err(why) => (Self::default(), commands::table(), Some(why)),
        }
    }

    pub(crate) fn repeats(&self, id: &str) -> bool {
        id.strip_prefix(PREFIX)
            .and_then(|key| self.0.get(key))
            .is_some_and(|e| e.repeat)
    }
}

pub(crate) fn custom(id: &str) -> bool {
    id.starts_with(PREFIX)
}

fn check_shortcuts(table: &[CommandDef], bindings: &Bindings) -> Result<(), String> {
    for cmd in table.iter().filter(|c| custom(&c.id)) {
        if let Some(chord) = bindings.of(cmd) {
            keys::check(&chord, cmd.scope, false, bindings.mod_key)
                .map_err(|e| format!("{}: {e}", cmd.id))?;
        }
    }
    for ids in bindings.conflicts(table) {
        if ids.iter().any(|id| custom(id)) {
            let names = ids
                .iter()
                .map(AsRef::as_ref)
                .collect::<Vec<&str>>()
                .join(", ");
            return Err(format!(
                "These commands share a shortcut: {names}. Choose different keys."
            ));
        }
    }
    Ok(())
}

pub(crate) struct Session {
    pub(crate) registry: Registry,
    pub(crate) backend: crate::scene_doc::network::Backend,
}

pub(crate) fn run(w: &mut World, key: &str) {
    let Some(session) = w.ext::<Session>() else {
        return;
    };
    let Some(entry) = session.registry.0.get(key) else {
        return;
    };
    let Some(desktop) = w.ext::<Desktop>() else {
        return;
    };
    if desktop.locked.load(Ordering::Acquire) {
        w.notices.push(WHILE_LOCKED.into());
        return;
    }
    match &entry.run {
        Run::Local(command) => super::start(
            w,
            &desktop,
            &format!("{PREFIX}{key}"),
            entry.program(command),
        ),
        Run::Saved { karma } => {
            let (Some(runtime), Some(engine)) =
                (session.backend.runtime(), session.backend.engine())
            else {
                w.notices.push("Waiting for the Cell to open.".into());
                return;
            };
            let action = invocation(karma);
            let name = entry.name.clone();
            let poster = w.poster();
            let locked = desktop.locked.clone();
            runtime.spawn(async move {
                if locked.load(Ordering::Acquire) {
                    return;
                }
                if let Err(error) = engine.act(action, None).await {
                    let message = format!("{name}: {error}");
                    poster.post(move |w: &mut World| w.notices.push(message.into()));
                }
            });
        }
    }
}

fn invocation(karma: &str) -> Action {
    Action::RunKarmaCommand {
        command: karma.to_owned(),
        request_id: nucleus::new_uid("command-run"),
        numeric: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn example() -> Map<String, Value> {
        json!({"commands":{
            "fetch": {"name":"Fetch link","shortcut":"Mod+Alt+Y","clipboard":true,
                "run":{"kind":"shell","script":"printf '%s' \"$HOME\""}},
            "next": {"name":"Next","shortcut":"Mod+Z","repeat":true,
                "run":{"kind":"process","program":"printf","arguments":["%s","$HOME $(pwd)"]}},
            "refresh": {"name":"Refresh","run":{"karma":"@refresh"}}
        }})
        .as_object()
        .unwrap()
        .clone()
    }

    #[test]
    fn named_commands_follow_park_shortcuts_and_operation() {
        let dir = tempfile::tempdir().unwrap();
        let (registry, table) = Registry::checked(&example(), dir.path()).unwrap();
        assert!(
            table
                .iter()
                .any(|cmd| &*cmd.id == "record.undo" && cmd.default.is_none())
        );
        assert!(
            table
                .iter()
                .any(|cmd| &*cmd.id == "park.next" && cmd.default.is_some())
        );
        let first = commands::table().len();
        let bindings = Bindings::default();
        let fetch = commands::program_command(first, "park.fetch", Scope::Park, true).unwrap();
        assert_eq!(table[first].id.as_ref(), "park.fetch");
        assert!(commands::global(&table, true).contains(&fetch));
        assert!(!commands::global(&table, false).contains(&fetch));
        assert!(commands::stage_bindings(&table, &bindings, true).contains(&(12, 0x79, fetch)));
        assert!(
            !commands::stage_bindings(&table, &bindings, false)
                .iter()
                .any(|r| r.2 == fetch)
        );
        let repeats = commands::repeating(&table, true, &registry);
        assert!(!repeats.contains(&fetch));
        assert!(repeats.contains(&(fetch + 1)));
        let rows = commands::rows(&table, &bindings, &(None, None), true);
        assert_eq!(&*rows[first].path, "/park/fetch");
        assert_eq!(&*rows[first].label, "Fetch link");
        assert!(rows[first].unavailable.is_none());
        assert_eq!(&*rows[first + 2].binding, "Unbound");
        assert!(
            commands::rows(&table, &bindings, &(None, None), false)[first]
                .unavailable
                .is_some()
        );
    }

    #[test]
    fn overrides_survive_reordering_and_removal_keeps_other_shortcuts() {
        let dir = tempfile::tempdir().unwrap();
        let mut doc = example();
        let (_, table) = Registry::checked(&doc, dir.path()).unwrap();
        let mut bindings = Bindings::default();
        bindings
            .set
            .insert("park.fetch".into(), keys::parse("Mod+Ctrl+B").unwrap());
        bindings
            .set
            .insert("launch.startup".into(), keys::parse("Mod+Shift+M").unwrap());
        let path = commands::bindings_path(dir.path());
        commands::write(&table, &path, &bindings).unwrap();
        doc["commands"]["abc"] = json!({"name":"First","run":{"karma":"@first"}});
        let (_, reordered) = Registry::checked(&doc, dir.path()).unwrap();
        assert_eq!(commands::read(&reordered, &path).unwrap(), bindings);
        doc["commands"].as_object_mut().unwrap().remove("fetch");
        let (_, remaining) = Registry::checked(&doc, dir.path()).unwrap();
        bindings.set.remove("park.fetch");
        assert_eq!(commands::read(&remaining, &path).unwrap(), bindings);
    }

    #[test]
    fn refuses_ambiguous_chords_unsafe_names_and_privilege_requests() {
        let dir = tempfile::tempdir().unwrap();
        for (field, value) in [
            ("shortcut", json!("Mod+Q")),
            ("shortcut", json!("Super+Z")),
            ("shortcut", json!("Ctrl+Alt+F1")),
            ("shortcut", json!("B")),
            ("shortcut", json!("NotAKey")),
            ("allow_when_locked", json!(true)),
            ("run", json!({"karma":"@refresh"})),
            ("run", json!({"kind":"shell","script":" "})),
            (
                "run",
                json!({"kind":"process","program":"a\0b","arguments":[]}),
            ),
            (
                "run",
                json!({"kind":"shell","script":"true","karma":"@refresh"}),
            ),
        ] {
            let mut doc = example();
            doc["commands"]["fetch"][field] = value;
            assert!(
                Registry::checked(&doc, dir.path()).is_err(),
                "{field}: {doc:?}"
            );
        }
        for invalid in ["", "a/b", "launch.startup", "-a", "a b"] {
            let mut doc = example();
            doc["commands"][invalid] = json!({"name":"Unsafe","run":{"karma":"@x"}});
            assert!(Registry::checked(&doc, dir.path()).is_err());
        }
    }

    #[test]
    fn process_arguments_stay_literal_and_clipboard_access_is_explicit() {
        let registry = Registry::parse(&example()).unwrap();
        let program = |key: &str| {
            let entry = &registry.0[key];
            let Run::Local(command) = &entry.run else {
                panic!()
            };
            entry.program(command)
        };
        let next = program("next");
        assert_eq!(next.program, "printf");
        assert_eq!(next.arguments, ["%s", "$HOME $(pwd)"]);
        assert!(!super::super::clipboard_access("park.next", &next));
        let fetch = program("fetch");
        assert_eq!(fetch.program, "sh");
        assert_eq!(fetch.arguments, ["-c", "printf '%s' \"$HOME\""]);
        assert!(super::super::clipboard_access("park.fetch", &fetch));
    }

    #[test]
    fn missing_and_locked_sessions_cannot_run_commands() {
        let fonts = lince_stage::text::font::ui_font_db().unwrap();
        let (mut content, _block) = lince_content::harness::headless_content(fonts).unwrap();
        let w = &mut content.w;
        super::super::install(w, Default::default(), None, None, None, false);
        run(w, "fetch");
        assert!(w.notices.is_empty());
        w.set_ext(std::rc::Rc::new(Session {
            registry: Registry::parse(&example()).unwrap(),
            backend: Default::default(),
        }));
        let flag = super::super::lock_flag(w).unwrap();
        flag.store(true, Ordering::Release);
        run(w, "fetch");
        run(w, "refresh");
        assert_eq!(w.notices.len(), 2);
        assert!(w.notices.iter().all(|notice| &**notice == WHILE_LOCKED));
        flag.store(false, Ordering::Release);
        run(w, "refresh");
        assert_eq!(
            &**w.notices.last().unwrap(),
            "Waiting for the Cell to open."
        );
    }
}
