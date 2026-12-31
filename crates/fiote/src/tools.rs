use std::{
    collections::BTreeMap,
    io::Write,
    path::{Component, Path},
    sync::Arc,
};

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::provider::ToolDefinition;

mod changes;
mod command;
pub(crate) mod receipts;
pub(crate) mod sandbox;
mod workspace;

pub use changes::{branch, file_diff};
pub use command::RunCommand;
pub use workspace::project_guidance;

#[async_trait]
pub trait Tool: Send + Sync {
    fn definition(&self) -> ToolDefinition;
    async fn run(&self, arguments: Value) -> Result<Value, String>;
    fn declined(&self, _error: &str) -> bool {
        false
    }
}

#[derive(Default)]
pub struct Registry {
    entries: BTreeMap<String, Entry>,
    pub startup: Vec<(String, String)>,
    pub(crate) hide_receipts: bool,
    pub(crate) policy: crate::config::ProjectPolicy,
}

enum Entry {
    Tool(Arc<dyn Tool>),
    Command(RunCommand),
}

impl Entry {
    fn tool(&self) -> &dyn Tool {
        match self {
            Self::Tool(tool) => tool.as_ref(),
            Self::Command(command) => command,
        }
    }
}

impl Registry {
    pub fn for_thread_project(project: &crate::config::Project) -> Result<Self, String> {
        Self::for_scoped_thread_project(project, crate::config::ProjectScope::Folder)
    }

    pub fn for_scoped_thread_project(
        project: &crate::config::Project,
        scope: crate::config::ProjectScope,
    ) -> Result<Self, String> {
        let access = project.effective_access();
        let mut active = Self::default();
        active.register_scoped_project(
            &project.directory,
            matches!(access, "edit" | "commands"),
            access == "commands",
            scope,
        )?;
        active.policy = project.policy;
        Ok(active)
    }

    pub fn register_workspace(&mut self, directory: &Path) -> Result<(), String> {
        self.register_project(directory, true, true)
    }

    pub fn register_project(
        &mut self,
        directory: &Path,
        write: bool,
        commands: bool,
    ) -> Result<(), String> {
        self.register_scoped_project(
            directory,
            write,
            commands,
            crate::config::ProjectScope::Folder,
        )
    }

    pub fn register_scoped_project(
        &mut self,
        directory: &Path,
        write: bool,
        commands: bool,
        scope: crate::config::ProjectScope,
    ) -> Result<(), String> {
        if write {
            self.register(CreateFile::new(directory)?);
        }
        workspace::register(self, directory, write)?;
        if commands {
            let command = RunCommand::scoped(directory, scope)?;
            self.entries
                .insert(command.definition().name, Entry::Command(command));
        }
        Ok(())
    }

    pub fn register(&mut self, tool: impl Tool + 'static) {
        self.entries
            .insert(tool.definition().name, Entry::Tool(Arc::new(tool)));
    }

    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.hide_receipts |= !keep(receipts::READ_TOOL_OUTPUT);
        self.entries.retain(|name, _| keep(name));
    }

    pub fn definitions(&self) -> Vec<ToolDefinition> {
        self.entries
            .values()
            .map(|entry| entry.tool().definition())
            .collect()
    }

    pub async fn run(&self, name: &str, arguments: Value) -> Value {
        self.run_with_receipts(name, arguments, None).await
    }

    pub(crate) async fn run_with_receipts(
        &self,
        name: &str,
        arguments: Value,
        receipts: Option<&receipts::Receipts>,
    ) -> Value {
        let result = match (self.entries.get(name), receipts) {
            (Some(Entry::Command(command)), Some(receipts)) => command
                .run_captured(arguments, Some(&receipts.command()))
                .await
                .map(|mut value| {
                    if let Some(row) = value.as_object_mut() {
                        for (truncated, tail) in [
                            ("stdout_truncated", "stdout_tail"),
                            ("stderr_truncated", "stderr_tail"),
                        ] {
                            if row.get(truncated) == Some(&Value::Bool(false)) {
                                row.remove(tail);
                            }
                        }
                    }
                    value
                }),
            (Some(entry), _) => entry.tool().run(arguments).await,
            (None, _) => Err(format!("Tool {name} is not available.")),
        };
        match result {
            Ok(result) => json!({"ok": true, "result": result}),
            Err(error)
                if self
                    .entries
                    .get(name)
                    .is_some_and(|entry| entry.tool().declined(&error)) =>
            {
                json!({"ok": false, "error": error, "declined": true})
            }
            Err(error) => json!({"ok": false, "error": error}),
        }
    }
}

pub struct CreateFile(Arc<cap_std::fs::Dir>);

impl CreateFile {
    pub fn new(root: &Path) -> Result<Self, String> {
        cap_std::fs::Dir::open_ambient_dir(root, cap_std::ambient_authority())
            .map(|dir| Self(Arc::new(dir)))
            .map_err(|e| e.to_string())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileArguments {
    path: String,
    content: String,
}

#[async_trait]
impl Tool for CreateFile {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "create_file".into(),
            description: "Create a new UTF-8 file relative to the working directory. Parent directories must already exist. Existing files are never replaced; use write_file or edit_file to change them.".into(),
            schema: json!({"type":"object", "properties":{"path":{"type":"string"},"content":{"type":"string"}},"required":["path","content"],"additionalProperties":false}),
        }
    }

    async fn run(&self, arguments: Value) -> Result<Value, String> {
        let args: FileArguments = serde_json::from_value(arguments).map_err(|e| e.to_string())?;
        let path = Path::new(&args.path);
        if args.path.is_empty()
            || args.path.len() > 4096
            || path
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err("Use a relative file path inside the working directory.".into());
        }
        if args.content.len() > 1_048_576 {
            return Err("File content exceeds the 1 MiB limit.".into());
        }
        let dir = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let mut options = cap_std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            let mut file = dir
                .open_with(&args.path, &options)
                .map_err(|e| e.to_string())?;
            if let Err(error) = file
                .write_all(args.content.as_bytes())
                .and_then(|()| file.sync_all())
            {
                return Err(format!("File may be incomplete: {error}"));
            }
            Ok(json!({
                "path": args.path,
                "bytes": args.content.len(),
                "diff": file_diff(&args.path, None, Some(&args.content)),
            }))
        })
        .await
        .map_err(|e| e.to_string())?
    }
}
