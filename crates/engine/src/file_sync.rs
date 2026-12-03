// non-lean-yet
// Scope: mod lingua, mod directory, const MARKDOWN_EXTENSION, const MISSING_TICKS_BEFORE_DELETE.
// BeautifulRust (baseline lines):
// - [review: §3 Ownership] Check clones for ownership transfer or a borrow. Sites 153, 241, 243,
//   276, 285, 296, 315, 336, 354, 359, 362, 370, 381, 390, 414, 415, 421, 430, 432, 435, 437, 464,
//   472, 488, 489, 501, 509, 518, 520, 551, 629, 631, 633, 634, 635, 657, 677, 685, 695, 700, 715,
//   725, 769, 770, 774, 799, 804, 820, 821, 831, 832, 833, 834, 881, 1010, 1012, 1013, 1014, 1045,
//   1050, 1058, 1090, 1092, 1101, 1127, 1216, 1217, 1218, 1219, 1228, 1309, 1393, 1395, 1419, 1453,
//   1454, 1484.
// - [review: §3 Ownership] Check that these inputs can be borrowed without changing ownership
//   semantics. Sites spawn_watch:dir → &Path (1347), spawn_watch:organ_uid → &str (1348).
// - [Clippy: clippy::allow_attributes] Use a reasoned expect when the diagnostic reliably fires.
//   Sites 661.
// - [review: §5 Panics] Prove runtime index bounds or use checked access on fallible input. Sites
//   343, 354, 359.
// - [Clippy probe: clippy::clone_on_ref_ptr] Make shared ownership explicit at retained clones.
//   Sites 1393, 1453.
// - [Clippy probe: clippy::collapsible_if] this `if` statement can be collapsed. Sites 192, 209,
//   343, 375, 503, 706, 840, 1161, 1169, 1252, 1259.
// - [Clippy probe: clippy::exhaustive_enums] Review whether public API evolution requires
//   non_exhaustive. Sites 19.
// - [Clippy probe: clippy::expect_used] Check the stated invariant and handle reachable failures.
//   Sites 161, 656, 912, 921.
// - [Clippy probe: clippy::if_not_else] unnecessary boolean `not` operation. Sites 263.
// - [Clippy probe: clippy::indexing_slicing] Verify bounds or use checked access on fallible
//   inputs. Sites 343, 354, 359.
// - [Clippy probe: clippy::map_unwrap_or] called `map(<f>).unwrap_or(<a>)` on an `Option` value.
//   Sites 1083.
// - [Clippy probe: clippy::missing_errors_doc] State the observable failure cases for exported
//   functions. Sites 102, 1363.
// - [Clippy probe: clippy::missing_panics_doc] State the panic conditions for exported functions.
//   Sites 909, 918.
// - [Clippy probe: clippy::needless_borrow] this expression creates a reference which is
//   immediately dereferenced by the compiler. Sites 450.
// - [rustc probe: missing_docs] Document the externally visible contracts where applicable. Sites
//   19, 21, 22, 26, 51, 58, 64, 65, 66, 67, 68, 69, 73, 74, 75, 102, 909, 918, 1345, 1361, 1363,
//   1424, 1507.

mod lingua;
mod directory;
mod watch;
pub use directory::{DirectorySync, Request, Status};
pub(crate) use directory::require_origin;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::Engine;
use crate::actions::Action;
use crate::error::EngineError;

const MARKDOWN_EXTENSION: &str = "md";
const MISSING_TICKS_BEFORE_DELETE: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(schemars::JsonSchema)]
pub enum FileFormat {
    #[default]
    Markdown,
    Lingua,
}

impl FileFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Markdown => MARKDOWN_EXTENSION,
            Self::Lingua => crate::lingua_file::LINGUA_EXTENSION,
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "markdown" | "md" => Some(Self::Markdown),
            "lingua" => Some(Self::Lingua),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct KnownFile {
    uid: String,
    body: String,
    prelude: Option<String>,
    missing_ticks: u32,
}

#[derive(Debug, Default)]
pub struct FileSyncState {
    lingua: lingua::State,
    known: HashMap<PathBuf, KnownFile>,
    markdown_loaded: bool,
    saved: HashMap<PathBuf, KnownFile>,
}

impl FileSyncState {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Debug, Default, Clone)]
pub struct FileSyncReport {
    pub created: Vec<String>,
    pub updated_from_disk: Vec<String>,
    pub deleted: Vec<String>,
    pub written_to_disk: Vec<String>,
    pub conflicts: Vec<FileConflict>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FileConflict {
    pub path: String,
    pub reason: String,
}

impl Engine {
    pub(crate) async fn file_sync_protein(
        &self,
        uid: &str,
    ) -> Result<protein::Protein, EngineError> {
        let record = store::records::get(&self.store.pool, uid)
            .await?
            .filter(|row| row.kind == "protein" && row.quantity > store::exact::zero())
            .ok_or_else(|| EngineError::Consequence("Choose an active saved Protein".into()))?;
        let ast = store::records::get_extension(&self.store.pool, &record.uid, "lince.protein")
            .await?
            .ok_or_else(|| EngineError::Consequence("The saved Protein has no query".into()))?;
        let query: protein::Protein = serde_json::from_value(ast)
            .map_err(|error| EngineError::Consequence(format!("Invalid sync Protein: {error}")))?;
        protein::validate(&query).map_err(|error| EngineError::Consequence(error.to_string()))?;
        if query.source != protein::Source::Record || query.aggregate.is_some() {
            return Err(EngineError::Consequence(
                "Directory sync needs a Record Protein without aggregation".into(),
            ));
        }
        protein::validate_record_filters(&query.filter)?;
        Ok(query)
    }

    pub async fn file_sync_tick(
        &self,
        dir: &Path,
        organ_uid: &str,
        state: &mut FileSyncState,
    ) -> Result<FileSyncReport, EngineError> {
        self.file_sync_tick_with(dir, organ_uid, state, None).await
    }

