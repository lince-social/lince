use super::*;
use fiote::{provider::ToolDefinition, tools::Tool};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, io::Read};

const MAX: usize = 65536;
static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn mutation() -> Result<std::sync::MutexGuard<'static, ()>, String> {
    WRITING
        .lock()
        .map_err(|_| "The skill library is unavailable.".into())
}
const SEEDS: &[(&str, &str)] = &[
    ("using-skills", include_str!("skills/using-skills/SKILL.md")),
    (
        "skill-authoring",
        include_str!("skills/skill-authoring/SKILL.md"),
    ),
    (
        "lince-records",
        include_str!("skills/lince-records/SKILL.md"),
    ),
    (
        "lince-handoff",
        include_str!("skills/lince-handoff/SKILL.md"),
    ),
    (
        "lince-workspace",
        include_str!("skills/lince-workspace/SKILL.md"),
    ),
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Options {
    pub skills: bool,
    pub manage: bool,
    pub lince_tools: bool,
    pub workspace: bool,
    pub project_guidance: bool,
    pub startup: Vec<String>,
    pub excluded: Vec<String>,
    pub directories: Vec<PathBuf>,
    pub disabled_tools: Vec<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            skills: true,
            manage: false,
            lince_tools: false,
            workspace: false,
            project_guidance: true,
            startup: vec!["using-skills".into()],
            excluded: vec![],
            directories: vec![],
            disabled_tools: vec![],
        }
    }
}

#[derive(Clone)]
pub(super) struct Library {
    directory: PathBuf,
    record: String,
    pub options: Options,
}

fn local_directory(path: &Path) -> Result<(), String> {
    if fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
        return Ok(());
    }
    if !path.try_exists().map_err(|e| e.to_string())? {
        fs::create_dir(path).map_err(|e| e.to_string())?;
        return Ok(());
    }
    Err(format!(
        "Choose a local directory without links for {}",
        path.display()
    ))
}

fn read(path: &Path, max: usize) -> Result<String, String> {
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return Err(format!("Missing or linked file {}", path.display()));
    }
    let mut text = String::new();
    fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take((max + 1) as u64)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() > max {
        return Err(format!("{} exceeds {max} bytes.", path.display()));
    }
    Ok(text)
}

