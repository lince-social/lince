use super::{Action, Command, Entry, Map, Registry, Run, Value};
use crate::desktop;
use serde::Deserialize;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read};
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    commands: BTreeMap<String, Value>,
    #[serde(default)]
    external: Map<String, Value>,
    terminal: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Save {
    slug: String,
    #[serde(default)]
    unlimited: bool,
}

struct NewCommand {
    save: Save,
    head: String,
    configuration: Command,
}

fn section<'a>(
    doc: &'a mut Map<String, Value>,
    key: &str,
) -> Result<&'a mut Map<String, Value>, String> {
    doc.entry(key)
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| format!("{key} must be a JSON object"))
}

fn prepare(
    data: &Path,
    doc: &mut Map<String, Value>,
    patch: Patch,
) -> Result<Vec<NewCommand>, String> {
    let mut saves = Vec::new();
    let mut slugs = BTreeSet::new();
    let commands = section(doc, "commands")?;
    for (key, mut value) in patch.commands {
        if let Some(save) = value.as_object_mut().and_then(|v| v.remove("save_as")) {
            let save = Save::deserialize(save).map_err(|e| format!("{key}: {e}"))?;
            if save.slug.len() > 255
                || !nucleus::valid_slug(&save.slug)
                || !slugs.insert(save.slug.clone())
            {
                return Err(format!("Choose a distinct Karma slug for {key}."));
            }
            let entry = Entry::deserialize(&value).map_err(|e| format!("{key}: {e}"))?;
            let Run::Local(configuration) = entry.run else {
                return Err(format!("{key} already refers to a saved Karma Command."));
            };
            configuration.validate()?;
            value["run"] = json!({"karma":format!("@{}", save.slug)});
            saves.push(NewCommand {
                save,
                head: entry.name,
                configuration,
            });
        }
        if commands.get(&key).is_some_and(|old| old != &value) {
            return Err(format!(
                "Park command {key} already has a different definition."
            ));
        }
        commands.insert(key, value);
    }
    if !patch.external.is_empty() {
        section(doc, "external")?.extend(patch.external);
    }
    if let Some(terminal) = patch.terminal {
        doc.insert("terminal".into(), terminal);
    }
    let bytes = serde_json::to_vec_pretty(doc).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > desktop::MAX_BYTES {
        return Err("park.json exceeds 1 MiB.".into());
    }
    desktop::Settings::parse(&bytes)?;
    Registry::checked(doc, data)?;
    Ok(saves)
}