    async fn file_sync_tick_with(
        &self,
        dir: &Path,
        organ_uid: &str,
        state: &mut FileSyncState,
        binding: Option<&DirectorySync>,
    ) -> Result<FileSyncReport, EngineError> {
        use nucleus::sync::{Activity, Direction, Instance, Outcome, Summary, Update};
        let result = self
            .sync_service
            .run(
                &self.store,
                Activity {
                    instance: Instance::files(organ_uid, dir),
                    direction: Direction::Both,
                    update: Update::Reconcile,
                },
                self.file_sync_pass(dir, organ_uid, state, binding),
                |report| {
                    let mut summary = Summary::new(
                        if report.conflicts.is_empty() {
                            Outcome::Applied
                        } else {
                            Outcome::Conflict
                        },
                        report.created.len()
                            + report.updated_from_disk.len()
                            + report.deleted.len()
                            + report.written_to_disk.len(),
                    );
                    summary.subjects = report
                        .created
                        .iter()
                        .chain(&report.updated_from_disk)
                        .chain(&report.deleted)
                        .chain(&report.written_to_disk)
                        .take(32)
                        .cloned()
                        .collect();
                    summary.message = report
                        .conflicts
                        .first()
                        .map(|conflict| conflict.reason.clone());
                    summary
                },
            )
            .await;
        if let Err(error) = &result {
            self.file_sync_conflicts
                .lock()
                .expect("file sync conflicts")
                .insert(
                    binding.map_or(organ_uid, |item| item.uid.as_str()).into(),
                    vec![FileConflict {
                        path: dir.display().to_string(),
                        reason: error.to_string(),
                    }],
                );
        }
        result
    }

    async fn file_sync_pass(
        &self,
        dir: &Path,
        organ_uid: &str,
        state: &mut FileSyncState,
        binding: Option<&DirectorySync>,
    ) -> Result<FileSyncReport, EngineError> {
        let mut report = FileSyncReport::default();
        let config = match binding {
            Some(item) => Some(item.export_config()),
            None => store::records::get_extension(&self.store.pool, organ_uid, "lince.file_sync").await?,
        };
        if let Some(uid) = config
            .as_ref()
            .and_then(|value| value.get("protein"))
            .and_then(serde_json::Value::as_str)
        {
            self.file_sync_protein(uid).await?;
        }
        if let Some(item) = binding && !dir.exists() {
            let tracked: bool = store::sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM file_sync_baseline WHERE organ_uid=? AND directory=?)",
            )
            .bind(organ_uid)
            .bind(item.baseline_key())
            .fetch_one(&self.store.pool)
            .await?;
            if tracked {
                return Err(EngineError::Consequence("The sync directory is missing".into()));
            }
        }
        std::fs::create_dir_all(dir).map_err(EngineError::Io)?;
        if binding.is_some() && dir.canonicalize()? != dir {
            return Err(EngineError::Consequence("The sync directory now resolves to a different path".into()));
        }
        let formats = configured_formats(config.as_ref());
        if formats.contains(&FileFormat::Lingua) {
            return self.lingua_sync_pass(dir, organ_uid, config.as_ref(), &mut state.lingua, binding).await;
        }
        let origin = binding.map(|item| item.uid.as_str());
        let baseline_key = binding.map(DirectorySync::baseline_key);
        if let Some(key) = &baseline_key {
            if !state.markdown_loaded {
                for (path, raw) in store::file_sync_baselines::load(&self.store.pool, organ_uid, key).await? {
                    state.known.insert(path.into(), serde_json::from_str(&raw)?);
                }
                state.saved = state.known.clone();
                state.markdown_loaded = true;
            }
        }
        let mut disk = HashMap::new();
        for format in &formats {
            disk.extend(scan_disk(dir, format.extension(), false).await?);
        }
        let mut written_before: HashMap<PathBuf, DesiredFile> = HashMap::new();
        {
            let all = self.selected_records(organ_uid, None, origin).await?;
            for format in &formats {
                written_before.extend(self.desired_files(dir, &all, *format).await?);
            }
        }
        if binding.is_none() {
            self.reattach_written_files(&written_before, &disk, state);
        }
        let mut conflicted: HashSet<PathBuf> = HashSet::new();

        let mut by_uid: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for (path, known) in state.known.iter() {
            by_uid
                .entry(known.uid.clone())
                .or_default()
                .push(path.clone());
        }
        for paths in by_uid.values_mut() {
            paths.sort_by_key(|path| format_rank(&formats, path));
        }

        let mut to_delete: Vec<(String, Vec<PathBuf>)> = Vec::new();
        let mut pending_delete: HashSet<PathBuf> = HashSet::new();
        let mut to_edit: Vec<(String, Vec<PathBuf>)> = Vec::new();
        for (uid, paths) in &by_uid {
            let missing: Vec<&PathBuf> = paths.iter().filter(|p| !disk.contains_key(*p)).collect();
            let changed: Vec<PathBuf> = paths
                .iter()
                .filter(|p| {
                    disk.get(*p)
                        .zip(state.known.get(*p))
                        .is_some_and(|(text, known)| *text != known.body)
                })
                .cloned()
                .collect();
            if !missing.is_empty() {
                for path in &missing {
                    if let Some(known) = state.known.get_mut(*path) {
                        known.missing_ticks += 1;
                    }
                }
                let all_gone = paths.iter().all(|path| {
                    state
                        .known
                        .get(path)
                        .is_some_and(|k| k.missing_ticks >= MISSING_TICKS_BEFORE_DELETE)
                });
                if all_gone {
                    to_delete.push((uid.clone(), paths.clone()));
                    continue;
                }
                for path in missing {
                    let still_debouncing = state
                        .known
                        .get(path)
                        .is_some_and(|k| k.missing_ticks < MISSING_TICKS_BEFORE_DELETE);
                    if still_debouncing {
                        pending_delete.insert(path.clone());
                    }
                }
            } else {
                for path in paths {
                    if let Some(known) = state.known.get_mut(path) {
                        known.missing_ticks = 0;
                    }
                }
            }
            if !changed.is_empty() {
                to_edit.push((uid.clone(), changed));
            }
        }