fn write(path: &Path, text: &str, replace: bool) -> Result<(), String> {
    if text.len() > MAX {
        return Err("Skill or settings exceed 64 KiB.".into());
    }
    let mut file = tempfile::NamedTempFile::new_in(path.parent().ok_or("Missing folder")?)
        .map_err(|e| e.to_string())?;
    file.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    file.as_file().sync_all().map_err(|e| e.to_string())?;
    if replace {
        file.persist(path).map_err(|e| e.to_string())?;
    } else {
        file.persist_noclobber(path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(super) fn install(root: &Path) -> Result<(), String> {
    let _writing = mutation()?;
    let context = root.join("context");
    let shared = root.join("skills");
    local_directory(&context)?;
    local_directory(&shared)?;
    let marker = context.join(".installed-v2");
    if marker.exists() {
        return Ok(());
    }
    let path = context.join("default.json");
    let defaults = serde_json::to_string_pretty(&Options::default()).map_err(|e| e.to_string())?;
    if context.join(".installed-v1").exists() {
        let previous = Options {
            lince_tools: true,
            workspace: true,
            ..Default::default()
        };
        let old = serde_json::to_string_pretty(&previous).map_err(|e| e.to_string())?;
        if read(&path, MAX).is_ok_and(|text| text == old) {
            write(&path, &defaults, true)?;
        }
        return write(&marker, "2", false);
    }
    for (name, content) in SEEDS {
        let folder = shared.join(name);
        local_directory(&folder)?;
        let path = folder.join("SKILL.md");
        if !path.exists() {
            write(&path, content, false)?;
        }
    }
    if !path.exists() {
        write(&path, &defaults, false)?;
    }
    write(&marker, "2", false)
}

fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

impl Library {
    pub fn load(root: &Path, record: &str) -> Result<Self, String> {
        if !nucleus::valid_uid(record, "r") {
            return Err("Choose a valid Fiote.".into());
        }
        let context = root.join("context");
        local_directory(&context)?;
        let mut path = context.join(format!("{record}.json"));
        if !path.try_exists().map_err(|e| e.to_string())? {
            path = context.join("default.json");
        }
        let options = serde_json::from_str(&read(&path, MAX)?)
            .map_err(|e| format!("{} — {e}", path.display()))?;
        let library = Self {
            directory: root.into(),
            record: record.into(),
            options,
        };
        library.validate()?;
        Ok(library)
    }

    fn validate(&self) -> Result<(), String> {
        let options = &self.options;
        if options.directories.len() > 16 || options.directories.iter().any(|p| !p.is_absolute()) {
            return Err("Choose up to 16 absolute skill directories.".into());
        }
        if options.disabled_tools.iter().any(|name| {
            name.is_empty() || name.len() > 128 || name.chars().any(char::is_whitespace)
        }) {
            return Err("Use individual tool names without spaces.".into());
        }
        if options.startup.len() > 64
            || options
                .startup
                .iter()
                .chain(&options.excluded)
                .any(|n| !valid(n))
        {
            return Err("Use up to 64 startup skills with lowercase hyphenated names.".into());
        }
        Ok(())
    }

    fn path(&self) -> PathBuf {
        self.directory
            .join("context")
            .join(format!("{}.json", self.record))
    }

    fn own(&self) -> PathBuf {
        self.directory.join("context").join(&self.record)
    }

    pub fn configure(root: &Path, record: &str, value: Value) -> Result<(), String> {
        let _writing = mutation()?;
        Self::store(root, record, value)
    }

    fn store(root: &Path, record: &str, value: Value) -> Result<(), String> {
        if !nucleus::valid_uid(record, "r") {
            return Err("Choose a valid Fiote.".into());
        }
        local_directory(&root.join("context"))?;
        let path = root.join("context").join(format!("{record}.json"));
        if value.is_null() {
            let path_to_default = root.join("context/default.json");
            let options =
                serde_json::from_str(&read(&path_to_default, MAX)?).map_err(|e| e.to_string())?;
            let default = Self {
                directory: root.to_owned(),
                record: record.into(),
                options,
            };
            default.validate()?;
            default.startup()?;
            if path.exists() {
                fs::remove_file(path).map_err(|e| e.to_string())?;
            }
            return Ok(());
        }
        let library = Self {
            directory: root.into(),
            record: record.into(),
            options: serde_json::from_value(value).map_err(|e| e.to_string())?,
        };
        library.validate()?;
        library.startup()?;
        write(
            &library.path(),
            &serde_json::to_string_pretty(&library.options).map_err(|e| e.to_string())?,
            true,
        )
    }

    fn roots(&self) -> impl Iterator<Item = PathBuf> + '_ {
        [self.directory.join("skills")]
            .into_iter()
            .chain(self.options.directories.iter().cloned())
            .chain([self.own()])
    }

    fn allowed(&self, name: &str) -> bool {
        self.options.skills
            && !self.options.excluded.iter().any(|s| s == name)
            && match name {
                "lince-workspace" => self.options.workspace,
                _ => self.options.lince_tools || !name.starts_with("lince-"),
            }
    }

    fn path_in(root: &Path, name: &str) -> Option<PathBuf> {
        if !valid(name) || !fs::symlink_metadata(root).is_ok_and(|m| m.is_dir()) {
            return None;
        }
        let folder = root.join(name);
        let path = folder.join("SKILL.md");
        (fs::symlink_metadata(folder).is_ok_and(|m| m.is_dir())
            && fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()))
        .then_some(path)
    }

    fn locate(&self, name: &str) -> Result<PathBuf, String> {
        self.roots()
            .find_map(|root| Self::path_in(&root, name))
            .ok_or_else(|| format!("Missing skill {name}. Check startup settings."))
    }

    fn catalogue(&self, management: bool) -> BTreeMap<String, Value> {
        let mut out = BTreeMap::new();
        for root in self.roots() {
            if !fs::symlink_metadata(&root).is_ok_and(|m| m.is_dir()) {
                continue;
            }
            let Ok(entries) = fs::read_dir(&root) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if out.contains_key(&name) || (!management && !self.allowed(&name)) {
                    continue;
                }
                let Some(path) = Self::path_in(&root, &name) else {
                    continue;
                };
                let mut header = Vec::new();
                if let Ok(file) = fs::File::open(&path) {
                    let _ = file.take(2048).read_to_end(&mut header);
                }
                let header = String::from_utf8_lossy(&header);
                let mut lines = header.lines();
                let description = if lines.next() == Some("---") {
                    lines
                        .take_while(|line| *line != "---")
                        .find_map(|line| line.strip_prefix("description:"))
                        .unwrap_or("")
                        .trim()
                } else {
                    ""
                };
                let description = serde_json::from_str::<String>(description)
                    .unwrap_or_else(|_| description.to_owned())
                    .chars()
                    .take(256)
                    .collect::<String>();
                let mut value = json!({"description":description,"private":root == self.own(),"startup":self.options.startup.contains(&name)});
                if management {
                    value["path"] = json!(path);
                }
                out.insert(name, value);
                if out.len() >= 256 {
                    return out;
                }
            }
        }
        out
    }

    pub fn status(&self) -> Value {
        let override_path = self.path();
        let default_path = self.directory.join("context/default.json");
        let inherited = !override_path.exists();
        let path = if inherited {
            &default_path
        } else {
            &override_path
        };
        let mut catalogue = self.catalogue(true);
        for name in self.options.startup.iter().chain(&self.options.excluded) {
            catalogue.entry(name.clone()).or_insert_with(||{
                match self.locate(name) {
                    Ok(path)=>json!({"path":path}),
                    Err(_)=>json!({"path":"Skill unavailable. Remove it from startup or restore its folder.","missing":true})
                }
            });
        }
        json!({"settings":self.options,"inherited":inherited,"path":path,"override_path":override_path,"default_path":default_path,"catalogue":catalogue})
    }

    pub fn startup(&self) -> Result<Vec<(String, String)>, String> {
        self.startup_with(None)
    }

    fn startup_with(
        &self,
        replacement: Option<(&str, &str)>,
    ) -> Result<Vec<(String, String)>, String> {
        let mut out = Vec::new();
        let mut available = MAX;
        let mut used = std::collections::HashSet::new();
        for name in &self.options.startup {
            if !self.allowed(name) || !used.insert(name) {
                continue;
            }
            if name == "using-skills"
                && self
                    .options
                    .disabled_tools
                    .iter()
                    .any(|tool| tool == "fiote_skills")
            {
                continue;
            }
            let body = match replacement {
                Some((key, content)) if key == name => content.to_owned(),
                _ => read(&self.locate(name)?, available)?,
            };
            available = available
                .checked_sub(body.len())
                .ok_or("Startup skills exceed 64 KiB.")?;
            let body = body.replace("\r\n", "\n");
            let content = body
                .strip_prefix("---\n")
                .and_then(|v| v.split_once("\n---\n"))
                .map_or(body.as_str(), |(_, text)| text);
            out.push((format!("Skill {name}"), content.trim().to_string()));
        }
        Ok(out)
    }

    pub fn permits(&self, name: &str) -> bool {
        !self.options.disabled_tools.iter().any(|entry| {
            entry == name || (name == "read_tool_output" && entry == "lince_read_tool_output")
        })
    }

    pub fn register(
        &self,
        native: &transport::native::NativeTools,
        registry: &mut Registry,
        workspace: Option<&str>,
    ) {
        if self.options.lince_tools {
            native.register(registry);
        }
        if self.options.workspace
            && let Some(who) = workspace
        {
            native.register_workspace(registry, who);
        }
        if self.options.skills {
            registry.register(self.clone());
        }
        registry.retain(|name| self.permits(name));
    }

    fn operate(&self, args: Value) -> Result<Value, String> {
        let op = args["op"].as_str().ok_or("Choose a skill operation.")?;
        let _guard = if matches!(op, "list" | "read") {
            None
        } else {
            Some(mutation()?)
        };
        let mut current = Self::load(&self.directory, &self.record)?;
        if !current.options.skills
            || current
                .options
                .disabled_tools
                .iter()
                .any(|t| t == "fiote_skills")
        {
            return Err("Skills are disabled.".into());
        }
        if op == "list" {
            return Ok(
                json!({"skills":current.catalogue(false),"management":self.options.manage && current.options.manage}),
            );
        }
        let name = args["name"]
            .as_str()
            .filter(|n| valid(n) && current.allowed(n))
            .ok_or("Choose an available skill name.")?;
        if op == "read" {
            return Ok(json!({"name":name,"markdown":read(&current.locate(name)?,MAX)?}));
        }
        if !self.options.manage || !current.options.manage {
            return Err("Skill management is off for this Fiote.".into());
        }
        if op == "select" {
            current.locate(name)?;
            current.options.startup.retain(|s| s != name);
            match args["mode"].as_str() {
                Some("startup") => current.options.startup.push(name.into()),
                Some("available") => {}
                _ => return Err("Choose startup or available.".into()),
            }
            Self::store(&self.directory, &self.record, json!(current.options))?;
            return Ok(json!({"next_request":true}));
        }
        let own = current.own();
        let folder = own.join(name);
        let path = folder.join("SKILL.md");
        if op == "create" {
            if current.locate(name).is_ok() {
                return Err("This skill already exists.".into());
            }
        } else if current.locate(name)? != path {
            return Err("Only private skills can be changed.".into());
        }
        match op {
            "create" | "update" => {
                let description = args["description"]
                    .as_str()
                    .filter(|s| {
                        !s.trim().is_empty() && s.len() <= 512 && !s.chars().any(char::is_control)
                    })
                    .ok_or("Supply a one-line description.")?;
                let body = args["body"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or("Supply a Markdown body.")?;
                local_directory(&own)?;
                local_directory(&folder)?;
                let content = format!(
                    "---\nname: {name}\ndescription: {}\n---\n{body}\n",
                    json!(description)
                );
                current.startup_with(Some((name, &content)))?;
                write(&path, &content, op == "update")?;
            }
            "delete" => {
                if current.options.startup.iter().any(|s| s == name) {
                    return Err("Set this skill to available before removing it.".into());
                }
                fs::remove_file(path).map_err(|e| e.to_string())?;
            }
            _ => return Err("Unknown skill operation.".into()),
        }
        Ok(json!({"name":name,"operation":op}))
    }
}

#[async_trait::async_trait]
impl Tool for Library {
    fn definition(&self) -> ToolDefinition {
        let mut schema = json!({"type":"object","properties":{"op":{"type":"string","enum":["list","read"]},"name":{"type":"string"}},"required":["op"],"additionalProperties":false});
        if self.options.manage {
            schema["properties"]["op"] =
                json!({"type":"string","enum":["list","read","create","update","delete","select"]});
            schema["properties"]["mode"] = json!({"type":"string","enum":["startup","available"]});
            for field in ["description", "body"] {
                schema["properties"][field] = json!({"type":"string"});
            }
        }
        ToolDefinition {name:"fiote_skills".into(),description:"List skills or read one by name. Only change private skills or startup selections when requested.".into(),schema}
    }
    async fn run(&self, args: Value) -> Result<Value, String> {
        let library = self.clone();
        tokio::task::spawn_blocking(move || library.operate(args))
            .await
            .map_err(|e| e.to_string())?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_minimal_and_only_the_generated_shared_settings_are_migrated() {
        for edited in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            install(root).unwrap();
            let context = root.join("context");
            let record = nucleus::new_uid("r");
            let library = Library::load(root, &record).unwrap();
            assert!(!library.options.lince_tools);
            assert!(!library.options.workspace);
            let startup = library.startup().unwrap();
            assert_eq!(startup.len(), 1);
            assert_eq!(startup[0].0, "Skill using-skills");
            assert!(!startup[0].1.to_lowercase().contains("lince"));
            let model = library.operate(json!({"op":"list"})).unwrap();
            assert!(model["skills"].get("skill-authoring").is_some());
            assert!(!model.to_string().to_lowercase().contains("lince"));
            assert!(
                library.status()["catalogue"]
                    .get("lince-workspace")
                    .is_some()
            );
            let owner = nucleus::new_uid("r");
            Library::configure(root, &owner, json!({"lince_tools":true,"workspace":true})).unwrap();
            let mut text = fs::read_to_string(context.join(format!("{owner}.json"))).unwrap();
            if edited {
                text.push('\n');
            }
            fs::write(context.join("default.json"), &text).unwrap();
            fs::rename(context.join(".installed-v2"), context.join(".installed-v1")).unwrap();
            fs::remove_file(root.join("skills/lince-workspace/SKILL.md")).unwrap();
            install(root).unwrap();
            assert_eq!(
                Library::load(root, &record).unwrap().options.lince_tools,
                edited
            );
            assert!(Library::load(root, &owner).unwrap().options.lince_tools);
            assert!(!root.join("skills/lince-workspace/SKILL.md").exists());
            fs::write(context.join("default.json"), &text).unwrap();
            install(root).unwrap();
            assert_eq!(
                fs::read_to_string(context.join("default.json")).unwrap(),
                text
            );
        }
    }

    #[test]
    fn install_preserves_edits_deletions_and_per_fiote_choices_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        install(root).unwrap();
        let one = nucleus::new_uid("r");
        let two = nucleus::new_uid("r");
        let shared = root.join("skills/using-skills/SKILL.md");
        let absent = root.join("skills/lince-handoff/SKILL.md");
        fs::write(
            &shared,
            "---\r\nname: using-skills\r\n---\r\nCustom default\r\n",
        )
        .unwrap();
        fs::remove_file(&absent).unwrap();
        Library::configure(
            root,
            &one,
            json!({"lince_tools":true,"startup":["lince-records","lince-records"]}),
        )
        .unwrap();
        install(root).unwrap();
        assert!(!absent.exists());
        let first = Library::load(root, &one).unwrap();
        assert_eq!(first.status()["path"], json!(first.path()));
        let selected = first.startup().unwrap();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].0, "Skill lince-records");
        let second = Library::load(root, &two).unwrap();
        assert_eq!(
            second.status()["path"],
            json!(root.join("context/default.json"))
        );
        assert_eq!(
            second.startup().unwrap(),
            [(
                "Skill using-skills".to_string(),
                "Custom default".to_string()
            )]
        );
        Library::configure(root, &one, Value::Null).unwrap();
        assert_eq!(
            Library::load(root, &one).unwrap().startup().unwrap(),
            second.startup().unwrap()
        );
    }

    #[test]
    fn only_granted_private_skills_can_be_managed_and_grants_can_be_revoked() {
        let dir = tempfile::tempdir().unwrap();
        install(dir.path()).unwrap();
        let one = nucleus::new_uid("r");
        let two = nucleus::new_uid("r");
        let action = json!({"op":"create","name":"proof","description":"Test: hidden","body":"Private skill."});
        let first = Library::load(dir.path(), &one).unwrap();
        assert!(!first.definition().schema.to_string().contains("delete"));
        assert!(first.operate(action.clone()).is_err());
        Library::configure(dir.path(), &one, json!({"manage":true})).unwrap();
        assert!(first.operate(action.clone()).is_err());
        let writer = Library::load(dir.path(), &one).unwrap();
        writer.operate(action.clone()).unwrap();
        assert!(writer.operate(action).is_err());
        let other = Library::load(dir.path(), &two).unwrap();
        let read = json!({"op":"read","name":"proof"});
        assert!(other.operate(read.clone()).is_err());
        assert!(
            writer.operate(read.clone()).unwrap()["markdown"]
                .as_str()
                .unwrap()
                .contains("Private skill.")
        );
        assert!(
            writer
                .operate(json!({"op":"delete","name":"lince-records"}))
                .is_err()
        );
        writer
            .operate(
                json!({"op":"update","name":"proof","description":"Updated","body":"Now active."}),
            )
            .unwrap();
        writer
            .operate(json!({"op":"select","name":"proof","mode":"startup"}))
            .unwrap();
        let next = Library::load(dir.path(), &one).unwrap();
        assert_eq!(next.startup().unwrap()[1].1, "Now active.");
        let delete = json!({"op":"delete","name":"proof"});
        assert!(writer.operate(delete.clone()).is_err());
        writer
            .operate(json!({"op":"select","name":"proof","mode":"available"}))
            .unwrap();
        Library::configure(dir.path(), &one, json!({"manage":false})).unwrap();
        assert!(writer.operate(delete.clone()).is_err());
        Library::configure(dir.path(), &one, json!({"manage":true})).unwrap();
        writer.operate(delete).unwrap();
        assert!(writer.operate(read).is_err());
    }

    #[test]
    fn lince_guides_follow_the_selected_fiotes_tools_and_load_on_demand() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        install(root).unwrap();
        let chosen = nucleus::new_uid("r");
        let other = nucleus::new_uid("r");
        let defaults = Library::load(root, &other).unwrap().startup().unwrap();
        for (tools, canvas) in [(true, true), (true, false), (false, true), (false, false)] {
            Library::configure(
                root,
                &chosen,
                json!({"lince_tools":tools,"workspace":canvas}),
            )
            .unwrap();
            let library = Library::load(root, &chosen).unwrap();
            let list = library.operate(json!({"op":"list"})).unwrap();
            assert_eq!(list["skills"]["lince-records"].is_object(), tools);
            assert_eq!(list["skills"]["lince-workspace"].is_object(), canvas);
            assert_eq!(library.startup().unwrap(), defaults);
            let other = Library::load(root, &other).unwrap();
            assert!(!other.options.workspace && !other.options.lince_tools);
        }
    }

    #[test]
    fn on_demand_and_disabled_skills_stay_out_of_startup() {
        let root = tempfile::tempdir().unwrap();
        let extra = tempfile::tempdir().unwrap();
        install(root.path()).unwrap();
        let private = extra.path().join("manual");
        fs::create_dir(&private).unwrap();
        fs::write(private.join("SKILL.md"),"---\nname: manual\ndescription: Read when needed\n---\nBody stays private until selected").unwrap();
        let record = nucleus::new_uid("r");
        let config = json!({"lince_tools":false,"directories":[extra.path()],"startup":["lince-records","skill-authoring"],"excluded":["skill-authoring"]});
        Library::configure(root.path(), &record, config).unwrap();
        let library = Library::load(root.path(), &record).unwrap();
        assert!(library.startup().unwrap().is_empty());
        let listed = library.operate(json!({"op":"list"})).unwrap();
        assert_eq!(
            listed["skills"]["manual"]["description"],
            "Read when needed"
        );
        let list = listed.to_string();
        assert!(!list.contains("Body stays private"));
        assert!(!list.contains("lince-records"));
        assert!(!list.contains("skill-authoring"));
        assert!(!list.contains(&extra.path().to_string_lossy().to_string()));
        for name in [
            "lince-records",
            "skill-authoring",
            "../../credentials",
            "../manual",
            "a/b",
            "A",
            "-x",
            "x-",
            "a--b",
        ] {
            assert!(library.operate(json!({"op":"read","name":name})).is_err());
        }
        let read = json!({"op":"read","name":"manual"});
        assert!(library.operate(read.clone()).is_ok());
        fs::write(private.join("SKILL.md"), "a".repeat(MAX + 1)).unwrap();
        assert!(library.operate(read).is_err());
        assert!(
            Library::configure(root.path(), &record, json!({"directories":["relative"]})).is_err()
        );
        assert!(Library::configure(root.path(), &record, json!({"startup":["unknown"]})).is_err());
        assert_eq!(
            Library::load(root.path(), &record).unwrap().options,
            library.options
        );
    }

    #[cfg(unix)]
    #[test]
    fn links_cannot_expose_unselected_files_or_redirect_private_writes() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();
        install(root.path()).unwrap();
        let record = nucleus::new_uid("r");
        Library::configure(root.path(), &record, json!({"manage":true})).unwrap();
        let library = Library::load(root.path(), &record).unwrap();
        fs::write(external.path().join("SKILL.md"), "do not read").unwrap();
        symlink(external.path(), root.path().join("skills/linked")).unwrap();
        symlink(external.path(), library.own()).unwrap();
        assert!(
            library
                .operate(json!({"op":"read","name":"linked"}))
                .is_err()
        );
        assert!(
            library
                .operate(json!({"op":"create","name":"demo","description":"example","body":"new"}))
                .is_err()
        );
        assert!(!external.path().join("demo").exists());
        assert!(Library::load(root.path(), "../secrets").is_err());
    }
}
