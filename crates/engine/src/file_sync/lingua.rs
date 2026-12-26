mod automation;
mod habits;

use super::*;
use crate::commands::Language;
use ::lingua::{self, ProjectedAssertion, ProjectedRecord, grammar::grammar as ast};
use automation::Automation;
use std::borrow::Cow;

#[derive(Debug, Default)]
pub(super) struct State {
    files: HashMap<PathBuf, Document>,
    loaded: bool,
    pub(super) disk_only: bool,
    unsaved: HashSet<PathBuf>,
}

impl State {
    fn already_checked(&self, path: &Path, document: &Document) -> bool {
        self.disk_only
            && !self.unsaved.contains(path)
            && self
                .files
                .get(path)
                .is_some_and(|known| known.missing == 0 && known.source == document.source)
    }

    pub(super) fn pending_deletion(&self) -> bool {
        self.files.values().any(|document| document.missing == 1)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Document {
    source: String,
    identified: String,
    records: Vec<ProjectedRecord>,
    extensions: Vec<lingua::ProjectedExtension>,
    automation: Automation,
    #[serde(skip)]
    missing: u32,
}

fn invalid(error: impl std::fmt::Display) -> EngineError {
    EngineError::Consequence(error.to_string())
}

fn conflict(report: &mut FileSyncReport, path: &Path, error: impl std::fmt::Display) {
    report.conflicts.push(FileConflict {
        path: path.display().to_string(),
        reason: error.to_string(),
    });
}

fn normalized_decimal(text: &str) -> Result<String, EngineError> {
    let value = nucleus::DecimalValue::parse_inferred(text).map_err(invalid)?;
    Ok((0..=value.scale())
        .find_map(|scale| value.rescale(scale))
        .unwrap_or(value)
        .to_string())
}

fn normalize(record: &mut ProjectedRecord) -> Result<(), EngineError> {
    if !record.body.is_empty() && !record.body.ends_with('\n') {
        record.body.push('\n');
    }
    if let Some((value, _)) = &mut record.quantity {
        *value = normalized_decimal(value)?;
    }
    for assertion in &mut record.assertions {
        if let Some(value) = &mut assertion.quantity {
            *value = normalized_decimal(value)?;
        }
    }
    record.assertions.sort_by_key(|value| {
        format!(
            "{}:{:?}:{:?}",
            value.predicate, value.object_uid, value.object_uri
        )
    });
    Ok(())
}

impl Engine {
    async fn remember_lingua_source(
        &self,
        path: &Path,
        document: &Document,
        scope: Option<(&str, &str)>,
    ) -> Result<(), EngineError> {
        let uri = lince_resources::Reference::path(path)
            .map_err(invalid)?
            .target;
        let hash = lince_resources::fingerprint(document.source.as_bytes());
        let mut tx = store::write_tx(&self.store.pool).await?;
        for record in &document.records {
            store::source_locations::remember_on(&mut tx, &record.uid, &record.uid, &uri, &hash)
                .await?;
        }
        if let Some((organ, directory)) = scope {
            store::file_sync_baselines::save_on(
                &mut tx,
                organ,
                directory,
                &path.to_string_lossy(),
                &serde_json::to_string(document)?,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub fn import_lingua_directory<'a>(
        &'a self,
        directory: &'a Path,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<FileSyncReport, EngineError>> + Send + 'a>,
    > {
        Box::pin(async move {
            let organ = store::organs::local(&self.store.pool)
                .await?
                .ok_or_else(|| invalid("Lingua import requires a local Organ"))?;
            self.lingua_sync_pass(directory, &organ.uid, None, &mut State::default(), None)
                .await
        })
    }

    async fn read_lingua_document(
        &self,
        source: &str,
        known: Option<&Document>,
    ) -> Result<Document, EngineError> {
        let original = lingua::parse(source).map_err(invalid)?;
        let (identified, _) = lingua::ensure_uids(source).map_err(invalid)?;
        let mut document = lingua::parse(&identified).map_err(invalid)?;
        let original_count = original.declarations.len();
        for (index, declaration) in document.declarations.iter_mut().enumerate() {
            let ast::Declaration::Record(record) = declaration else {
                continue;
            };
            let ast::Declaration::Record(original) = &original.declarations[index] else {
                unreachable!()
            };
            if original.opening.uid().is_none() {
                let previous = known.and_then(|known| {
                    known.records.iter().find(|previous| {
                        previous.slug.as_deref() == record.header.subject.slug()
                            && (previous.slug.is_some() || previous.head == record.title.value())
                    })
                });
                let previous = previous.or_else(|| {
                    known
                        .filter(|known| known.records.len() == original_count)
                        .and_then(|known| known.records.get(index))
                });
                let existing = match record.header.subject.slug() {
                    Some(slug) => store::records::resolve(&self.store.pool, slug).await?,
                    None => None,
                };
                if let Some(uid) = previous
                    .map(|record| record.uid.clone())
                    .or_else(|| existing.map(|row| row.uid))
                {
                    record.opening = ast::RecordOpening::identified(uid.clone());
                    record.closing = ast::RecordClosing::identified(uid);
                }
            }
        }
        let mut projected = lingua::project(&document).map_err(invalid)?;
        if projected.extensions.iter().any(|ext| matches!(ext.namespace.as_str(), nucleus::canvas::declaration::NAMESPACE | nucleus::canvas::declaration::PART_NAMESPACE)) {
            return Err(invalid("Workspace definitions are managed by the local desktop."));
        }
        projected.extensions.sort_by(|left, right| {
            (&left.target_slug, &left.namespace).cmp(&(&right.target_slug, &right.namespace))
        });
        let record_validation =
            nucleus::performance::Span::new("file-sync-lingua-record-validation");
        let work = serde_json::json!({});
        for record in &mut projected.records {
            nucleus::performance::add("file-sync-lingua-validation-records", 1);
            normalize(record)?;
            record.command_source().map_err(invalid)?;
            let (quantity, _) = record
                .quantity
                .as_ref()
                .ok_or_else(|| invalid("A synchronized Record needs a quantity"))?;
            crate::record_creation::DraftFields {
                uid: &record.uid,
                head: &record.head,
                body: &record.body,
                slug: record.slug.as_deref(),
                quantity,
                assertions: record.assertions.iter().map(|assertion| {
                    crate::record_creation::AssertionFields {
                        predicate: &assertion.predicate,
                        object: assertion
                            .object_uri
                            .as_deref()
                            .or(assertion.object_slug.as_deref()),
                        quantity: assertion.quantity.as_deref(),
                        unit: assertion.unit.as_deref(),
                    }
                }),
                work: &work,
            }
            .validate_file()?;
        }
        drop(record_validation);
        let mut automation = Automation {
            frequencies: projected.frequencies,
            rules: projected.rules,
        };
        automation.normalize()?;
        Ok(Document {
            automation,
            source: source.into(),
            identified: lingua::format(&document),
            records: projected.records,
            extensions: projected.extensions,
            missing: 0,
        })
    }

    async fn lingua_record(&self, uid: &str) -> Result<Option<ProjectedRecord>, EngineError> {
        Ok(self.lingua_records(&[uid]).await?.remove(uid))
    }

    async fn lingua_records(
        &self,
        uids: &[&str],
    ) -> Result<HashMap<String, ProjectedRecord>, EngineError> {
        let pool = &self.store.pool;
        let mut projected = HashMap::new();
        for batch in uids.chunks(128) {
            super::watch::pace(batch.len()).await;
            let rows = store::records::get_many(pool, batch).await?;
            let subjects: Vec<_> = rows.iter().map(|row| row.uid.clone()).collect();
            let links = store::assertions::for_subjects(pool, &subjects).await?;
            let targets: Vec<_> = links
                .iter()
                .filter_map(|a| a.object_uid.as_deref())
                .collect();
            let object_slugs = store::records::live_slugs_for(pool, &targets).await?;
            let units: HashSet<_> = links
                .iter()
                .filter_map(|a| a.unit_uid.as_deref())
                .chain(rows.iter().filter_map(|r| r.unit_uid.as_deref()))
                .collect();
            let concepts: HashMap<String, String> = if units.is_empty() {
                HashMap::new()
            } else {
                store::sqlx::query_as("SELECT uid, canonical_name FROM concept WHERE uid IN (SELECT value FROM json_each(?))")
                    .bind(serde_json::to_string(&units)?).fetch_all(pool).await?.into_iter().collect()
            };
            let mut by_subject = HashMap::<_, Vec<_>>::new();
            for link in links {
                by_subject
                    .entry(link.subject_uid.clone())
                    .or_default()
                    .push(link);
            }
            for row in rows {
                let source_assertions = by_subject.remove(&row.uid).unwrap_or_default();
                let mut assertions = Vec::with_capacity(source_assertions.len());
                for assertion in source_assertions {
                    let object_slug = match &assertion.object_uid {
                        Some(uid) => Some(object_slugs.get(uid).cloned().ok_or_else(|| {
                            invalid(
                                "A linked Record needs a slug before it can be written in Lingua",
                            )
                        })?),
                        None => None,
                    };
                    assertions.push(ProjectedAssertion {
                        object_uri: assertion.object_uri,
                        predicate: assertion.predicate,
                        identity: row.identity_predicate_uid.as_deref()
                            == Some(&assertion.predicate_uid),
                        object_slug,
                        object_uid: assertion.object_uid,
                        quantity: assertion.quantity.map(|quantity| quantity.to_string()),
                        unit: assertion
                            .unit_uid
                            .as_ref()
                            .and_then(|uid| concepts.get(uid).cloned()),
                    });
                }
                let body = crate::commands::fenced_body(&self.store, &row, &assertions)
                    .await?
                    .unwrap_or(row.body);
                let mut record = ProjectedRecord {
                    uid: row.uid,
                    slug: row.slug,
                    head: row.head,
                    body,
                    quantity: Some((
                        row.quantity.to_string(),
                        row.unit_uid
                            .as_ref()
                            .and_then(|uid| concepts.get(uid).cloned()),
                    )),
                    assertions,
                };
                normalize(&mut record)?;
                projected.insert(record.uid.clone(), record);
            }
        }
        Ok(projected)
    }

    async fn lingua_extensions(
        &self,
        records: &[ProjectedRecord],
    ) -> Result<Vec<lingua::ProjectedExtension>, EngineError> {
        let mut extensions = Vec::new();
        for batch in records.chunks(256) {
            let slugs: HashMap<_, _> = batch
                .iter()
                .filter_map(|record| Some((record.uid.as_str(), record.slug.as_deref()?)))
                .collect();
            if slugs.is_empty() {
                continue;
            }
            let ids: Vec<_> = slugs.keys().copied().collect();
            let values: Vec<(String, String, String)> = store::sqlx::query_as(
                "SELECT record_uid, namespace, fds FROM record_extension
                 WHERE record_uid IN (SELECT value FROM json_each(?))",
            )
            .bind(serde_json::to_string(&ids)?)
            .fetch_all(&self.store.pool)
            .await?;
            for (uid, namespace, raw) in values {
                if shared_extension(&namespace) {
                    extensions.push(lingua::ProjectedExtension {
                        target_slug: slugs[uid.as_str()].to_owned(),
                        target_uid: Some(uid),
                        namespace,
                        fields: serde_json::from_str(&raw)?,
                    });
                }
            }
        }
        extensions.sort_by(|left, right| {
            (&left.target_slug, &left.namespace).cmp(&(&right.target_slug, &right.namespace))
        });
        Ok(extensions)
    }

    async fn create_synced_record(
        &self,
        record: &ProjectedRecord,
        origin: Option<&str>,
    ) -> Result<(), EngineError> {
        let script = record.command_source().map_err(invalid)?;
        let draft = crate::record_creation::Draft {
            uid: record.uid.clone(),
            head: record.head.clone(),
            body: script.unwrap_or(&record.body).to_owned(),
            slug: record.slug.clone(),
            quantity: record
                .quantity
                .as_ref()
                .ok_or_else(|| invalid("A synchronized Record needs a quantity"))?
                .0
                .clone(),
            file_origin: origin.map(str::to_owned),
            ..Default::default()
        };
        if script.is_some() {
            self.create_record_draft_kind(
                draft,
                nucleus::RecordKind::Command,
                Some(Language::Lingua),
                None,
                nucleus::execution::now(),
            )
            .await?;
        } else {
            self.act(Action::CreateRecordDraft { draft }, None).await?;
        }
        Ok(())
    }

    async fn apply_lingua_record(
        &self,
        record: &ProjectedRecord,
        preserve_quantity: bool,
    ) -> Result<bool, EngineError> {
        if store::karma::frequencies::get_handle(&self.store.pool, &record.uid)
            .await?
            .is_some()
        {
            return Ok(false);
        }
        let previous = self.lingua_record(&record.uid).await?;
        if previous.as_ref() == Some(record) {
            return Ok(false);
        }
        let created = previous.is_none();
        let (quantity, unit) = record
            .quantity
            .as_ref()
            .ok_or_else(|| invalid("A synchronized Record needs a quantity"))?;
        let mut meanings = HashMap::new();
        for name in record
            .assertions
            .iter()
            .map(|a| &a.predicate)
            .chain(record.assertions.iter().filter_map(|a| a.unit.as_ref()))
            .chain(unit.iter())
        {
            let concept =
                match store::vocabulary::resolve_file_meaning(&self.store.pool, name, &record.uid)
                    .await?
                {
                    Some(concept) => concept,
                    None => self
                        .act(
                            Action::CreateConcept {
                                lingua: store::linguas::LOCAL_UID.into(),
                                name: name.clone(),
                                parents: vec![],
                            },
                            None,
                        )
                        .await?
                        .created
                        .ok_or_else(|| invalid("Unable to save the selected meaning"))?,
                };
            store::sqlx::query(
                "INSERT OR IGNORE INTO concept(uid,canonical_name,created_at) VALUES(?,?,?)",
            )
            .bind(&concept)
            .bind(format!("concept:{concept}"))
            .bind(nucleus::execution::now().to_rfc3339())
            .execute(&self.store.pool)
            .await?;
            meanings.insert(name.clone(), concept);
        }
        if created {
            self.create_synced_record(record, None).await?;
        } else {
            let previous = previous
                .as_ref()
                .expect("only existing Records reach the update branch");
            let body = record
                .command_source()
                .map_err(invalid)?
                .unwrap_or(&record.body);
            let old_body = previous
                .command_source()
                .map_err(invalid)?
                .unwrap_or(&previous.body);
            if previous.head != record.head || old_body != body {
                self.act(
                    Action::EditRecordText {
                        target: record.uid.clone(),
                        head: Some(record.head.clone()),
                        body: Some(body.to_owned()),
                    },
                    None,
                )
                .await?;
            }
            if previous.slug != record.slug {
                self.act(
                    Action::SetSlug {
                        target: record.uid.clone(),
                        slug: record.slug.clone(),
                    },
                    None,
                )
                .await?;
            }
        }
        if previous
            .as_ref()
            .and_then(|p| p.quantity.as_ref())
            .map(|q| &q.1)
            != Some(unit)
        {
            self.act(
                Action::SetUnit {
                    target: record.uid.clone(),
                    unit: unit.as_ref().and_then(|name| meanings.get(name).cloned()),
                },
                None,
            )
            .await?;
        }
        if !preserve_quantity
            && previous
                .as_ref()
                .and_then(|p| p.quantity.as_ref())
                .map(|q| &q.0)
                != Some(quantity)
        {
            self.act(
                Action::SetQuantityExact {
                    target: record.uid.clone(),
                    amount: quantity.clone(),
                },
                None,
            )
            .await?;
        }
        let old_assertions = previous
            .as_ref()
            .map(|r| r.assertions.as_slice())
            .unwrap_or_default();
        if old_assertions != record.assertions {
            self.act(
                Action::SetIdentity {
                    subject: record.uid.clone(),
                    predicate: None,
                },
                None,
            )
            .await?;
            for old in old_assertions
                .iter()
                .filter(|old| !record.assertions.contains(old))
            {
                self.act(
                    Action::RetractRecord {
                        subject: record.uid.clone(),
                        predicate: store::vocabulary::resolve_file_meaning(
                            &self.store.pool,
                            &old.predicate,
                            &record.uid,
                        )
                        .await?
                        .ok_or_else(|| invalid("The previously selected meaning is unavailable"))?,
                        object: old.object_uri.clone().or_else(|| old.object_uid.clone()),
                    },
                    None,
                )
                .await?;
            }
            for assertion in record
                .assertions
                .iter()
                .filter(|a| !old_assertions.contains(a))
            {
                self.act(
                    Action::AssertRecord {
                        subject: record.uid.clone(),
                        predicate: meanings[&assertion.predicate].clone(),
                        object: assertion
                            .object_uri
                            .clone()
                            .or_else(|| assertion.object_uid.clone()),
                        quantity: assertion.quantity.clone(),
                        unit: assertion
                            .unit
                            .as_ref()
                            .and_then(|name| meanings.get(name).cloned()),
                    },
                    None,
                )
                .await?;
            }
            if let Some(identity) = record.assertions.iter().find(|a| a.identity) {
                self.act(
                    Action::SetIdentity {
                        subject: record.uid.clone(),
                        predicate: Some(meanings[&identity.predicate].clone()),
                    },
                    None,
                )
                .await?;
            }
        }
        Ok(created)
    }

    async fn check_lingua_acceptance(
        &self,
        document: &Document,
        known: Option<&Document>,
        scoped: bool,
        created: Option<&HashMap<String, ProjectedRecord>>,
    ) -> Result<(), EngineError> {
        if !scoped {
            return Ok(());
        }
        let ids: Vec<_> = document
            .records
            .iter()
            .map(|record| record.uid.as_str())
            .collect();
        let frequencies: Vec<String> = store::sqlx::query_scalar(
            "SELECT record_uid FROM karma_frequency WHERE record_uid IN (SELECT value FROM json_each(?))"
        ).bind(serde_json::to_string(&ids)?).fetch_all(&self.store.pool).await?;
        let frequencies: HashSet<_> = frequencies.into_iter().collect();
        let current = self.lingua_records(&ids).await?;
        for record in &document.records {
            if frequencies.contains(&record.uid) {
                continue;
            }
            if let Some(current) = current.get(&record.uid) {
                let previous = known
                    .and_then(|known| {
                        known
                            .records
                            .iter()
                            .find(|previous| previous.uid == record.uid)
                    })
                    .or_else(|| created.and_then(|created| created.get(&record.uid)));
                if current != record && Some(current) != previous {
                    return Err(invalid(
                        "The file and Record changed before acceptance; resolve the conflict before syncing",
                    ));
                }
            }
        }
        if let Some(known) = known {
            let current = self.lingua_extensions(&known.records).await?;
            if current != known.extensions && current != document.extensions {
                return Err(invalid(
                    "The file and Record metadata changed before acceptance; resolve the conflict before syncing",
                ));
            }
        } else {
            for extension in &document.extensions {
                if let Some(current) = store::records::get_extension(
                    &self.store.pool,
                    extension
                        .target_uid
                        .as_deref()
                        .ok_or_else(|| invalid("Missing metadata target"))?,
                    &extension.namespace,
                )
                .await?
                    && current != extension.fields
                {
                    return Err(invalid(
                        "Record metadata has no accepted baseline; resolve the conflict before syncing",
                    ));
                }
            }
        }
        let current = self.current_lingua_automation(document).await?;
        if current.frequencies.iter().any(|value| {
            !document.automation.frequencies.contains(value)
                && !document
                    .records
                    .iter()
                    .any(|record| record.uid == value.uid)
                && known.is_none_or(|known| !known.automation.frequencies.contains(value))
        }) || current.rules.iter().any(|value| {
            !document.automation.rules.contains(value)
                && known.is_none_or(|known| !known.automation.rules.contains(value))
        }) {
            return Err(invalid(
                "The file and Karma changed before acceptance; resolve the conflict before syncing",
            ));
        }
        Ok(())
    }

    pub(super) async fn lingua_sync_pass(
        &self,
        dir: &Path,
        organ: &str,
        config: Option<&serde_json::Value>,
        state: &mut State,
        binding: Option<&super::DirectorySync>,
    ) -> Result<FileSyncReport, EngineError> {
        let mut report = FileSyncReport::default();
        self.check_workspace_root(dir)?;
        let directory = std::fs::canonicalize(dir)?;
        let dir = directory.as_path();
        let directory_key = binding
            .map(super::DirectorySync::baseline_key)
            .unwrap_or_else(|| directory.to_string_lossy().into_owned());
        let origin = binding.map(|item| item.uid.as_str());
        let scope = config.map(|_| (organ, directory_key.as_ref()));
        if scope.is_some() && !state.loaded {
            for (path, raw) in
                store::file_sync_baselines::load(&self.store.pool, organ, &directory_key).await?
            {
                let document = serde_json::from_str(&raw)?;
                state.files.insert(PathBuf::from(path), document);
            }
            state.loaded = true;
        }
        let disk = scan_disk(dir, "lingua", binding.is_some()).await?;
        let mut documents = std::collections::BTreeMap::new();
        let mut paths: Vec<_> = disk.keys().cloned().collect();
        paths.sort();
        for path in &paths {
            let known = state.files.get(path);
            let parsed = match known.filter(|known| known.source == disk[path]) {
                Some(known) => Ok(Document {
                    missing: 0,
                    ..known.clone()
                }),
                None => self.read_lingua_document(&disk[path], known).await,
            };
            match parsed {
                Ok(document) => {
                    if scope.is_some()
                        && !state.files.contains_key(path)
                        && !document.records.is_empty()
                    {
                        let uri = lince_resources::Reference::path(path)
                            .map_err(invalid)?
                            .target;
                        let hash = lince_resources::fingerprint(document.source.as_bytes());
                        let mut accepted = true;
                        for record in &document.records {
                            if !store::source_locations::accepted(
                                &self.store.pool,
                                &record.uid,
                                &uri,
                                &hash,
                            )
                            .await?
                            {
                                accepted = false;
                                break;
                            }
                        }
                        if accepted {
                            state.files.insert(path.clone(), document.clone());
                            state.unsaved.insert(path.clone());
                        }
                    }
                    documents.insert(path.clone(), document);
                }
                Err(error) => conflict(&mut report, path, error),
            }
        }
        let input_preparation =
            nucleus::performance::Span::new("file-sync-lingua-input-preparation-await");
        let mut references = HashSet::new();
        for document in documents.values() {
            for record in &document.records {
                references.extend(record.slug.iter().cloned());
                references.extend(
                    record
                        .assertions
                        .iter()
                        .filter_map(|a| a.object_slug.clone()),
                );
            }
            references.extend(document.extensions.iter().map(|e| e.target_slug.clone()));
            references.extend(
                document
                    .automation
                    .frequencies
                    .iter()
                    .map(|f| f.slug.clone()),
            );
            for rule in &document.automation.rules {
                references.extend([
                    rule.slug.clone(),
                    rule.record_slug.clone(),
                    rule.frequency_slug.clone(),
                ]);
                if let Some(source) = &rule.condition
                    && let Ok(condition) = nucleus::karma::Condition::parse(source)
                {
                    for read in condition.reads_ref() {
                        references.extend(read.slug.split('|').map(str::to_owned));
                    }
                }
            }
        }
        let rows: Vec<(String, Option<String>)> = if references.is_empty() {
            Vec::new()
        } else {
            store::sqlx::query_as(
                "WITH requested(name) AS MATERIALIZED (SELECT value FROM json_each(?1))
                 SELECT r.uid,r.slug FROM requested CROSS JOIN record r ON r.uid=requested.name
                  WHERE r.deleted_at IS NULL
                 UNION SELECT r.uid,r.slug FROM requested CROSS JOIN record r ON r.slug=requested.name
                  WHERE r.deleted_at IS NULL"
            ).bind(serde_json::to_string(&references)?).fetch_all(&self.store.pool).await?
        };
        let mut identities: HashMap<String, String> = rows
            .iter()
            .filter_map(|(uid, slug)| slug.as_ref().map(|slug| (slug.clone(), uid.clone())))
            .collect();
        for (uid, _) in rows {
            identities.insert(uid.clone(), uid);
        }
        let mut declared = HashMap::new();
        let mut duplicate = HashSet::new();
        let mut slugs = HashMap::new();
        for (path, document) in &documents {
            let rule_uids: HashSet<_> = document
                .automation
                .rules
                .iter()
                .map(|rule| rule.uid.as_str())
                .collect();
            let entries = document
                .records
                .iter()
                .map(|r| (&r.uid, r.slug.as_ref()))
                .chain(
                    document
                        .automation
                        .frequencies
                        .iter()
                        .map(|f| (&f.uid, Some(&f.slug))),
                )
                .chain(
                    document
                        .automation
                        .rules
                        .iter()
                        .map(|r| (&r.uid, Some(&r.slug))),
                );
            for (uid, slug) in entries {
                if let Some(other) = declared.insert(uid.clone(), path.clone()) {
                    duplicate.insert(other);
                    duplicate.insert(path.clone());
                }
                let is_rule = rule_uids.contains(uid.as_str());
                if !is_rule {
                    identities.insert(uid.clone(), uid.clone());
                }
                if let Some(slug) = slug {
                    if let Some(other) = slugs.insert(slug.clone(), path.clone()) {
                        duplicate.insert(other);
                        duplicate.insert(path.clone());
                    }
                    if identities.get(slug).is_some_and(|old| old != uid) {
                        duplicate.insert(path.clone());
                    } else if !is_rule {
                        identities.insert(slug.clone(), uid.clone());
                    }
                }
            }
        }
        let needs_frequencies = documents
            .values()
            .any(|document| !document.automation.rules.is_empty());
        let saved_frequencies: Vec<String> = if needs_frequencies {
            store::sqlx::query_scalar("SELECT record_uid FROM karma_frequency WHERE record_uid IN (SELECT value FROM json_each(?))")
                .bind(serde_json::to_string(&identities.values().collect::<Vec<_>>())?).fetch_all(&self.store.pool).await?
        } else {
            Vec::new()
        };
        let frequency_uids: HashSet<_> = saved_frequencies
            .into_iter()
            .chain(documents.values().flat_map(|document| {
                document
                    .automation
                    .frequencies
                    .iter()
                    .map(|frequency| frequency.uid.clone())
            }))
            .collect();
        let mut declared_uids = None;
        drop(input_preparation);
        for path in &paths {
            let Some(document) = documents.get_mut(path) else {
                continue;
            };
            if !duplicate.contains(path) && state.already_checked(path, document) {
                continue;
            }
            let validation = async {
                let _validation = nucleus::performance::Span::new("file-sync-lingua-input-validation-await");
                if duplicate.contains(path) {
                    return Err(invalid(
                        "Duplicate Record uid or slug; the file was kept unchanged",
                    ));
                }
                let mut resource_base = None;
                for extension in &mut document.extensions {
                    if !shared_extension(&extension.namespace){return Err(invalid("This metadata namespace is managed by its dedicated editor"));}
                    extension.target_uid=Some(identities.get(&extension.target_slug).cloned().ok_or_else(||invalid("Unknown Extension target"))?);
                    if !document.records.iter().any(|record|Some(&record.uid)==extension.target_uid.as_ref()){return Err(invalid("Declare metadata alongside its Record"));}
                    if extension.namespace==lince_resources::RESOURCE_NAMESPACE {
                        let base = match &mut resource_base {
                            Some(base) => base,
                            slot @ None => slot.insert(lince_resources::address(&path.to_string_lossy()).map_err(invalid)?.to_string()),
                        };
                        let mut resource: lince_resources::Resource = serde::Deserialize::deserialize(&extension.fields)?;
                        resource.uri=lince_resources::resolve(base,&resource.uri).map_err(invalid)?;
                        for representation in &mut resource.representations{representation.uri=lince_resources::resolve(base,&representation.uri).map_err(invalid)?;}
                        resource.validate().map_err(invalid)?;
                        extension.fields=serde_json::to_value(resource)?;
                    }
                }
                if let Some(known)=state.files.get(path).filter(|known|known.source!=document.source){
                    let current=self.lingua_extensions(&known.records).await?;
                    if current!=known.extensions&&current!=document.extensions{return Err(invalid("The file and Record metadata both changed; resolve the conflict before syncing"));}
                }
                for frequency in &document.automation.frequencies {
                    if let Some(row) = store::records::routing(&self.store.pool, &frequency.uid).await? {
                        if row.organ_uid.as_deref() != Some(organ) || row.kind != "frequency"
                            || row.file_origin.as_deref() != origin {
                            return Err(invalid("The Frequency belongs to another Organ or has another type"));
                        }
                    }
                }
                for rule in &mut document.automation.rules {
                    let record_uid = identities.get(&rule.record_slug).ok_or_else(|| invalid(format!("Unknown Rule target @{}", rule.record_slug)))?;
                    rule.record_uid = Some(record_uid.clone());
                    if !rule.frequency_slug.is_empty() {
                        rule.frequency_uid = Some(identities.get(&rule.frequency_slug).filter(|uid| frequency_uids.contains(*uid)).cloned().ok_or_else(|| invalid("Unknown Rule frequency"))?);
                    }
                    if let Some(target) = store::records::routing(&self.store.pool, record_uid).await? {
                        if target.organ_uid.as_deref() != Some(organ) || target.file_origin.as_deref() != origin {
                            return Err(invalid("The Rule target belongs to another Organ or file origin"));
                        }
                    }
                    if let Some(source) = &rule.condition {
                        for read in nucleus::karma::Condition::parse(source).map_err(invalid)?.reads_ref() {
                            if read.func != nucleus::expr::ASSERTION {
                                for (position,slug) in read.slug.split('|').enumerate() {
                                    if read.func==nucleus::expr::HAS_ASSERTION&&position==1 {continue;}
                                    if identities.get(slug).is_none_or(|uid| read.func == "freq" && !frequency_uids.contains(uid)) {
                                        return Err(invalid(format!("Unknown condition reference @{slug}")));
                                    }
                                }
                            }
                        }
                    }
                    if let Some(current) = store::recurrence::get(&self.store.pool, &rule.uid).await? {
                        if Some(&current.record_uid) != rule.record_uid.as_ref() { return Err(invalid("The Rule belongs to another Record")); }
                    }
                }
                if let Some(known) = state.files.get(path).filter(|known| known.source != document.source) {
                    if known.automation.uids().next().is_some() {
                        let current = self.current_lingua_automation(known).await?;
                        if current != known.automation && current != document.automation {
                            return Err(invalid("The file and Karma both changed; resolve the conflict before syncing"));
                        }
                    }
                }
                if scope.is_some() && !state.files.contains_key(path) {
                    for extension in &document.extensions {
                        if let Some(current) = store::records::get_extension(&self.store.pool, extension.target_uid.as_deref().ok_or_else(|| invalid("Missing metadata target"))?, &extension.namespace).await?
                            && current != extension.fields {
                            return Err(invalid("This file has no accepted sync baseline and differs from Record metadata; use an explicit import or resolve the conflict"));
                        }
                    }
                    let current = self.current_lingua_automation(document).await?;
                    if current.frequencies.iter().any(|value| !document.automation.frequencies.contains(value) && !document.records.iter().any(|record| record.uid == value.uid))
                        || current.rules.iter().any(|value| !document.automation.rules.contains(value)) {
                        return Err(invalid("This file has no accepted sync baseline and differs from Karma; use an explicit import or resolve the conflict"));
                    }
                }
                let ids: Vec<_> = document.records.iter().map(|record| record.uid.as_str()).collect();
                let routes: Vec<(String, Option<String>, Option<String>, String)> = store::sqlx::query_as(
                    "SELECT r.uid,r.organ_uid,r.file_origin,r.kind FROM json_each(?) requested
                     CROSS JOIN record r ON r.uid=requested.value WHERE r.deleted_at IS NULL"
                ).bind(serde_json::to_string(&ids)?).fetch_all(&self.store.pool).await?;
                let routes: HashMap<_,_> = routes.into_iter().map(|(uid, organ, origin, kind)| (uid, (organ, origin, kind))).collect();
                let current = if state.files.get(path).is_some_and(|known| known.source != document.source)
                    || (scope.is_some() && !state.files.contains_key(path)) {
                    self.lingua_records(&ids).await?
                } else { HashMap::new() };
                let mut assertion_base = None;
                for record in &mut document.records {
                    super::watch::pace(1).await;
                    for assertion in &mut record.assertions {
                        if let Some(uri) = &mut assertion.object_uri {
                            let base = match &mut assertion_base {
                                Some(base) => base,
                                slot @ None => slot.insert(lince_resources::Reference::path(path).map_err(invalid)?.target),
                            };
                            *uri = lince_resources::resolve(base, uri).map_err(invalid)?;
                        }
                        if let Some(slug) = &assertion.object_slug {
                            assertion.object_uid = Some(
                                identities
                                    .get(slug)
                                    .cloned()
                                    .ok_or_else(|| invalid(format!("Unknown Record @{slug}")))?,
                            );
                        }
                    }
                    normalize(record)?;
                    let pending = declared_uids.get_or_insert_with(|| {
                        nucleus::performance::add("file-sync-declaration-sets-prepared", 1);
                        declared.keys().cloned().collect()
                    });
                    let script = record.command_source().map_err(invalid)?.is_some();
                    if !script && let Err(reason) = self.check_body_links(&record.body, pending).await? { return Err(invalid(reason)); }
                    if let Some(known) = state.files.get(path).filter(|known| known.source != document.source) {
                        if let Some(previous) = known.records.iter().find(|r| r.uid == record.uid) {
                            let current = current.get(&record.uid);
                            if current != Some(previous) && current != Some(record) {
                                return Err(invalid("The file and Record both changed; resolve the conflict before syncing"));
                            }
                        }
                    }
                    if let Some((owner, file_origin, kind)) = routes.get(&record.uid) {
                        if owner.as_deref() != Some(organ) {
                            return Err(invalid("The Record belongs to another Organ"));
                        }
                        if file_origin.as_deref() != origin {
                            return Err(invalid("The Record belongs to another file origin"));
                        }
                        let stored_script = kind == "command" && Language::for_record(&self.store, &record.uid).await? == Language::Lingua;
                        if script != stored_script {
                            return Err(invalid("Sync cannot change an existing Record into or out of a Lingua Command"));
                        }
                        if scope.is_some() && !state.files.contains_key(path)
                            && current.get(&record.uid) != Some(record) {
                            return Err(invalid("This file has no accepted sync baseline and differs from its Record; use an explicit import or resolve the conflict"));
                        }
                    }
                }
                Ok::<_, EngineError>(())
            }
            .await;
            if let Err(error) = validation {
                conflict(&mut report, path, error);
                documents.remove(path);
            }
        }
        let mut failed = Vec::new();
        for (path, document) in &documents {
            if state
                .files
                .get(path)
                .is_none_or(|known| known.source != document.source)
            {
                nucleus::performance::add("file-sync-input-accept-attempts", 1);
                let result = self
                    .access_scope(true, async {
                        self.check_lingua_acceptance(
                            document,
                            state.files.get(path),
                            scope.is_some(),
                            None,
                        )
                        .await?;
                        self.apply_lingua_frequencies_as(
                            &document.automation,
                            &mut report,
                            None,
                            origin,
                        )
                        .await
                    })
                    .await;
                if let Err(error) = result {
                    if matches!(error, EngineError::ExecutionLimit(_)) {
                        return Err(error);
                    }
                    conflict(&mut report, path, error);
                    failed.push(path.clone());
                }
            }
        }
        for path in failed {
            documents.remove(&path);
        }
        let mut created = HashMap::new();
        for (path, document) in &documents {
            if state
                .files
                .get(path)
                .is_some_and(|known| known.source == document.source)
            {
                continue;
            }
            for record in &document.records {
                let fresh = self
                    .access_scope(true, async {
                        if store::records::get(&self.store.pool, &record.uid)
                            .await?
                            .is_some()
                        {
                            return Ok(None);
                        }
                        self.create_synced_record(record, origin).await?;
                        self.lingua_record(&record.uid).await
                    })
                    .await?;
                if let Some(fresh) = fresh {
                    created.insert(record.uid.clone(), fresh);
                    report.created.push(record.uid.clone());
                }
            }
        }
        for path in &paths {
            let Some(mut document) = documents.remove(path) else {
                continue;
            };
            if state.already_checked(path, &document) {
                continue;
            }
            let disk_changed = state
                .files
                .get(path)
                .is_none_or(|known| known.source != document.source);
            let result = self
                .access_scope(disk_changed, async {
                    let known = state.files.get(path);
                    if disk_changed {
                        let ids: Vec<_> = document.records.iter().map(|r| r.uid.as_str()).collect();
                        let current = self.lingua_records(&ids).await?;
                        self.check_lingua_acceptance(
                            &document,
                            known,
                            scope.is_some(),
                            Some(&created),
                        )
                        .await?;
                        for record in &document.records {
                            if current.get(&record.uid) == Some(record) {
                                continue;
                            }
                            self.apply_lingua_record(record, created.contains_key(&record.uid))
                                .await?;
                            if !report.created.contains(&record.uid) {
                                report.updated_from_disk.push(record.uid.clone());
                            }
                        }
                        self.apply_lingua_rules(&document.automation, &mut report)
                            .await?;
                        for extension in &document.extensions {
                            if store::records::get_extension(
                                &self.store.pool,
                                extension
                                    .target_uid
                                    .as_deref()
                                    .ok_or_else(|| invalid("Missing metadata target"))?,
                                &extension.namespace,
                            )
                            .await?
                            .as_ref()
                                == Some(&extension.fields)
                            {
                                continue;
                            }
                            self.act(
                                Action::SetExtension {
                                    target: extension
                                        .target_uid
                                        .clone()
                                        .ok_or_else(|| invalid("Missing metadata target"))?,
                                    namespace: extension.namespace.clone(),
                                    fds: extension.fields.clone(),
                                },
                                None,
                            )
                            .await?;
                        }
                        if let Some(known) = known {
                            for extension in &known.extensions {
                                if !document.extensions.iter().any(|current| {
                                    current.target_uid == extension.target_uid
                                        && current.namespace == extension.namespace
                                }) {
                                    self.act(
                                        Action::SetExtension {
                                            target: extension.target_uid.clone().ok_or_else(
                                                || invalid("Missing metadata target"),
                                            )?,
                                            namespace: extension.namespace.clone(),
                                            fds: serde_json::json!({}),
                                        },
                                        None,
                                    )
                                    .await?;
                                }
                            }
                        }
                        if let Some(known) = known {
                            for old in &known.automation.rules {
                                if !declared.contains_key(&old.uid) {
                                    self.act(
                                        Action::DeleteRecurrence {
                                            recurrence: old.uid.clone(),
                                        },
                                        None,
                                    )
                                    .await?;
                                    report.deleted.push(old.uid.clone());
                                }
                            }
                            for old in &known.automation.frequencies {
                                if !declared.contains_key(&old.uid) {
                                    self.act(
                                        Action::DeleteFrequency {
                                            frequency: old.uid.clone(),
                                        },
                                        None,
                                    )
                                    .await?;
                                    report.deleted.push(old.uid.clone());
                                }
                            }
                        }
                        if let Some(known) = known {
                            for old in &known.records {
                                if !declared.contains_key(&old.uid) {
                                    self.act(
                                        Action::DeleteRecord {
                                            target: old.uid.clone(),
                                        },
                                        None,
                                    )
                                    .await?;
                                    report.deleted.push(old.uid.clone());
                                }
                            }
                        }
                    }
                    let mut automation = self.current_lingua_automation(&document).await?;
                    automation
                        .rules
                        .retain(|rule| declared.get(&rule.uid).is_none_or(|owner| owner == path));
                    let ids: Vec<_> = document
                        .records
                        .iter()
                        .filter(|record| {
                            !automation.frequencies.iter().any(|f| f.uid == record.uid)
                        })
                        .map(|r| r.uid.as_str())
                        .collect();
                    let mut current = self.lingua_records(&ids).await?;
                    let records: Vec<_> = ids
                        .into_iter()
                        .filter_map(|uid| current.remove(uid))
                        .collect();
                    let extensions = self.lingua_extensions(&records).await?;
                    let changed = records != document.records
                        || automation != document.automation
                        || extensions != document.extensions;
                    let typed = automation.uids().next().is_some();
                    if changed || (typed && disk_changed) {
                        let text = render_document(
                            &document.identified,
                            &records,
                            &automation,
                            &extensions,
                            path,
                        )?;
                        if text != document.source {
                            write_document(path, Some(&document.source), &text)?;
                            report.written_to_disk.extend(
                                records
                                    .iter()
                                    .map(|r| r.uid.clone())
                                    .chain(automation.uids().cloned()),
                            );
                        }
                        document.source = text.clone();
                        document.identified = text;
                        document.records = records;
                        document.automation = automation;
                        document.extensions = extensions;
                    }
                    Ok::<_, EngineError>(())
                })
                .await;
            match result {
                Ok(()) => {
                    if state.files.get(path) != Some(&document) || state.unsaved.contains(path) {
                        self.remember_lingua_source(path, &document, scope).await?;
                        state.unsaved.remove(path);
                    }
                    state.files.insert(path.clone(), document);
                }
                Err(error @ EngineError::ExecutionLimit(_)) => return Err(error),
                Err(error) => conflict(&mut report, path, error),
            }
        }
        let missing: Vec<_> = state
            .files
            .keys()
            .filter(|path| !disk.contains_key(*path))
            .cloned()
            .collect();
        'missing: for path in missing {
            let Some(document) = state.files.get_mut(&path) else {
                continue;
            };
            document.missing += 1;
            if document.missing < MISSING_TICKS_BEFORE_DELETE {
                continue;
            }
            for rule in &document.automation.rules {
                if !declared.contains_key(&rule.uid)
                    && store::recurrence::get(&self.store.pool, &rule.uid)
                        .await?
                        .is_some()
                {
                    self.act(
                        Action::DeleteRecurrence {
                            recurrence: rule.uid.clone(),
                        },
                        None,
                    )
                    .await?;
                    report.deleted.push(rule.uid.clone());
                }
            }
            for frequency in &document.automation.frequencies {
                if !declared.contains_key(&frequency.uid)
                    && store::records::get(&self.store.pool, &frequency.uid)
                        .await?
                        .is_some()
                {
                    match self
                        .act(
                            Action::DeleteFrequency {
                                frequency: frequency.uid.clone(),
                            },
                            None,
                        )
                        .await
                    {
                        Ok(_) => report.deleted.push(frequency.uid.clone()),
                        Err(error) => {
                            conflict(&mut report, &path, error);
                            continue 'missing;
                        }
                    }
                }
            }
            for record in &document.records {
                if !declared.contains_key(&record.uid)
                    && store::records::get(&self.store.pool, &record.uid)
                        .await?
                        .is_some()
                {
                    self.act(
                        Action::DeleteRecord {
                            target: record.uid.clone(),
                        },
                        None,
                    )
                    .await?;
                    report.deleted.push(record.uid.clone());
                }
            }
            state.files.remove(&path);
            state.unsaved.remove(&path);
            if scope.is_some() {
                store::file_sync_baselines::remove(
                    &self.store.pool,
                    organ,
                    &directory_key,
                    &path.to_string_lossy(),
                )
                .await?;
            }
        }
        let represented: HashSet<_> = state
            .files
            .values()
            .flat_map(|document| {
                document
                    .records
                    .iter()
                    .map(|record| record.uid.clone())
                    .chain(document.automation.uids().cloned())
            })
            .chain(declared.keys().cloned())
            .collect();
        let selected = self.selected_records(organ, config, origin).await?;
        for (path, (uid, _)) in desired_paths(dir, &selected, "lingua") {
            if represented.contains(&uid) || disk.contains_key(&path) {
                continue;
            }
            let result = async {
                let record = self
                    .lingua_record(&uid)
                    .await?
                    .ok_or_else(|| invalid("Record disappeared during sync"))?;
                if record
                    .slug
                    .as_ref()
                    .is_some_and(|slug| slugs.contains_key(slug))
                {
                    return Ok(());
                }
                let mut document = Document {
                    source: String::new(),
                    identified: String::new(),
                    records: vec![record],
                    extensions: Vec::new(),
                    automation: Automation::default(),
                    missing: 0,
                };
                document.automation = self.current_lingua_automation(&document).await?;
                document
                    .automation
                    .rules
                    .retain(|rule| !represented.contains(&rule.uid));
                document.records.retain(|r| {
                    !document
                        .automation
                        .frequencies
                        .iter()
                        .any(|f| f.uid == r.uid)
                });
                document.extensions = self.lingua_extensions(&document.records).await?;
                let text = render_document(
                    "",
                    &document.records,
                    &document.automation,
                    &document.extensions,
                    &path,
                )?;
                write_document(&path, None, &text)?;
                document.source = text.clone();
                document.identified = text;
                self.remember_lingua_source(&path, &document, scope).await?;
                state.files.insert(path.clone(), document);
                report.written_to_disk.push(uid);
                Ok::<_, EngineError>(())
            }
            .await;
            if let Err(error) = result {
                conflict(&mut report, &path, error);
            }
        }
        self.file_sync_conflicts
            .lock()
            .expect("file sync conflicts")
            .insert(origin.unwrap_or(organ).into(), report.conflicts.clone());
        Ok(report)
    }
}

fn render_document(
    source: &str,
    records: &[ProjectedRecord],
    automation: &Automation,
    extensions: &[lingua::ProjectedExtension],
    path: &Path,
) -> Result<String, EngineError> {
    let _render = nucleus::performance::Span::new("file-sync-lingua-render");
    let preparation = nucleus::performance::Span::new("file-sync-lingua-record-preparation");
    nucleus::performance::add("file-sync-lingua-document-parses", 1);
    let mut document = lingua::parse(source).map_err(invalid)?;
    let selected: HashSet<_> = records.iter().map(|record| record.uid.as_str()).collect();
    document.declarations.retain(|declaration| {
        matches!(declaration, ast::Declaration::Record(record)
            if record.opening.uid().is_some_and(|uid| selected.contains(uid)))
    });
    let mut positions = HashMap::new();
    for (index, declaration) in document.declarations.iter().enumerate() {
        if let ast::Declaration::Record(record) = declaration
            && let Some(uid) = record.opening.uid().and_then(|uid| selected.get(uid))
        {
            positions.entry(*uid).or_insert(index);
        }
    }
    let mut base = None;
    for record in records {
        let (quantity, unit) = record
            .quantity
            .as_ref()
            .ok_or_else(|| invalid("A synchronized Record needs a quantity"))?;
        let subject = format!(
            "{}{}{}",
            record
                .slug
                .as_ref()
                .map(|s| format!("@{s}: "))
                .unwrap_or_default(),
            quantity,
            unit.as_ref().map(|u| format!(" @{u}")).unwrap_or_default()
        );
        let skeleton = format!("Record ({subject}) {{ {}\n}} {}\n", record.uid, record.uid);
        let mut parsed = lingua::parse(&skeleton).map_err(invalid)?;
        let ast::Declaration::Record(template) = parsed.declarations.remove(0) else {
            unreachable!()
        };
        let index = if let Some(index) = positions.get(record.uid.as_str()).copied() {
            let ast::Declaration::Record(existing) = &mut document.declarations[index] else {
                unreachable!()
            };
            existing.header.subject = template.header.subject;
            index
        } else {
            let index = document.declarations.len();
            document
                .declarations
                .push(ast::Declaration::Record(template));
            positions.insert(record.uid.as_str(), index);
            index
        };
        let mut assertions = Cow::Borrowed(record.assertions.as_slice());
        let base = match &mut base {
            Some(base) => base,
            slot @ None => slot.insert(
                lince_resources::address(
                    &lince_resources::Reference::path(path)
                        .map_err(invalid)?
                        .target,
                )
                .map_err(invalid)?,
            ),
        };
        for (index, assertion) in record.assertions.iter().enumerate() {
            if let Some(uri) = &assertion.object_uri
                && let Ok(target) = lince_resources::address(uri)
                && let Some(relative) = base.make_relative(&target)
                && relative != *uri
            {
                assertions.to_mut()[index].object_uri = Some(relative);
            }
        }
        let ast::Declaration::Record(target) = &mut document.declarations[index] else {
            unreachable!()
        };
        lingua::update_record_runtime(target, &record.head, &record.body, quantity, &assertions);
        nucleus::performance::add("file-sync-lingua-records-rewritten", 1);
    }
    drop(preparation);
    let mut text = format_document(&document);
    let mut resource_base = None;
    for extension in extensions {
        let mut fields = Cow::Borrowed(&extension.fields);
        if extension.namespace == lince_resources::RESOURCE_NAMESPACE {
            let base = match &mut resource_base {
                Some(base) => base,
                slot @ None => {
                    slot.insert(lince_resources::address(&path.to_string_lossy()).map_err(invalid)?)
                }
            };
            if let Some(value) = extension.fields["uri"].as_str()
                && let Ok(uri) = lince_resources::address(value)
                && let Some(relative) = base.make_relative(&uri)
                && relative != value
            {
                fields.to_mut()["uri"] = serde_json::json!(relative);
            }
            if let Some(representations) = extension.fields["representations"].as_array() {
                for (index, representation) in representations.iter().enumerate() {
                    if let Some(value) = representation["uri"].as_str()
                        && let Ok(uri) = lince_resources::address(value)
                        && let Some(relative) = base.make_relative(&uri)
                        && relative != value
                    {
                        fields.to_mut()["representations"][index]["uri"] =
                            serde_json::json!(relative);
                    }
                }
            }
        }
        text.push_str(
            &lingua::extension::render(&extension.target_slug, &extension.namespace, &fields)
                .map_err(invalid)?,
        );
    }
    text.push_str(&automation.render()?);
    let validation = nucleus::performance::Span::new("file-sync-lingua-validation");
    nucleus::performance::add("file-sync-lingua-document-parses", 1);
    let document = lingua::parse(&text).map_err(invalid)?;
    {
        let _projection = nucleus::performance::Span::new("file-sync-lingua-projection-validation");
        lingua::validate_projection(&document).map_err(invalid)?;
    }
    drop(validation);
    Ok(format_document(&document))
}

fn format_document(document: &ast::Document) -> String {
    let _format = nucleus::performance::Span::new("file-sync-lingua-format");
    lingua::format(document)
}

fn shared_extension(namespace: &str) -> bool {
    !namespace.starts_with("lince.")
        || matches!(
            namespace,
            lince_resources::RESOURCE_NAMESPACE
                | lince_resources::SOURCE_NAMESPACE
                | "lince.practice"
                | "lince.controls"
                | "lince.vocabulary"
        )
}

fn write_document(path: &Path, expected: Option<&str>, text: &str) -> Result<(), EngineError> {
    let existing = match std::fs::read_to_string(path) {
        Ok(value) => Some(value),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    if existing.as_deref() != expected {
        return Err(invalid(
            "The file changed during sync; it will be read again",
        ));
    }
    let temporary = path.with_extension(format!("{}.tmp", nucleus::new_uid("sync")));
    std::fs::write(&temporary, text)?;
    if let Err(error) = std::fs::rename(&temporary, path) {
        let _ = std::fs::remove_file(temporary);
        return Err(error.into());
    }
    Ok(())
}