        for (uid, paths) in to_edit {
            watch::pace(1).await;
            self.apply_file_edits(
                &uid,
                &paths,
                &disk,
                &formats,
                state,
                &mut report,
                &mut conflicted,
            )
            .await?;
        }
        for (uid, paths) in to_delete {
            watch::pace(1).await;
            self.act(
                Action::DeleteRecord {
                    target: uid.clone(),
                },
                None,
            )
            .await?;
            report.deleted.push(uid);
            for path in paths {
                state.known.remove(&path);
            }
        }

        let mut fresh: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for path in disk.keys() {
            if state.known.contains_key(path) {
                continue;
            }
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_string();
            fresh.entry(stem).or_default().push(path.clone());
        }
        let mut declared: HashSet<String> = HashSet::new();
        for path in fresh.values().flatten() {
            if format_of(&formats, path) != Some(FileFormat::Lingua) {
                continue;
            }
            if let Ok((Some(projection), _)) = crate::lingua_file::parse_file(&disk[path]) {
                if !projection.uid.trim().is_empty() {
                    declared.insert(projection.uid.trim().to_string());
                }
            }
        }
        let mut pending: Vec<(String, crate::lingua_file::Projection, PathBuf)> = Vec::new();

        let mut stems: Vec<&String> = fresh.keys().collect();
        stems.sort();
        for stem in stems {
            watch::pace(1).await;
            let mut paths = fresh[stem].clone();
            paths.sort_by_key(|path| format_rank(&formats, path));
            let Some(source) = paths.first().cloned() else {
                continue;
            };
            let text = disk[&source].clone();
            let format = format_of(&formats, &source).unwrap_or(FileFormat::Markdown);
            let (projection, body) = match format {
                FileFormat::Markdown => (None, text.clone()),
                FileFormat::Lingua => match crate::lingua_file::parse_file(&text) {
                    Ok(parsed) => parsed,
                    Err(err) => {
                        report.conflicts.push(FileConflict {
                            path: source.display().to_string(),
                            reason: err.to_string(),
                        });
                        conflicted.insert(source.clone());
                        continue;
                    }
                },
            };
            if let Some(projection) = &projection {
                if let Err(reason) = self.check_projection(projection, &declared).await? {
                    report.conflicts.push(FileConflict {
                        path: source.display().to_string(),
                        reason,
                    });
                    conflicted.insert(source.clone());
                    continue;
                }
            }
            if let Err(reason) = self.check_body_links(&body, &declared).await? {
                report.conflicts.push(FileConflict {
                    path: source.display().to_string(),
                    reason,
                });
                conflicted.insert(source.clone());
                continue;
            }
            let given_uid = projection
                .as_ref()
                .map(|p| p.uid.trim())
                .filter(|uid| !uid.is_empty());
            let existing = match given_uid {
                Some(given) => store::records::get(&self.store.pool, given).await?,
                None => None,
            };
            let still_on_disk = |uid: &str| {
                written_before
                    .iter()
                    .any(|(path, desired)| desired.uid == uid && disk.contains_key(path))
            };
            if let Some(row) = existing.filter(|row| {
                row.organ_uid.as_deref() == Some(organ_uid)
                    && row.file_origin.as_deref() == origin
                    && !still_on_disk(&row.uid)
            }) {
                if row.head != *stem {
                    self.act(
                        Action::EditRecordText {
                            target: row.uid.clone(),
                            head: Some(stem.clone()),
                            body: None,
                        },
                        None,
                    )
                    .await?;
                    report.updated_from_disk.push(row.uid.clone());
                }
                let remembered = written_before
                    .values()
                    .find(|desired| desired.uid == row.uid)
                    .cloned();
                state.known.retain(|_, known| known.uid != row.uid);
                for path in &paths {
                    state.known.insert(
                        path.clone(),
                        KnownFile {
                            uid: row.uid.clone(),
                            body: remembered
                                .as_ref()
                                .map(|d| d.text.clone())
                                .unwrap_or_default(),
                            prelude: remembered.as_ref().and_then(|d| d.prelude.clone()),
                            missing_ticks: 0,
                        },
                    );
                }
                continue;
            }
            let uid = if let Some(given) = given_uid {
                match store::records::create_with_uid(
                    &self.store.pool,
                    store::records::NewRecord {
                        slug: None,
                        kind: nucleus::RecordKind::Plain,
                        head: &stem,
                        body: &body,
                        quantity: store::exact::zero(),
                    },
                    given,
                )
                .await
                {
                    Ok(row) => row.uid,
                    Err(err) => {
                        report.conflicts.push(FileConflict {
                            path: source.display().to_string(),
                            reason: format!("{err}"),
                        });
                        conflicted.insert(source.clone());
                        continue;
                    }
                }
            } else if let Some(origin) = origin {
                let outcome = self.act(
                    Action::CreateRecordDraft {
                        draft: crate::record_creation::Draft {
                            head: stem.clone(),
                            body,
                            file_origin: Some(origin.to_owned()),
                            ..Default::default()
                        },
                    },
                    None,
                ).await?;
                let Some(uid) = outcome.created else { continue };
                uid
            } else {
                let outcome = self
                    .act(
                        Action::CreateRecord {
                            slug: None,
                            kind: nucleus::RecordKind::Plain,
                            head: stem.clone(),
                            body: body.clone(),
                            quantity: 0.0,
                        },
                        None,
                    )
                    .await?;
                let Some(uid) = outcome.created else {
                    continue;
                };
                uid
            };
            if let Some(projection) = &projection {
                pending.push((uid.clone(), projection.clone(), source.clone()));
            }
            if let Some(row) = store::records::get(&self.store.pool, &uid).await? {
                if row.organ_uid.as_deref() != Some(organ_uid) {
                    store::records::set_organ_origin(&self.store.pool, &uid, Some(organ_uid))
                        .await?;
                }
            }
            report.created.push(uid.clone());
            for path in paths {
                let prelude = if path == source {
                    projection.as_ref().map(render_prelude_only)
                } else {
                    None
                };
                let body = disk.get(&path).cloned().unwrap_or_default();
                state.known.insert(
                    path.clone(),
                    KnownFile {
                        uid: uid.clone(),
                        body,
                        prelude,
                        missing_ticks: 0,
                    },
                );
            }
        }