async fn save_commands(engine: &engine::Engine, saves: Vec<NewCommand>) -> Result<(), String> {
    let pool = &engine.store.pool;
    let host = store::cells::local(pool)
        .await
        .map_err(|e| e.to_string())?
        .map(|cell| cell.uid);
    let mut create = Vec::new();
    for command in saves {
        let slug = &command.save.slug;
        let Some(uid) = store::records::resolve_uid(pool, slug)
            .await
            .map_err(|e| e.to_string())?
        else {
            create.push(command);
            continue;
        };
        let record = store::records::get(pool, &uid)
            .await
            .map_err(|e| e.to_string())?;
        let existing = store::records::get_extension(pool, &uid, "lince.command")
            .await
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        if record.is_none_or(|r| {
            r.kind != "signal" || r.slug.as_ref() != Some(slug) || r.head != command.head
        }) || existing["configuration"] != json!(command.configuration)
            || existing["host"] != json!(host)
            || existing["unlimited"] != command.save.unlimited
        {
            return Err(format!(
                "A different Record already uses @{slug}. Nothing will replace it."
            ));
        }
    }
    for command in create {
        engine
            .act(
                Action::SaveKarmaCommand {
                    target: None,
                    expected_revision: None,
                    slug: command.save.slug,
                    head: command.head,
                    configuration: command.configuration,
                    host: host.clone(),
                    unlimited: command.save.unlimited,
                },
                None,
            )
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn apply(data: &Path, patch: Patch, install: bool) -> io::Result<()> {
    let before = desktop::document(data).map_err(io::Error::other)?;
    let mut after = before.clone();
    let saves = prepare(data, &mut after, patch).map_err(io::Error::other)?;
    if !install {
        println!("Park command definitions and shortcuts are valid.");
        return Ok(());
    }
    if !saves.is_empty() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_stack_size(32 << 20)
            .build()?;
        runtime.block_on(async {
            let cell = cell::Cell::open_command(cell::CellOptions {
                data_dir: Some(data.to_owned()),
                ..Default::default()
            })
            .await?;
            let saved = save_commands(cell.engine(), saves).await;
            cell.shutdown().await;
            saved.map_err(io::Error::other)
        })?;
    }
    desktop::try_update(data, |current| {
        if *current != before {
            return Err(
                "park.json changed during the import. Retry to merge the latest settings.".into(),
            );
        }
        Registry::checked(&after, data)?;
        *current = after;
        Ok(())
    })
    .map_err(io::Error::other)?;
    println!(
        "Saved Park commands in {}. Restart Park to use them.",
        data.display()
    );
    Ok(())
}

pub fn park_commands(args: &[String]) -> io::Result<()> {
    const USAGE: &str = "lince park-commands check|install [--directory PATH] < commands.json";
    if matches!(args, [arg] if arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let (mode, data) = match args {
        [mode] => (
            mode,
            utils::config::lince_data_dir()
                .ok_or_else(|| io::Error::other("No Lince data directory"))?,
        ),
        [mode, flag, path] if flag == "--directory" && !path.is_empty() => (mode, path.into()),
        _ => return Err(io::Error::other(USAGE)),
    };
    if !matches!(mode.as_str(), "check" | "install") {
        return Err(io::Error::other(USAGE));
    }
    let mut input = Vec::new();
    io::stdin()
        .lock()
        .take(desktop::MAX_BYTES + 1)
        .read_to_end(&mut input)?;
    if input.len() as u64 > desktop::MAX_BYTES {
        return Err(io::Error::other("The Park command import exceeds 1 MiB."));
    }
    apply(&data, serde_json::from_slice(&input)?, mode == "install")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch() -> Patch {
        Patch::deserialize(json!({
            "terminal":{"program":"foot"},
            "external":{"volume-up":{"command":{"program":"wpctl","arguments":["set-volume","@DEFAULT_AUDIO_SINK@","5%+"]},"allow_when_locked":true}},
            "commands":{
                "test":{"name":"Test","shortcut":"Mod+Alt+Y","run":{"kind":"process","program":"printf","arguments":["one","two"]}},
                "report":{"name":"Report","shortcut":"Ctrl+Alt+P","run":{"kind":"shell","script":"printf 'report'"},"save_as":{"slug":"park.report"}}
            }
        })).unwrap()
    }

    #[test]
    fn checking_is_read_only_and_installing_preserves_unrelated_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(desktop::FILE);
        let original = r#"{"keyboard":{"layout":"br"},"launcher":{"program":"fuzzel"},"external":{"volume-down":{"command":{"program":"decrease"}}}}"#;
        std::fs::write(&path, original).unwrap();
        apply(dir.path(), patch(), false).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert!(!dir.path().join("lince.db").exists());
        let mut local = patch();
        local.commands.remove("report");
        apply(dir.path(), local, true).unwrap();
        let installed = desktop::document(dir.path()).unwrap();
        assert_eq!(installed["keyboard"]["layout"], "br");
        assert_eq!(installed["launcher"]["program"], "fuzzel");
        assert_eq!(
            installed["external"]["volume-down"]["command"]["program"],
            "decrease"
        );
        assert_eq!(
            installed["external"]["volume-up"]["allow_when_locked"],
            true
        );
        assert_eq!(installed["commands"]["test"]["shortcut"], "Mod+Alt+Y");
        let mut conflict = patch();
        conflict.commands.get_mut("test").unwrap()["name"] = json!("Different");
        assert!(apply(dir.path(), conflict, true).is_err());
        assert_eq!(desktop::document(dir.path()).unwrap(), installed);
        assert!(!dir.path().join("lince.db").exists());
    }

    #[tokio::test]
    async fn saving_twice_reuses_one_command_and_each_press_queues_a_distinct_invocation() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine::Engine::open_memory().await.unwrap();
        let mut doc = Map::new();
        for _ in 0..2 {
            let saves = prepare(dir.path(), &mut doc, patch()).unwrap();
            save_commands(&engine, saves).await.unwrap();
        }
        let saved = &doc["commands"]["report"];
        assert!(saved.get("save_as").is_none());
        let karma = saved["run"]["karma"].as_str().unwrap();
        assert_eq!(karma, "@park.report");
        for _ in 0..2 {
            let action = super::super::invocation(karma);
            engine.act(action, None).await.unwrap();
        }
        let data = engine
            .act(Action::InspectKarmaCommands, None)
            .await
            .unwrap()
            .data
            .unwrap();
        let commands = data["commands"].as_array().unwrap();
        assert_eq!(commands.len(), 1);
        let command = &commands[0];
        assert_eq!(command["revision"], 1);
        assert_eq!(command["configuration"]["script"], "printf 'report'");
        let history = command["history"].as_array().unwrap();
        assert_eq!(history.len(), 2);
        assert_ne!(history[0]["request"], history[1]["request"]);
        let mut changed = patch();
        changed.commands.get_mut("report").unwrap()["run"]["script"] = json!("printf other");
        let saves = prepare(dir.path(), &mut doc, changed).unwrap();
        assert!(save_commands(&engine, saves).await.is_err());
    }
}
