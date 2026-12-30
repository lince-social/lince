mod folder;
use super::*;
use cell::owner_backup::{Passphrase, open_workspaces};
use engine::file_grants::{Grant, GrantToken, Mode, Origin, SaveOutcome};

#[derive(Clone)]
pub(super) struct Source {
    pub grant: String,
    pub scope: Scope,
    pub root: Option<String>,
    pub archive: Option<(Arc<Passphrase>, usize)>,
}

fn picked(engine: &engine::Engine, grant: &str, scope: Scope, mode: Mode) -> Result<Grant, String> {
    grant
        .strip_prefix("file:")
        .and_then(GrantToken::parse)
        .and_then(|id| engine.file_grants.grant(id))
        .filter(|g| g.mode == mode && g.scope == scope && g.origin == Origin::Picked)
        .ok_or_else(|| "Choose a workspace in the local picker.".into())
}

pub(super) fn read_file(bytes: &[u8]) -> Result<(Template, [u8; 32]), String> {
    let root = std::str::from_utf8(bytes).map_err(|_| "Choose a UTF-8 Lingua file.")?;
    let (_, template) = Template::read(root.into(), |_| {
        Err("Choose the folder to open a split project.".into())
    })?;
    Ok((template, *blake3::hash(bytes).as_bytes()))
}

impl Source {
    pub fn check(&self, engine: &engine::Engine) -> Result<Grant, String> {
        picked(engine, &self.grant, self.scope, Mode::Read)
    }

    fn name(&self) -> &str {
        self.root.as_deref().unwrap_or("Workspace.lingua")
    }

    pub fn path(&self, engine: &engine::Engine) -> Result<PathBuf, String> {
        let grant = self.check(engine)?;
        match self.scope {
            Scope::File => Ok(grant.path),
            Scope::Folder => folder::path(&grant.path, self.name()),
        }
    }

    pub async fn roots(&self, engine: &engine::Engine) -> Result<Vec<(String, Self)>, String> {
        let approved = picked(engine, &self.grant, Scope::Folder, Mode::Read)?;
        let path = approved.path.clone();
        let roots = tokio::task::spawn_blocking(move || folder::roots(&path))
            .await
            .map_err(|e| e.to_string())??;
        if self.check(engine)? != approved {
            return Err("The folder grant changed.".into());
        }
        Ok(roots
            .into_iter()
            .map(|name| {
                let mut selected = self.clone();
                selected.root = Some(name.clone());
                (name, selected)
            })
            .collect())
    }

    pub async fn fingerprint(&self, engine: &engine::Engine) -> Result<[u8; 32], String> {
        let approved = self.check(engine)?;
        let path = approved.path.clone();
        let digest = match self.scope {
            Scope::File => {
                let bytes = engine
                    .fetch_bytes(None, &self.grant, api::declaration::MAX_SOURCE as u64)
                    .await
                    .map_err(|e| e.to_string())?;
                *blake3::hash(&bytes).as_bytes()
            }
            Scope::Folder => {
                let name = self.name().to_owned();
                tokio::task::spawn_blocking(move || folder::fingerprint(&path, &name))
                    .await
                    .map_err(|e| e.to_string())??
            }
        };
        if self.check(engine)? != approved {
            return Err("The file grant changed.".into());
        }
        Ok(digest)
    }

    pub async fn read(&self, engine: &engine::Engine) -> Result<(Template, [u8; 32]), String> {
        let approved = self.check(engine)?;
        let path = approved.path.clone();
        let loaded = if let Some((passphrase, index)) = self.archive.clone() {
            tokio::task::spawn_blocking(move || {
                let projects = open_workspaces(&path, &passphrase).map_err(|e| e.to_string())?;
                let project = projects
                    .into_iter()
                    .nth(index)
                    .ok_or("The backup changed.")?;
                let digest = nucleus::json::sha256(&project).map_err(|e| e.to_string())?;
                let mut parts = project.parts;
                let (_, template) = Template::read(project.root, |name| {
                    parts
                        .remove(name)
                        .ok_or_else(|| "Missing backup part.".into())
                })?;
                let definition = template.bind(&BTreeMap::new())?;
                let template = if definition
                    .layout
                    .items
                    .iter()
                    .any(|item| !item.bindings.is_empty())
                {
                    Template::rebind(&definition)?
                } else {
                    template
                };
                Ok::<_, String>((template, digest))
            })
            .await
            .map_err(|e| e.to_string())??
        } else {
            match self.scope {
                Scope::File => {
                    let bytes = engine
                        .fetch_bytes(None, &self.grant, api::MAX_BYTES as u64)
                        .await
                        .map_err(|e| e.to_string())?;
                    tokio::task::spawn_blocking(move || read_file(&bytes))
                        .await
                        .map_err(|e| e.to_string())??
                }
                Scope::Folder => {
                    let name = self.name().to_owned();
                    tokio::task::spawn_blocking(move || folder::review(&path, &name))
                        .await
                        .map_err(|e| e.to_string())??
                }
            }
        };
        if self.check(engine)? != approved {
            return Err("The file grant changed.".into());
        }
        Ok(loaded)
    }
}

pub(super) async fn archive(
    engine: &engine::Engine,
    grant: String,
    passphrase: Passphrase,
) -> Result<Vec<(String, Source, [u8; 32])>, String> {
    let approved = picked(engine, &grant, Scope::File, Mode::Read)?;
    let path = approved.path.clone();
    let chosen = grant.clone();
    let choices = tokio::task::spawn_blocking(move || {
        let key = Arc::new(passphrase);
        open_workspaces(&path, &key)
            .map_err(|e| e.to_string())?
            .into_iter()
            .enumerate()
            .map(|(index, project)| {
                let name = project.definition()?.name;
                let digest = nucleus::json::sha256(&project).map_err(|e| e.to_string())?;
                let source = Source {
                    grant: chosen.clone(),
                    scope: Scope::File,
                    root: None,
                    archive: Some((key.clone(), index)),
                };
                Ok((name, source, digest))
            })
            .collect::<Result<Vec<_>, String>>()
    })
    .await
    .map_err(|e| e.to_string())??;
    if picked(engine, &grant, Scope::File, Mode::Read)? != approved {
        return Err("The file grant changed.".into());
    }
    Ok(choices)
}

pub(super) async fn export(
    engine: &engine::Engine,
    grant: &str,
    bytes: Arc<[u8]>,
    managed: &Path,
) -> Result<(), String> {
    let approved = picked(engine, grant, Scope::File, Mode::Create)?;
    if approved.path.extension().is_none_or(|e| e != "lingua") || approved.path.starts_with(managed)
    {
        return Err("Choose a new .lingua file outside the managed workspace folder.".into());
    }
    match engine.save_file(None, grant, bytes, None).await {
        SaveOutcome::Accepted { .. } => Ok(()),
        SaveOutcome::Refused(e) | SaveOutcome::Changed(e) | SaveOutcome::Failed(e) => Err(e),
    }
}