        for (uid, projection, source) in pending {
            watch::pace(1).await;
            self.apply_projection(&uid, &projection).await?;
            self.apply_level(&uid, &projection, &source, &mut report)
                .await?;
        }

        let matched = self.selected_records(organ_uid, config.as_ref(), origin).await?;
        let mut owned = HashSet::new();
        if binding.is_none() {
            let all;
            let ownership_rows = if configured_filter(config.as_ref()).is_some()
                || config.as_ref().and_then(|v| v["protein"].as_str()).is_some()
            {
                all = self.selected_records(organ_uid, None, origin).await?;
                &all
            } else {
                &matched
            };
            for format in &formats {
                owned.extend(desired_paths(dir, ownership_rows, format.extension()).into_keys());
            }
        }
        let mut desired = HashMap::new();
        for format in &formats {
            desired.extend(self.desired_files(dir, &matched, *format).await?);
        }

        if binding.is_some() {
            let by_uid: HashMap<_, _> = state.known.iter()
                .map(|(path, known)| (known.uid.clone(), path.clone())).collect();
            desired = desired.into_iter().map(|(path, desired)| {
                (by_uid.get(&desired.uid).cloned().unwrap_or(path), desired)
            }).collect();
        }

        for entry in std::fs::read_dir(dir).map_err(EngineError::Io)? {
            let entry = entry.map_err(EngineError::Io)?;
            let path = entry.path();
            let ext = path.extension().and_then(|e| e.to_str());
            if conflicted.contains(&path) {
                continue;
            }
            if binding.is_some() && !state.known.contains_key(&path) {
                if desired.contains_key(&path) {
                    report.conflicts.push(FileConflict {
                        path: path.display().to_string(),
                        reason: "That filename is already in use".to_owned(),
                    });
                    conflicted.insert(path);
                }
                continue;
            }
            let configured = formats.iter().any(|f| ext == Some(f.extension()));
            if configured && !desired.contains_key(&path) {
                watch::pace(1).await;
                let keep = match (origin, state.known.get(&path)) {
                    (Some(origin), Some(known)) => store::records::routing(&self.store.pool, &known.uid)
                        .await?.is_some_and(|row| row.file_origin.as_deref() == Some(origin)),
                    _ => owned.contains(&path),
                };
                if keep {
                    report.conflicts.push(FileConflict {
                        path: path.display().to_string(),
                        reason: "this Record is not selected by this folder's filter — kept rather \
                                 than deleted".to_string(),
                    });
                } else {
                    std::fs::remove_file(&path).map_err(EngineError::Io)?;
                }
            } else if !configured
                && path.is_file()
                && matches!(
                    ext,
                    Some(MARKDOWN_EXTENSION) | Some(crate::lingua_file::LINGUA_EXTENSION)
                )
            {
                report.conflicts.push(FileConflict {
                    path: path.display().to_string(),
                    reason: "written in a format this folder no longer syncs — kept rather than \
                             deleted"
                        .to_string(),
                });
            }
        }
        state.known.retain(|path, _| {
            desired.contains_key(path) || pending_delete.contains(path) || owned.contains(path)
                || (binding.is_some() && path.is_file())
        });

        for (path, desired) in &desired {
            watch::pace(1).await;
            if pending_delete.contains(path) {
                continue;
            }
            if conflicted.contains(path) {
                continue;
            }
            let up_to_date = disk.contains_key(path)
                && state
                    .known
                    .get(path)
                    .is_some_and(|known| known.body == desired.text);
            if up_to_date {
                continue;
            }
            std::fs::write(path, &desired.text).map_err(EngineError::Io)?;
            report.written_to_disk.push(desired.uid.clone());
            state.known.insert(
                path.clone(),
                KnownFile {
                    uid: desired.uid.clone(),
                    body: desired.text.clone(),
                    prelude: desired.prelude.clone(),
                    missing_ticks: 0,
                },
            );
        }

        if let Some(key) = &baseline_key && state.saved != state.known {
            let mut tx = store::write_tx(&self.store.pool).await?;
            for (path, known) in &state.known {
                if state.saved.get(path) == Some(known) { continue; }
                store::file_sync_baselines::save_on(
                    &mut tx, organ_uid, key, &path.to_string_lossy(), &serde_json::to_string(known)?,
                ).await?;
            }
            for path in state.saved.keys().filter(|path| !state.known.contains_key(*path)) {
                store::sqlx::query("DELETE FROM file_sync_baseline WHERE organ_uid=? AND directory=? AND path=?")
                    .bind(organ_uid).bind(key).bind(path.to_string_lossy().as_ref()).execute(&mut *tx).await?;
            }
            tx.commit().await?;
            state.saved.clone_from(&state.known);
        }

        self.file_sync_conflicts
            .lock()
            .expect("file sync conflicts")
            .insert(origin.unwrap_or(organ_uid).to_string(), report.conflicts.clone());
        Ok(report)
    }

    #[allow(clippy::too_many_arguments, reason = "File sync passes source identity, edit state, and write policy separately")]
    async fn apply_file_edits(
        &self,
        uid: &str,
        paths: &[PathBuf],
        disk: &HashMap<PathBuf, String>,
        formats: &[FileFormat],
        state: &mut FileSyncState,
        report: &mut FileSyncReport,
        conflicted: &mut HashSet<PathBuf>,
    ) -> Result<(), EngineError> {
        let mut body: Option<String> = None;
        for path in paths {
            let Some(text) = disk.get(path) else { continue };
            let format = format_of(formats, path).unwrap_or(FileFormat::Markdown);
            let (projection, file_body) = match format {
                FileFormat::Markdown => (None, text.clone()),
                FileFormat::Lingua => match crate::lingua_file::parse_file(text) {
                    Ok(parsed) => parsed,
                    Err(err) => {
                        report.conflicts.push(FileConflict {
                            path: path.display().to_string(),
                            reason: err.to_string(),
                        });
                        conflicted.insert(path.clone());
                        continue;
                    }
                },
            };
            let Some(projection) = projection else {
                if body.is_none() {
                    body = Some(file_body);
                }
                if let Some(entry) = state.known.get_mut(path) {
                    entry.body = text.clone();
                    entry.missing_ticks = 0;
                }
                continue;
            };
            let known_prelude = state.known.get(path).and_then(|k| k.prelude.clone());
            let disk_prelude = render_prelude_only(&projection);
            if Some(&disk_prelude) != known_prelude.as_ref() {
                let only_level = known_prelude
                    .as_deref()
                    .is_some_and(|known| strip_level(known) == strip_level(&disk_prelude));
                if !only_level {
                    if let Err(reason) = self
                        .apply_prelude_edit(uid, &projection, known_prelude.as_deref())
                        .await?
                    {
                        report.conflicts.push(FileConflict {
                            path: path.display().to_string(),
                            reason,
                        });
                        conflicted.insert(path.clone());
                        continue;
                    }
                }
                self.apply_level(uid, &projection, path, report).await?;
            }
            if body.is_none() {
                body = Some(file_body);
            }
            if let Some(entry) = state.known.get_mut(path) {
                entry.body = text.clone();
                entry.prelude = Some(disk_prelude);
                entry.missing_ticks = 0;
            }
        }
        if let Some(body) = body {
            self.act(
                Action::EditRecordText {
                    target: uid.to_string(),
                    head: None,
                    body: Some(body),
                },
                None,
            )
            .await?;
            report.updated_from_disk.push(uid.to_string());
        }
        Ok(())
    }

    async fn apply_prelude_edit(
        &self,
        uid: &str,
        disk: &crate::lingua_file::Projection,
        known_prelude: Option<&str>,
    ) -> Result<Result<(), String>, EngineError> {
        if let Err(reason) = self.check_projection(disk, &HashSet::new()).await? {
            return Ok(Err(reason));
        }
        let known = match known_prelude {
            Some(text) => match crate::lingua_file::parse_prelude(text) {
                Ok(projection) => projection,
                Err(err) => {
                    return Ok(Err(format!(
                        "Lince could not read back the block it wrote for this file ({err}), so \
                         it cannot tell which lines you changed"
                    )));
                }
            },
            None => crate::lingua_file::Projection::default(),
        };

        fn tuple(line: &crate::lingua_file::Line) -> (String, Option<String>) {
            (
                line.predicate.clone(),
                line.object.as_ref().map(|link| link.uid.clone()),
            )
        }
        fn said(line: &crate::lingua_file::Line) -> (Option<String>, Option<String>) {
            (line.quantity.clone(), line.unit.clone())
        }

        let mut retract: Vec<&crate::lingua_file::Line> = Vec::new();
        let mut assert: Vec<&crate::lingua_file::Line> = Vec::new();
        for line in &disk.assertions {
            match known.assertions.iter().find(|k| tuple(k) == tuple(line)) {
                Some(existing) if said(existing) == said(line) => {}
                Some(existing) => {
                    retract.push(existing);
                    assert.push(line);
                }
                None => assert.push(line),
            }
        }
        for line in &known.assertions {
            if !disk.assertions.iter().any(|d| tuple(d) == tuple(line)) {
                retract.push(line);
            }
        }

        let identity_now = disk
            .assertions
            .iter()
            .find(|l| l.identity)
            .map(|l| l.predicate.clone());
        let identity_was = known
            .assertions
            .iter()
            .find(|l| l.identity)
            .map(|l| l.predicate.clone());

        if identity_now != identity_was {
            self.act(
                Action::SetIdentity {
                    subject: uid.to_string(),
                    predicate: None,
                },
                None,
            )
            .await?;
        }
        for line in retract {
            self.act(
                Action::RetractRecord {
                    subject: uid.to_string(),
                    predicate: line.predicate.clone(),
                    object: line.object.as_ref().map(|link| link.uid.clone()),
                },
                None,
            )
            .await?;
        }
        for line in assert {
            self.act(
                Action::AssertRecord {
                    subject: uid.to_string(),
                    predicate: line.predicate.clone(),
                    object: line.object.as_ref().map(|link| link.uid.clone()),
                    quantity: line.quantity.clone(),
                    unit: line.unit.clone(),
                },
                None,
            )
            .await?;
        }
        if identity_now != identity_was {
            if let Some(predicate) = identity_now {
                self.act(
                    Action::SetIdentity {
                        subject: uid.to_string(),
                        predicate: Some(predicate),
                    },
                    None,
                )
                .await?;
            }
        }
        Ok(Ok(()))
    }

    async fn apply_level(
        &self,
        uid: &str,
        projection: &crate::lingua_file::Projection,
        path: &Path,
        report: &mut FileSyncReport,
    ) -> Result<(), EngineError> {
        let Some((amount, unit)) = &projection.quantity else {
            return Ok(());
        };
        let Ok(target) = nucleus::DecimalValue::parse_inferred(amount.trim()) else {
            report.conflicts.push(FileConflict {
                path: path.display().to_string(),
                reason: format!(
                    "`{amount}` is not an exact decimal amount, so the level was left \
                                 as it was"
                ),
            });
            return Ok(());
        };
        if let Some(unit) = unit {
            match store::concepts::resolve(&self.store.pool, unit).await? {
                Some(_) => {
                    self.act(
                        Action::SetUnit {
                            target: uid.to_string(),
                            unit: Some(unit.clone()),
                        },
                        None,
                    )
                    .await?;
                }
                None => {
                    report.conflicts.push(FileConflict {
                        path: path.display().to_string(),
                        reason: format!(
                            "the unit @{unit} is not a Concept here, so the level kept \
                                         the unit it had"
                        ),
                    });
                }
            }
        }
        self.act(
            Action::SetQuantityExact {
                target: uid.to_string(),
                amount: target.to_string(),
            },
            None,
        )
        .await?;
        Ok(())
    }

    pub fn file_sync_conflicts(&self, organ_uid: &str) -> Vec<FileConflict> {
        self.file_sync_conflicts
            .lock()
            .expect("file sync conflicts")
            .get(organ_uid)
            .cloned()
            .unwrap_or_default()
    }

    pub fn file_sync_has_ticked(&self, organ_uid: &str) -> bool {
        self.file_sync_conflicts
            .lock()
            .expect("file sync conflicts")
            .contains_key(organ_uid)
    }
}

fn format_rank(formats: &[FileFormat], path: &Path) -> usize {
    format_of(formats, path)
        .and_then(|f| formats.iter().position(|c| *c == f))
        .unwrap_or(usize::MAX)
}

fn format_of(formats: &[FileFormat], path: &Path) -> Option<FileFormat> {
    let ext = path.extension().and_then(|e| e.to_str())?;
    formats.iter().copied().find(|f| f.extension() == ext)
}

fn strip_level(prelude: &str) -> String {
    prelude
        .lines()
        .filter(|line| !line.trim_start().starts_with("quantity:"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Clone)]
struct DesiredFile {
    uid: String,
    text: String,
    prelude: Option<String>,
}

impl Engine {
    async fn selected_records(
        &self,
        organ_uid: &str,
        config: Option<&serde_json::Value>,
        origin: Option<&str>,
    ) -> Result<Vec<store::records::RecordRow>, EngineError> {
        let origin_filter = protein::Predicate::FileOriginEq(
            origin.unwrap_or(nucleus::sync::PERSONAL_FILE_ORIGIN).to_owned(),
        );
        if let Some(uid) = config
            .and_then(|value| value.get("protein"))
            .and_then(serde_json::Value::as_str)
        {
            let mut query = self.file_sync_protein(uid).await?;
            query.filter.push(origin_filter);
            query
                .filter
                .push(protein::Predicate::OrganEq(organ_uid.to_string()));
            query.filter.push(protein::Predicate::Not(Box::new(
                protein::Predicate::SlugEq(store::organs::LOCAL_ORGAN_SLUG.into()),
            )));
            return Ok(protein::select_records(&self.store, &query, None).await?);
        }
        let mut filter = vec![origin_filter, protein::Predicate::OrganEq(organ_uid.to_string())];
        if let Some(extra) = configured_filter(config) {
            filter.push(extra);
        }
        let protein = protein::Protein {
            source: protein::Source::Record,
            filter,
            fields: None,
            include: Default::default(),
            aggregate: None,
            order: vec![],
            limit: None,
        };
        let mut matched = protein::matching_records(&self.store, &protein, None).await?;
        matched.retain(|row| {
            !matches!(
                row.slug.as_deref(),
                Some(store::organs::LOCAL_ORGAN_SLUG) | Some(store::cells::LOCAL_CELL_SLUG)
            )
        });
        Ok(matched)
    }

    fn reattach_written_files(
        &self,
        owned: &HashMap<PathBuf, DesiredFile>,
        disk: &HashMap<PathBuf, String>,
        state: &mut FileSyncState,
    ) {
        for (path, desired) in owned {
            if !disk.contains_key(path) || state.known.contains_key(path) {
                continue;
            }
            state.known.insert(
                path.clone(),
                KnownFile {
                    uid: desired.uid.clone(),
                    body: desired.text.clone(),
                    prelude: desired.prelude.clone(),
                    missing_ticks: 0,
                },
            );
        }
    }

    async fn desired_files(
        &self,
        dir: &Path,
        matched: &[store::records::RecordRow],
        format: FileFormat,
    ) -> Result<HashMap<PathBuf, DesiredFile>, EngineError> {
        let _prepare = nucleus::performance::Span::new("file-sync-export-prepare-await");
        let paths = desired_paths(dir, matched, format.extension());
        if format == FileFormat::Markdown {
            return Ok(paths
                .into_iter()
                .map(|(path, (uid, body))| {
                    (
                        path,
                        DesiredFile {
                            uid,
                            text: body,
                            prelude: None,
                        },
                    )
                })
                .collect());
        }

        let uids: Vec<String> = matched.iter().map(|r| r.uid.clone()).collect();
        let assertions = store::assertions::for_subjects(&self.store.pool, &uids).await?;
        let concept_uids = store::concepts::identities(&self.store.pool).await?;
        let mut object_uids: Vec<String> = assertions
            .iter()
            .filter_map(|a| a.object_uid.clone())
            .collect();
        object_uids.sort();
        object_uids.dedup();
        let heads = store::records::heads_for(&self.store.pool, &object_uids).await?;
        let linkable: Vec<(String, String)> = matched
            .iter()
            .filter(|row| !row.head.trim().is_empty())
            .map(|row| (row.head.clone(), row.uid.clone()))
            .collect();

        let mut by_subject: HashMap<&str, Vec<&store::assertions::ProjectedAssertion>> =
            HashMap::new();
        for row in &assertions {
            by_subject
                .entry(row.subject_uid.as_str())
                .or_default()
                .push(row);
        }
        let by_uid = {
            let _index = nucleus::performance::Span::new("file-sync-export-index");
            let mut index = HashMap::new();
            for record in matched {
                index.entry(record.uid.as_str()).or_insert(record);
            }
            index
        };

        let mut out = HashMap::new();
        for (path, (uid, body)) in paths {
            let Some(record) = by_uid.get(uid.as_str()).copied() else {
                continue;
            };
            let lines = by_subject
                .get(uid.as_str())
                .map(Vec::as_slice)
                .unwrap_or(&[])
                .iter()
                .map(|row| crate::lingua_file::Line {
                    predicate: if concept_uids.contains(&row.predicate_uid) {
                        row.predicate_uid.clone()
                    } else {
                        row.predicate.clone()
                    },
                    identity: record.identity_predicate_uid.as_deref()
                        == Some(row.predicate_uid.as_str()),
                    object: row
                        .object_uid
                        .as_ref()
                        .map(|object| crate::lingua_file::Link {
                            title: heads.get(object).cloned().unwrap_or_default(),
                            uid: object.clone(),
                        }),
                    quantity: row.quantity.map(crate::lingua_file::decimal_text),
                    unit: row
                        .unit_uid
                        .as_ref()
                        .filter(|unit| concept_uids.contains(unit.as_str()))
                        .cloned(),
                })
                .collect();
            let quantity = {
                let text = crate::lingua_file::decimal_text(record.quantity);
                if text == "0" {
                    None
                } else {
                    Some((
                        text,
                        record
                            .unit_uid
                            .as_ref()
                            .filter(|unit| concept_uids.contains(unit.as_str()))
                            .cloned(),
                    ))
                }
            };
            let projection = crate::lingua_file::Projection {
                uid: uid.clone(),
                assertions: lines,
                quantity,
            };
            let body = crate::body_links::link_first_mentions(&body, &linkable, &uid);
            out.insert(
                path,
                DesiredFile {
                    uid,
                    text: crate::lingua_file::render_file(&projection, &body),
                    prelude: Some(render_prelude_only(&projection)),
                },
            );
        }
        Ok(out)
    }

    async fn check_projection(
        &self,
        projection: &crate::lingua_file::Projection,
        pending: &HashSet<String>,
    ) -> Result<Result<(), String>, EngineError> {
        let _validation = nucleus::performance::Span::new("file-sync-link-validation-await");
        for line in &projection.assertions {
            if store::concepts::resolve(&self.store.pool, &line.predicate)
                .await?
                .is_none()
            {
                return Ok(Err(format!(
                    "@{} is not a Concept here — nothing was created, because a file must never \
                     invent meanings",
                    line.predicate
                )));
            }
            if let Some(unit) = &line.unit {
                if store::concepts::resolve(&self.store.pool, unit)
                    .await?
                    .is_none()
                {
                    return Ok(Err(format!("the unit @{unit} is not a Concept here")));
                }
            }
            if let Some(link) = &line.object {
                if !pending.contains(&link.uid)
                    && !store::records::exists(&self.store.pool, &link.uid).await?
                {
                    return Ok(Err(format!(
                        "[[{}|{}]] points at no Record here — a link is its uid, never its title, \
                         so nothing was retargeted by name",
                        link.title, link.uid
                    )));
                }
            }
        }
        Ok(Ok(()))
    }

    async fn check_body_links(
        &self,
        body: &str,
        pending: &HashSet<String>,
    ) -> Result<Result<(), String>, EngineError> {
        let _validation = nucleus::performance::Span::new("file-sync-link-validation-await");
        for mention in crate::body_links::mentions(body) {
            let Some(uid) = mention.uid else {
                continue;
            };
            if !pending.contains(&uid)
                && !store::records::exists(&self.store.pool, &uid).await?
            {
                return Ok(Err(format!(
                    "[[{}|{uid}]] in the body points at no Record here — a link is its uid, \
                     never its title, so nothing was retargeted by name",
                    mention.title
                )));
            }
        }
        Ok(Ok(()))
    }

    async fn apply_projection(
        &self,
        uid: &str,
        projection: &crate::lingua_file::Projection,
    ) -> Result<(), EngineError> {
        for line in &projection.assertions {
            self.act(
                Action::AssertRecord {
                    subject: uid.to_string(),
                    predicate: line.predicate.clone(),
                    object: line.object.as_ref().map(|link| link.uid.clone()),
                    quantity: line.quantity.clone(),
                    unit: line.unit.clone(),
                },
                None,
            )
            .await?;
            if line.identity {
                self.act(
                    Action::SetIdentity {
                        subject: uid.to_string(),
                        predicate: Some(line.predicate.clone()),
                    },
                    None,
                )
                .await?;
            }
        }
        Ok(())
    }
}

fn render_prelude_only(projection: &crate::lingua_file::Projection) -> String {
    let whole = crate::lingua_file::render_file(projection, "");
    let (prelude, _) = crate::lingua_file::split(&whole);
    prelude.unwrap_or_default().to_string()
}

fn configured_formats(config: Option<&serde_json::Value>) -> Vec<FileFormat> {
    let mut out: Vec<FileFormat> = Vec::new();
    if let Some(list) = config
        .and_then(|value| value.get("formats"))
        .and_then(|value| value.as_array())
    {
        for value in list {
            if let Some(format) = value.as_str().and_then(FileFormat::parse) {
                if !out.contains(&format) {
                    out.push(format);
                }
            }
        }
    }
    if let Some(format) = config
        .and_then(|value| value.get("format"))
        .and_then(|value| value.as_str())
        .and_then(FileFormat::parse)
    {
        if !out.contains(&format) {
            out.push(format);
        }
    }
    if out.is_empty() {
        out.push(FileFormat::Markdown);
    }
    out
}

async fn scan_disk(dir: &Path, extension: &'static str, recursive: bool) -> Result<HashMap<PathBuf, String>, EngineError> {
    let root = dir.to_owned();
    tokio::task::spawn_blocking(move || read_directory(root, extension, recursive)).await
        .map_err(|error| std::io::Error::other(error.to_string()))?
}

fn read_directory(root: PathBuf, extension: &str, recursive: bool) -> Result<HashMap<PathBuf, String>, EngineError> {
    let mut out = HashMap::new();
    let mut pending = vec![root];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(directory)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            if recursive && kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() && path.extension().and_then(|e| e.to_str()) == Some(extension) {
                let body = std::fs::read_to_string(&path)?;
                out.insert(path, body);
            }
        }
    }
    Ok(out)
}

fn desired_paths(
    dir: &Path,
    matched: &[store::records::RecordRow],
    extension: &str,
) -> HashMap<PathBuf, (String, String)> {
    let mut stem_counts: HashMap<String, usize> = HashMap::new();
    for r in matched {
        *stem_counts.entry(file_stem(&r.head, &r.uid)).or_default() += 1;
    }
    let mut out = HashMap::new();
    for r in matched {
        let mut stem = file_stem(&r.head, &r.uid);
        if stem_counts.get(&stem).copied().unwrap_or(0) > 1 {
            stem = format!("{stem} -- {}", r.uid);
        }
        let path = dir.join(format!("{stem}.{extension}"));
        out.insert(path, (r.uid.clone(), r.body.clone()));
    }
    out
}

fn file_stem(head: &str, uid: &str) -> String {
    let sanitized = sanitize_file_stem(head);
    if sanitized.is_empty() {
        format!("record-{uid}")
    } else {
        sanitized
    }
}

fn sanitize_file_stem(value: &str) -> String {
    let mut output = String::new();
    let mut last_was_space = false;
    for ch in value.chars() {
        let next = match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            ch if ch.is_control() => ' ',
            ch => ch,
        };
        if next.is_whitespace() {
            if !last_was_space {
                output.push(' ');
            }
            last_was_space = true;
        } else {
            output.push(next);
            last_was_space = false;
        }
    }
    output.trim_matches([' ', '.']).to_string()
}

pub fn spawn_watch(
    engine: std::sync::Arc<Engine>,
    dir: PathBuf,
    organ_uid: String,
    interval: std::time::Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(watch::run(engine, dir, organ_uid, interval, None, std::future::pending::<()>()))
}

pub const DEFAULT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

pub fn default_interval_secs() -> u64 { DEFAULT_INTERVAL.as_secs() }

fn configured_interval(config: &serde_json::Value) -> std::time::Duration {
    std::time::Duration::from_secs(config["interval_secs"].as_u64().unwrap_or_else(default_interval_secs).clamp(1, 86400))
}

pub async fn spawn_configured_watchers(
    engine: std::sync::Arc<Engine>,
) -> Result<Vec<tokio::task::JoinHandle<()>>, EngineError> {
    let organs = configured_organs(&engine).await?;
    let mut handles = Vec::new();
    for (organ, raw) in organs {
        if let Some((path, interval)) = desired_watch(Some(serde_json::from_str(&raw)?)) {
            handles.push(spawn_watch(engine.clone(), path, organ, interval));
        }
    }
    Ok(handles)
}

fn desired_watch(config: Option<serde_json::Value>) -> Option<(PathBuf, std::time::Duration)> {
    let config = config?;
    let enabled = config
        .get("enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let path = config.get("path").and_then(|v| v.as_str()).unwrap_or("");
    (enabled && !path.trim().is_empty()).then(|| (PathBuf::from(path), configured_interval(&config)))
}

fn configured_filter(config: Option<&serde_json::Value>) -> Option<protein::Predicate> {
    let raw = config?.get("filter")?;
    if raw.is_null() || raw.as_str().map(str::trim).is_some_and(str::is_empty) {
        return None;
    }
    let value = match raw.as_str() {
        Some(text) => serde_json::from_str::<serde_json::Value>(text).ok()?,
        None => raw.clone(),
    };
    serde_json::from_value::<protein::Predicate>(value).ok()
}

pub fn unreadable_filter(config: Option<&serde_json::Value>) -> Option<String> {
    let raw = config?.get("filter")?;
    if raw.is_null() || raw.as_str().map(str::trim).is_some_and(str::is_empty) {
        return None;
    }
    if configured_filter(config).is_some() {
        return None;
    }
    Some(match raw.as_str() {
        Some(text) => text.to_string(),
        None => raw.to_string(),
    })
}

struct OrganWatch {
    settings: (PathBuf, std::time::Duration),
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}

impl OrganWatch {
    async fn stop(self) {
        let _ = self.stop.send(());
        let _ = self.task.await;
    }
}

async fn reconcile_one(
    engine: &std::sync::Arc<Engine>,
    organ_uid: &str,
    running: &mut HashMap<String, OrganWatch>,
) -> Result<(), EngineError> {
    let config = store::records::get_extension(&engine.store.pool, organ_uid, "lince.file_sync").await?;
    let desired = desired_watch(config);
    if running.get(organ_uid).is_some_and(|worker| Some(&worker.settings) == desired.as_ref() && !worker.task.is_finished()) {
        return Ok(());
    }
    if let Some(worker) = running.remove(organ_uid) {
        worker.stop().await;
    }
    if let Some(settings) = desired {
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(watch::run(engine.clone(), settings.0.clone(), organ_uid.to_owned(), settings.1, None, stopped));
        running.insert(organ_uid.to_owned(), OrganWatch { settings, stop, task });
    }
    Ok(())
}

async fn configured_organs(engine: &Engine) -> Result<Vec<(String, String)>, EngineError> {
    Ok(store::sqlx::query_as(
        "SELECT e.record_uid, e.fds FROM record_extension e JOIN record r ON r.uid=e.record_uid
         WHERE e.namespace='lince.file_sync' AND r.kind='organ' AND r.deleted_at IS NULL"
    ).fetch_all(&engine.store.pool).await?)
}

async fn reconcile_all(
    engine: &std::sync::Arc<Engine>,
    running: &mut HashMap<String, OrganWatch>,
) -> Result<(), EngineError> {
    let organs = configured_organs(engine).await?;
    let seen: HashSet<_> = organs.iter().map(|(uid, _)| uid.clone()).collect();
    for (uid, _) in &organs {
        reconcile_one(engine, uid, running).await?;
    }
    let vanished: Vec<String> = running
        .keys()
        .filter(|uid| !seen.contains(*uid))
        .cloned()
        .collect();
    for uid in vanished {
        if let Some(worker) = running.remove(&uid) {
            worker.stop().await;
        }
    }
    Ok(())
}

fn fact_may_touch_file_sync(fact: &nucleus::Fact) -> bool {
    fact.payload
        .as_deref()
        .is_some_and(|p| p.contains("lince.file_sync"))
}

pub fn spawn_supervisor(engine: std::sync::Arc<Engine>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut running: HashMap<String, OrganWatch> = HashMap::new();
        let mut directories = HashMap::new();
        let mut bus = engine.subscribe();
        let _ = reconcile_all(&engine, &mut running).await;
        let _ = directory::reconcile(&engine, &mut directories).await;
        loop {
            match bus.recv().await {
                Ok(fact) => {
                    if fact_may_touch_file_sync(&fact) {
                        let _ = directory::reconcile(&engine, &mut directories).await;
                    }
                    let should_reconcile =
                        fact_may_touch_file_sync(&fact) || running.contains_key(&fact.record_uid);
                    if should_reconcile {
                        let _ = reconcile_one(&engine, &fact.record_uid, &mut running).await;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    let _ = reconcile_all(&engine, &mut running).await;
                    let _ = directory::reconcile(&engine, &mut directories).await;
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    })
}
