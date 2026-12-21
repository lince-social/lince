//! The redesigned Castle's threads: the sidebar's list with who is in each thread and what they
//! are doing, pins and what the local person has read, new threads, standing recipients and the
//! choices a thread keeps.
//!
//! Pins, read markers, recipients and choices belong to this computer: they live in files beside
//! the Fiote settings and never travel with the threads.

use super::*;
use fiote::config::{
    Activity, Failure, Participant, ParticipantKind, ProteinChoice, Recipient, ThreadChoice,
    ThreadList, ThreadQuery, ThreadRow, WaitingMessage, face,
};
use std::collections::{BTreeMap, BTreeSet};

/// Guards the files of this module: each change reads, changes and saves a whole file.
static FILES: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The rows a page has when the query names no limit, and the most it may name.
const PAGE: usize = 50;
const MOST: usize = 200;
/// The most threads the open-work filter looks through.
const SCAN: usize = 1000;
/// The most sent messages whose recipients are kept.
const SENT: usize = 256;
/// The most recipients and choices one thread keeps.
const PEOPLE: usize = 64;
/// The most saved Proteins the list offers to filter by.
const PROTEINS: usize = 200;
/// The most Records a workspace filter names.
const PLACED: usize = 10_000;
/// The presence session that says the local person is writing.
const WRITER: &str = "fiote-writing";

/// What the local person pinned and read.
#[derive(Default, Serialize, Deserialize)]
struct View {
    #[serde(default)]
    pinned: Vec<String>,
    #[serde(default)]
    read: BTreeMap<String, Marker>,
}

/// The newest message the local person read in a thread.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Marker {
    at: String,
    message: String,
}

/// Each thread's standing recipients and choices, and whom each sent message addressed.
#[derive(Default, Serialize, Deserialize)]
struct Standing {
    #[serde(default)]
    threads: BTreeMap<String, Vec<Recipient>>,
    #[serde(default)]
    choices: BTreeMap<String, Vec<ThreadChoice>>,
    /// A message and the Fiotes it addressed, newest last.
    #[serde(default)]
    sent: Vec<(String, Vec<String>)>,
}

fn load<T: Default + serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|_| "Cannot read this computer's thread choices.".to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(error.to_string()),
    }
}

fn change<T: Default + Serialize + serde::de::DeserializeOwned, R>(
    path: &Path,
    edit: impl FnOnce(&mut T) -> Result<R, String>,
) -> Result<R, String> {
    let _guard = FILES
        .lock()
        .map_err(|_| "This computer's thread choices are unavailable.")?;
    let mut value = load(path)?;
    let result = edit(&mut value)?;
    save(path, &value)?;
    Ok(result)
}

/// A search as a `LIKE` pattern, or empty for none.
fn pattern(search: &str) -> String {
    let search: String = search.trim().chars().take(256).collect();
    if search.is_empty() {
        return String::new();
    }
    let mut pattern = String::from("%");
    for ch in search.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            pattern.push('\\');
        }
        pattern.push(ch);
    }
    pattern.push('%');
    pattern
}

/// The first words of a message, on one line.
fn preview(body: &str) -> String {
    let line = body.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > 160 {
        format!("{}…", line.chars().take(159).collect::<String>())
    } else {
        line
    }
}

/// `at` as the local clock shows it, hours and minutes.
fn clock(at: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(at)
        .map(|at| at.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

/// What a recipient list may hold: Fiotes and people by Record, or "automatic", each once.
fn distinct(recipients: Vec<Recipient>) -> Result<Vec<Recipient>, String> {
    let mut kept: Vec<Recipient> = Vec::new();
    for recipient in recipients {
        if recipient.id != "automatic" && !nucleus::valid_uid(&recipient.id, "r") {
            return Err("Choose recipients by their Record.".into());
        }
        if !kept.iter().any(|kept| kept.id == recipient.id) {
            kept.push(recipient);
        }
    }
    if kept.len() > PEOPLE {
        return Err(format!("A thread keeps at most {PEOPLE} recipients."));
    }
    Ok(kept)
}

/// One thread as the list query reads it.
struct Raw {
    thread: String,
    title: String,
    source: Option<String>,
    source_title: String,
    task: Option<String>,
    activity: String,
    last: Option<String>,
    pinned: bool,
    /// For a side thread, the thread it was delegated from.
    parent_thread: Option<String>,
}

/// The local person, as messages and mentions name them.
struct Local {
    uid: String,
    name: String,
    names: BTreeSet<String>,
}

/// Who works, waits and asks right now, by thread and Fiote. Read from memory.
struct Live {
    working: Vec<(String, String)>,
    waiting: Vec<(String, String)>,
    asking: Vec<(String, String)>,
}

impl Live {
    fn threads(&self) -> BTreeSet<&str> {
        self.working
            .iter()
            .chain(&self.waiting)
            .chain(&self.asking)
            .map(|(thread, _)| thread.as_str())
            .collect()
    }
}

/// What a row needs besides its thread.
struct Context {
    local: Local,
    view: View,
    standing: Standing,
    live: Live,
    message_in: String,
    /// Each Fiote's picture, as an absolute path.
    pictures: BTreeMap<String, String>,
}

/// Someone in a thread while its row is built.
struct Someone {
    id: String,
    name: String,
    fiote: bool,
    /// Their latest message, RFC 3339.
    at: Option<String>,
    activity: Activity,
    /// When their reply was stopped, for the row's words.
    stopped_at: Option<String>,
    /// Their latest reply, when it failed: its words say why.
    failed: Option<String>,
}

impl Host {
    fn view_path(&self) -> PathBuf {
        self.directory.join("threads-view.json")
    }

    fn standing_path(&self) -> PathBuf {
        self.directory.join("recipients.json")
    }

    /// The standing recipients of `thread`, when the person chose them or the thread was made
    /// for a Fiote. Without them only the Fiotes a message mentions answer it.
    pub(super) fn stored_recipients(&self, thread: &str) -> Result<Option<Vec<Recipient>>, String> {
        Ok(load::<Standing>(&self.standing_path())?
            .threads
            .remove(thread))
    }

    /// Fiote `fiote`'s choices in `thread`.
    pub(super) fn thread_choice(
        &self,
        thread: &str,
        fiote: &str,
    ) -> Result<Option<ThreadChoice>, String> {
        Ok(load::<Standing>(&self.standing_path())?
            .choices
            .remove(thread)
            .and_then(|choices| choices.into_iter().find(|choice| choice.fiote == fiote)))
    }

    /// Keeps whom `message` addressed, as resolved when it was sent.
    pub(super) fn remember_addressed(
        &self,
        message: &str,
        addressed: &[String],
    ) -> Result<(), String> {
        change(&self.standing_path(), |standing: &mut Standing| {
            standing.sent.push((message.into(), addressed.to_vec()));
            let excess = standing.sent.len().saturating_sub(SENT);
            standing.sent = standing.sent.split_off(excess);
            Ok(())
        })
    }

    async fn predicates(&self) -> Result<Option<(String, String)>, String> {
        let pool = &self.engine.store.pool;
        let thread_of = store::concepts::resolve(pool, "thread-of")
            .await
            .map_err(|error| error.to_string())?;
        let message_in = store::concepts::resolve(pool, "message-in")
            .await
            .map_err(|error| error.to_string())?;
        Ok(thread_of.zip(message_in))
    }

    async fn checked_thread(&self, thread: &str) -> Result<(), String> {
        if !nucleus::valid_uid(thread, "r")
            || self.record(thread).await?.kind != RecordKind::Thread.as_str()
        {
            return Err("Choose a thread.".into());
        }
        Ok(())
    }

    async fn local_person(&self) -> Result<Local, String> {
        let organ = store::organs::local(&self.engine.store.pool)
            .await
            .map_err(|error| error.to_string())?;
        Ok(match organ {
            Some(organ) => {
                let mut names = BTreeSet::from([organ.uid.clone()]);
                if !organ.head.trim().is_empty() {
                    names.insert(organ.head.clone());
                }
                names.extend(organ.slug.clone());
                Local {
                    uid: organ.uid,
                    name: organ.head,
                    names,
                }
            }
            None => Local {
                uid: "local".into(),
                name: String::new(),
                names: BTreeSet::new(),
            },
        })
    }

    /// The local person's participant id: the author of their own messages.
    pub(super) async fn local_uid(&self) -> Result<String, String> {
        Ok(self.local_person().await?.uid)
    }

    async fn live(&self) -> Live {
        let working = self.running.lock().await.keys().cloned().collect();
        let waiting = self
            .waiting
            .lock()
            .await
            .iter()
            .map(|entry| (entry.thread.clone(), entry.fiote.clone()))
            .collect();
        Live {
            working,
            waiting,
            asking: self.agents.asking().await,
        }
    }

    pub(super) async fn thread_list(&self, query: ThreadQuery) -> Result<ThreadList, String> {
        self.list(query, None).await
    }

    /// The sidebar's rows: pinned first, then by latest activity. Reads each thread's title,
    /// source and latest message, never its history.
    async fn list(&self, query: ThreadQuery, only: Option<&str>) -> Result<ThreadList, String> {
        let Some((thread_of, message_in)) = self.predicates().await? else {
            return Ok(ThreadList::default());
        };
        if query
            .record
            .as_ref()
            .is_some_and(|record| !nucleus::valid_uid(record, "r"))
        {
            return Err("Choose a Record to filter by.".into());
        }
        let limit = match query.limit {
            0 => PAGE,
            limit => limit.min(MOST),
        };
        let context = Context {
            local: self.local_person().await?,
            view: load(&self.view_path())?,
            standing: load(&self.standing_path())?,
            live: self.live().await,
            message_in,
            pictures: self.fiote_pictures(),
        };
        let pinned = serde_json::to_string(&context.view.pinned).map_err(|e| e.to_string())?;
        let participant = query.participant.clone().filter(|id| !id.is_empty());
        let mut with: BTreeSet<&str> = BTreeSet::new();
        if let Some(participant) = &participant {
            for (thread, recipients) in &context.standing.threads {
                if recipients
                    .iter()
                    .any(|recipient| &recipient.id == participant)
                {
                    with.insert(thread);
                }
            }
            for (thread, fiote) in context
                .live
                .working
                .iter()
                .chain(&context.live.waiting)
                .chain(&context.live.asking)
            {
                if fiote == participant {
                    with.insert(thread);
                }
            }
        }
        let with = serde_json::to_string(&with).map_err(|e| e.to_string())?;
        let live = serde_json::to_string(&context.live.threads()).map_err(|e| e.to_string())?;
        // One thread's row is read without the filters the sidebar offers.
        let proteins = match only {
            None => self.protein_choices().await?,
            Some(_) => Vec::new(),
        };
        let kept = self.sources_kept(&query, &proteins).await?;
        let (fetch, offset) = if query.open_work {
            (SCAN, 0)
        } else {
            (limit, query.offset)
        };
        let raws = self
            .raw_rows(
                &thread_of,
                &context,
                &query,
                &pinned,
                participant.as_deref(),
                &with,
                &live,
                only,
                kept.as_deref(),
                fetch,
                offset,
            )
            .await?;
        let mut total = raws.first().map_or(0, |(_, total)| *total);
        if raws.is_empty() && offset > 0 && !query.open_work {
            total = self
                .raw_rows(
                    &thread_of,
                    &context,
                    &query,
                    &pinned,
                    participant.as_deref(),
                    &with,
                    &live,
                    only,
                    kept.as_deref(),
                    1,
                    0,
                )
                .await?
                .first()
                .map_or(0, |(_, total)| *total);
        }
        let raws: Vec<Raw> = raws.into_iter().map(|(raw, _)| raw).collect();
        let mut rows = self.rows(&context, raws).await?;
        if query.open_work {
            rows.retain(|row| {
                let activity = row.activity();
                activity.needs_you() || matches!(activity, Activity::Working | Activity::Waiting)
            });
            total = rows.len();
            rows = rows.into_iter().skip(query.offset).take(limit).collect();
        }
        Ok(ThreadList {
            rows,
            total,
            me: Some(context.local.uid),
            proteins,
        })
    }

    /// The saved Proteins the list can filter by: those that select Records, by title.
    async fn protein_choices(&self) -> Result<Vec<ProteinChoice>, String> {
        let rows: Vec<(String, String)> = store::sqlx::query_as(
            "SELECT r.uid, r.head FROM record r
               JOIN record_extension e ON e.record_uid = r.uid AND e.namespace = 'lince.protein'
              WHERE r.kind = 'protein' AND r.deleted_at IS NULL
                AND r.quantity_mantissa != '0' AND r.quantity_mantissa NOT LIKE '-%'
                AND json_extract(e.fds, '$.source') = 'record'
              ORDER BY r.head, r.uid LIMIT ?",
        )
        .bind(i64::try_from(PROTEINS).unwrap_or(i64::MAX))
        .fetch_all(&self.engine.store.pool)
        .await
        .map_err(|error| error.to_string())?;
        Ok(rows
            .into_iter()
            .map(|(id, title)| ProteinChoice { id, title })
            .collect())
    }

    /// The source Records `query` keeps, as a JSON array, when it names a Protein or a
    /// workspace: those the Protein selects that are also placed in the workspace. `None` keeps
    /// every thread. The Protein reads as the local interface's own selections do: this Cell's
    /// Fiote service is its owner's.
    async fn sources_kept(
        &self,
        query: &ThreadQuery,
        proteins: &[ProteinChoice],
    ) -> Result<Option<String>, String> {
        let mut kept: Option<BTreeSet<String>> = None;
        if let Some(chosen) = &query.protein {
            if !proteins.iter().any(|choice| &choice.id == chosen) {
                return Err("Choose a Protein to filter by.".into());
            }
            let rows = protein::execute_saved(&self.engine.store, chosen, None)
                .await
                .map_err(|error| error.to_string())?;
            kept = Some(
                rows.iter()
                    .filter_map(|row| row["uid"].as_str())
                    .map(str::to_owned)
                    .collect(),
            );
        }
        if let Some(placed) = &query.workspace {
            if placed.len() > PLACED {
                return Err("A workspace filter names at most 10,000 Records.".into());
            }
            let placed: BTreeSet<String> = placed.iter().cloned().collect();
            kept = Some(match kept {
                Some(kept) => kept.intersection(&placed).cloned().collect(),
                None => placed,
            });
        }
        kept.map(|kept| serde_json::to_string(&kept).map_err(|error| error.to_string()))
            .transpose()
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "One query's parameters, named where they are bound"
    )]
    async fn raw_rows(
        &self,
        thread_of: &str,
        context: &Context,
        query: &ThreadQuery,
        pinned: &str,
        participant: Option<&str>,
        with: &str,
        live: &str,
        only: Option<&str>,
        kept: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<(Raw, usize)>, String> {
        type Row = (
            String,
            String,
            Option<String>,
            String,
            Option<String>,
            String,
            Option<String>,
            i64,
            Option<String>,
            i64,
        );
        let rows: Vec<Row> = store::sqlx::query_as(
            r#"WITH threads AS (
                 SELECT t.uid, t.head, t.created_at,
                        (SELECT a.object_uid FROM record_assertion a
                          WHERE a.subject_uid = t.uid AND a.predicate_uid = ?1
                            AND a.retracted_at IS NULL AND a.object_uid IS NOT NULL
                          ORDER BY a.rowid LIMIT 1) AS source,
                        (SELECT m.uid FROM record_assertion b
                           JOIN record m ON m.uid = b.subject_uid
                          WHERE b.object_uid = t.uid AND b.predicate_uid = ?2
                            AND b.retracted_at IS NULL
                            AND m.kind = 'message' AND m.deleted_at IS NULL
                            AND NOT EXISTS (SELECT 1 FROM record_extension tool
                                             WHERE tool.record_uid = m.uid AND tool.namespace = 'lince.tool-call')
                          ORDER BY m.created_at DESC, m.uid DESC LIMIT 1) AS last
                   FROM record t
                  WHERE t.kind = 'thread' AND t.deleted_at IS NULL
                    AND t.quantity_mantissa != '0' AND t.quantity_mantissa NOT LIKE '-%'
                    AND (?13 IS NULL OR t.uid = ?13)
               )
               SELECT th.uid, th.head, th.source, COALESCE(s.head, ''),
                      json_extract(task.fds, '$.task'),
                      COALESCE(m.created_at, th.created_at) AS activity,
                      th.last,
                      EXISTS (SELECT 1 FROM json_each(?3) p WHERE p.value = th.uid) AS pinned,
                      json_extract(handoff.fds, '$.source.thread'),
                      COUNT(*) OVER ()
                 FROM threads th
                 LEFT JOIN record s ON s.uid = th.source AND s.deleted_at IS NULL
                 LEFT JOIN record m ON m.uid = th.last
                 LEFT JOIN record_extension task
                        ON task.record_uid = th.uid AND task.namespace = 'lince.fiote-task'
                 LEFT JOIN record_extension handoff
                        ON handoff.record_uid = th.uid AND handoff.namespace = 'lince.fiote-handoff'
                WHERE NOT EXISTS (SELECT 1 FROM record_extension tool
                                   WHERE tool.record_uid = th.source AND tool.namespace = 'lince.tool-call'
                                     AND COALESCE(json_extract(tool.fds, '$.thread'), th.uid) = th.uid)
                  AND (?4 = '' OR th.head LIKE ?4 ESCAPE '\'
                       OR COALESCE(s.head, '') LIKE ?4 ESCAPE '\')
                  AND (?5 IS NULL OR EXISTS (SELECT 1 FROM record_assertion c
                         WHERE c.subject_uid = th.uid AND c.predicate_uid = ?1
                           AND c.object_uid = ?5 AND c.retracted_at IS NULL))
                  AND (?6 IS NULL
                       OR EXISTS (SELECT 1 FROM json_each(?7) q WHERE q.value = th.uid)
                       OR EXISTS (SELECT 1 FROM record_assertion d
                                    JOIN record_extension x
                                      ON x.record_uid = d.subject_uid AND x.namespace = 'lince.message'
                                   WHERE d.object_uid = th.uid AND d.predicate_uid = ?2
                                     AND d.retracted_at IS NULL
                                     AND json_extract(x.fds, '$.author') = ?6))
                  AND (?8 = 0
                       OR EXISTS (SELECT 1 FROM json_each(?9) w WHERE w.value = th.uid)
                       OR EXISTS (SELECT 1 FROM record_assertion o
                                    JOIN record om ON om.uid = o.subject_uid
                                     AND om.kind = 'message' AND om.deleted_at IS NULL
                                    JOIN record_extension ox
                                      ON ox.record_uid = om.uid AND ox.namespace = 'lince.message'
                                   WHERE o.object_uid = th.uid AND o.predicate_uid = ?2
                                     AND o.retracted_at IS NULL
                                     AND json_extract(ox.fds, '$.author') IS NOT ?10
                                     AND (json_extract(ox.fds, '$.state') IN ('writing', 'interrupted')
                                          OR instr(om.body, '@') > 0
                                          OR EXISTS (SELECT 1 FROM record_extension oc
                                                      WHERE oc.record_uid = om.uid
                                                        AND oc.namespace = 'lince.message-content'
                                                        AND instr(oc.fds, '"pending"') > 0))))
                  AND (?14 IS NULL OR th.source IN (SELECT value FROM json_each(?14)))
                ORDER BY pinned DESC, activity DESC, th.uid DESC
                LIMIT ?11 OFFSET ?12"#,
        )
        .bind(thread_of)
        .bind(&context.message_in)
        .bind(pinned)
        .bind(pattern(&query.search))
        .bind(query.record.as_deref())
        .bind(participant)
        .bind(with)
        .bind(i64::from(query.open_work))
        .bind(live)
        .bind(&context.local.uid)
        .bind(i64::try_from(limit).unwrap_or(i64::MAX))
        .bind(i64::try_from(offset).unwrap_or(i64::MAX))
        .bind(only)
        .bind(kept)
        .fetch_all(&self.engine.store.pool)
        .await
        .map_err(|error| error.to_string())?;
        Ok(rows
            .into_iter()
            .map(
                |(
                    thread,
                    title,
                    source,
                    source_title,
                    task,
                    activity,
                    last,
                    pinned,
                    parent_thread,
                    total,
                )| {
                    (
                        Raw {
                            thread,
                            title,
                            source,
                            source_title,
                            task,
                            activity,
                            last,
                            pinned: pinned != 0,
                            parent_thread,
                        },
                        usize::try_from(total).unwrap_or_default(),
                    )
                },
            )
            .collect())
    }

    async fn rows(&self, context: &Context, raws: Vec<Raw>) -> Result<Vec<ThreadRow>, String> {
        let writers: HashMap<String, Vec<String>> = {
            let cursors = self
                .engine
                .presence
                .cursors_for(raws.iter().map(|raw| raw.thread.as_str()));
            cursors
                .into_iter()
                .map(|(thread, cursors)| {
                    let mut writers: Vec<String> = cursors
                        .into_iter()
                        .filter(|cursor| cursor.property == engine::presence::WRITING)
                        .filter_map(|cursor| cursor.person.or(cursor.organ))
                        .filter(|writer| *writer != context.local.uid)
                        .collect();
                    writers.sort();
                    writers.dedup();
                    (thread.to_string(), writers)
                })
                .collect()
        };
        let mut rows = Vec::with_capacity(raws.len());
        for raw in raws {
            let writers = writers.get(&raw.thread).cloned().unwrap_or_default();
            rows.push(self.row(context, raw, writers).await?);
        }
        Ok(rows)
    }

    /// One row: who is in the thread, what each is doing and the words for it.
    async fn row(
        &self,
        context: &Context,
        raw: Raw,
        writers: Vec<String>,
    ) -> Result<ThreadRow, String> {
        let pool = &self.engine.store.pool;
        let thread = raw.thread.as_str();
        let local = &context.local;
        type Author = (
            String,
            String,
            String,
            Option<String>,
            i64,
            String,
            i64,
            String,
        );
        // The latest message of each author among the thread's last 200, newest first.
        let authors: Vec<Author> = store::sqlx::query_as(
            "SELECT author, MAX(last_at), uid, state, stopped, name, fiote, ended_at FROM (
               SELECT json_extract(e.fds, '$.author') AS author, m.created_at AS last_at,
                      m.uid AS uid, json_extract(e.fds, '$.state') AS state,
                      (instr(m.body, 'Stopped by you') > 0
                       OR instr(m.body, 'interrupted when the Cell stopped') > 0) AS stopped,
                      COALESCE(p.head, '') AS name,
                      EXISTS (SELECT 1 FROM record_extension f
                               WHERE f.record_uid = json_extract(e.fds, '$.author')
                                 AND f.namespace = 'lince.fiote') AS fiote,
                      m.updated_at AS ended_at
                 FROM record_assertion a
                 JOIN record m ON m.uid = a.subject_uid AND m.kind = 'message' AND m.deleted_at IS NULL
                 JOIN record_extension e ON e.record_uid = m.uid AND e.namespace = 'lince.message'
                 LEFT JOIN record p ON p.uid = json_extract(e.fds, '$.author')
                WHERE a.object_uid = ?1 AND a.predicate_uid = ?2 AND a.retracted_at IS NULL
                  AND NOT EXISTS (SELECT 1 FROM record_extension t
                                   WHERE t.record_uid = m.uid AND t.namespace = 'lince.tool-call')
                ORDER BY m.created_at DESC, m.uid DESC LIMIT 200)
              WHERE author IS NOT NULL
              GROUP BY author ORDER BY MAX(last_at) DESC LIMIT 32",
        )
        .bind(thread)
        .bind(&context.message_in)
        .fetch_all(pool)
        .await
        .map_err(|error| error.to_string())?;
        let last: Option<(String, Option<String>, String)> = match &raw.last {
            Some(last) => store::sqlx::query_as(
                "SELECT substr(m.body, 1, 400), json_extract(e.fds, '$.author'), m.created_at
                   FROM record m
                   LEFT JOIN record_extension e ON e.record_uid = m.uid AND e.namespace = 'lince.message'
                  WHERE m.uid = ?",
            )
            .bind(last)
            .fetch_optional(pool)
            .await
            .map_err(|error| error.to_string())?,
            None => None,
        };
        // What the local person read: the marker, or their own latest message when later.
        let mut read = context
            .view
            .read
            .get(thread)
            .map(|marker| (marker.at.clone(), marker.message.clone()));
        if let Some((_, at, uid, ..)) = authors.iter().find(|author| author.0 == local.uid)
            && read
                .as_ref()
                .is_none_or(|read| (at.as_str(), uid.as_str()) > (read.0.as_str(), read.1.as_str()))
        {
            read = Some((at.clone(), uid.clone()));
        }
        let unread = match (&last, &raw.last) {
            (Some((_, author, at)), Some(uid)) => {
                author.as_deref() != Some(local.uid.as_str())
                    && read.as_ref().is_none_or(|read| {
                        (at.as_str(), uid.as_str()) > (read.0.as_str(), read.1.as_str())
                    })
            }
            _ => false,
        };
        // Who mentioned the local person since they last read.
        let mentioning: Vec<(Option<String>, String)> = store::sqlx::query_as(
            "SELECT json_extract(e.fds, '$.author'), m.body
               FROM record_assertion a
               JOIN record m ON m.uid = a.subject_uid AND m.kind = 'message' AND m.deleted_at IS NULL
               JOIN record_extension e ON e.record_uid = m.uid AND e.namespace = 'lince.message'
              WHERE a.object_uid = ?1 AND a.predicate_uid = ?2 AND a.retracted_at IS NULL
                AND instr(m.body, '@') > 0
                AND json_extract(e.fds, '$.author') IS NOT ?3
                AND (?4 IS NULL OR (m.created_at, m.uid) > (?4, ?5))
              ORDER BY m.created_at DESC, m.uid DESC LIMIT 32",
        )
        .bind(thread)
        .bind(&context.message_in)
        .bind(&local.uid)
        .bind(read.as_ref().map(|read| read.0.as_str()))
        .bind(read.as_ref().map(|read| read.1.as_str()))
        .fetch_all(pool)
        .await
        .map_err(|error| error.to_string())?;
        let mentioned: BTreeSet<String> = mentioning
            .into_iter()
            .filter(|(_, body)| {
                mentions::references(body)
                    .iter()
                    .any(|reference| local.names.contains(reference))
            })
            .filter_map(|(author, _)| author)
            .collect();
        // Who waits for the local person's answer to a question.
        let questions: Vec<Option<String>> = store::sqlx::query_scalar(
            "SELECT DISTINCT json_extract(e.fds, '$.author')
               FROM record_assertion a
               JOIN record m ON m.uid = a.subject_uid AND m.kind = 'message' AND m.deleted_at IS NULL
               JOIN record_extension e ON e.record_uid = m.uid AND e.namespace = 'lince.message'
               JOIN record_extension c ON c.record_uid = m.uid AND c.namespace = 'lince.message-content'
              WHERE a.object_uid = ?1 AND a.predicate_uid = ?2 AND a.retracted_at IS NULL
                AND EXISTS (SELECT 1 FROM json_each(c.fds, '$.parts') p
                             WHERE json_extract(p.value, '$.kind') = 'question'
                               AND json_extract(p.value, '$.question.state') = 'pending'
                               AND json_extract(p.value, '$.question.responder') = ?3)
              LIMIT 8",
        )
        .bind(thread)
        .bind(&context.message_in)
        .bind(&local.uid)
        .fetch_all(pool)
        .await
        .map_err(|error| error.to_string())?;

        let mut people: Vec<Someone> = authors
            .iter()
            .map(|(id, at, ..)| Someone {
                id: id.clone(),
                name: String::new(),
                fiote: false,
                at: Some(at.clone()),
                activity: Activity::Rest,
                stopped_at: None,
                failed: None,
            })
            .collect();
        let live = &context.live;
        let mut working = BTreeSet::new();
        let mut others: Vec<(&str, Activity)> = Vec::new();
        for (running, fiote) in &live.working {
            if running == thread {
                working.insert(fiote.as_str());
                others.push((fiote.as_str(), Activity::Working));
            }
        }
        for (waiting, fiote) in &live.waiting {
            if waiting == thread {
                working.insert(fiote.as_str());
                others.push((fiote.as_str(), Activity::Waiting));
            }
        }
        for (asked, fiote) in &live.asking {
            if asked == thread {
                others.push((fiote.as_str(), Activity::Asked));
            }
        }
        for author in questions.iter().flatten() {
            others.push((author.as_str(), Activity::Asked));
        }
        for author in &mentioned {
            others.push((author.as_str(), Activity::Mentioned));
        }
        for writer in &writers {
            others.push((writer.as_str(), Activity::Writing));
        }
        for recipient in context.standing.threads.get(thread).into_iter().flatten() {
            if recipient.id != "automatic" {
                others.push((recipient.id.as_str(), Activity::Rest));
            }
        }
        for (id, activity) in others {
            match people.iter_mut().find(|someone| someone.id == id) {
                Some(someone) => someone.activity = someone.activity.min(activity),
                None => people.push(Someone {
                    id: id.into(),
                    name: String::new(),
                    fiote: false,
                    at: None,
                    activity,
                    stopped_at: None,
                    failed: None,
                }),
            }
        }
        // Names and kinds: the authors' come with their messages, the others' in one query.
        // The thread's newest message, when a message was created after a stopped reply ended.
        let newest = last.as_ref().map(|(_, _, at)| at.as_str());
        for (id, _, uid, state, stopped, name, fiote, ended) in &authors {
            let Some(someone) = people.iter_mut().find(|someone| &someone.id == id) else {
                continue;
            };
            someone.name = name.clone();
            someone.fiote = *fiote != 0;
            if someone.fiote
                && state.as_deref() == Some("interrupted")
                && !working.contains(id.as_str())
            {
                if *stopped == 0 {
                    someone.activity = someone.activity.min(Activity::Failed);
                    someone.failed = Some(uid.clone());
                } else if raw.last.as_ref() == Some(uid)
                    || newest.is_none_or(|newest| newest <= ended.as_str())
                {
                    // Stopped lasts until the next message: one posted while the reply ran,
                    // before it was stopped, leaves it stopped.
                    someone.activity = someone.activity.min(Activity::Stopped);
                    someone.stopped_at = Some(ended.clone());
                }
            }
        }
        let unnamed: Vec<&str> = people
            .iter()
            .filter(|someone| someone.at.is_none())
            .map(|someone| someone.id.as_str())
            .collect();
        if !unnamed.is_empty() {
            let named: Vec<(String, String, i64)> = store::sqlx::query_as(
                "SELECT r.uid, r.head,
                        EXISTS (SELECT 1 FROM record_extension f
                                 WHERE f.record_uid = r.uid AND f.namespace = 'lince.fiote')
                   FROM record r
                  WHERE r.uid IN (SELECT value FROM json_each(?1)) AND r.deleted_at IS NULL",
            )
            .bind(serde_json::to_string(&unnamed).map_err(|e| e.to_string())?)
            .fetch_all(pool)
            .await
            .map_err(|error| error.to_string())?;
            for (uid, head, fiote) in named {
                if let Some(someone) = people.iter_mut().find(|someone| someone.id == uid) {
                    someone.name = head;
                    someone.fiote = fiote != 0;
                }
            }
        }
        for someone in &mut people {
            if someone.id == local.uid && someone.name.is_empty() {
                someone.name = local.name.clone();
            }
        }
        if people.iter().any(|someone| someone.id != local.uid) {
            people.retain(|someone| someone.id != local.uid);
        }
        let group = |activity: Activity| {
            if activity.needs_you() {
                0
            } else if activity.moves() {
                1
            } else {
                2
            }
        };
        people.sort_by(|a, b| {
            (group(a.activity), std::cmp::Reverse(&a.at), &a.id).cmp(&(
                group(b.activity),
                std::cmp::Reverse(&b.at),
                &b.id,
            ))
        });
        people.truncate(16);
        let words = people
            .iter()
            .min_by_key(|someone| someone.activity)
            .map(|someone| {
                let name = if someone.name.trim().is_empty() {
                    if someone.fiote { "A Fiote" } else { "Someone" }
                } else {
                    someone.name.trim()
                };
                match someone.activity {
                    Activity::Mentioned => format!("{name} mentioned you"),
                    Activity::Asked => format!("{name} asks you"),
                    Activity::Failed => format!("{name} couldn't answer"),
                    Activity::Working => format!("{name} is working"),
                    Activity::Writing => format!("{name} is writing…"),
                    Activity::Waiting => format!("Waits for {name}"),
                    Activity::Stopped => someone
                        .stopped_at
                        .as_deref()
                        .map(clock)
                        .filter(|at| !at.is_empty())
                        .map_or_else(|| "Stopped".into(), |at| format!("Stopped · {at}")),
                    Activity::Rest => String::new(),
                }
            })
            .unwrap_or_default();
        let mut participants = Vec::with_capacity(people.len());
        for someone in people {
            let (initials, tint) = face(&someone.id, &someone.name);
            // A failed reply's last words say why, and what mends it.
            let failure = match someone.failed.as_deref() {
                Some(reply) if someone.activity == Activity::Failed => {
                    let body: Option<String> = store::sqlx::query_scalar(
                        "SELECT substr(body, -2000) FROM record WHERE uid = ?",
                    )
                    .bind(reply)
                    .fetch_optional(pool)
                    .await
                    .map_err(|error| error.to_string())?;
                    body.map(|body| Failure::of_reply(&body))
                }
                _ => None,
            };
            let picture = if someone.fiote {
                context.pictures.get(&someone.id).cloned()
            } else {
                self.person_picture(&someone.id).await
            };
            let waiting = live
                .waiting
                .iter()
                .any(|(waiting, fiote)| waiting == thread && fiote == &someone.id);
            participants.push(Participant {
                replying: working.contains(someone.id.as_str()),
                id: someone.id,
                name: someone.name,
                kind: if someone.fiote {
                    ParticipantKind::Fiote
                } else {
                    ParticipantKind::Person
                },
                picture,
                initials,
                tint,
                activity: someone.activity,
                failure,
                waiting,
            });
        }
        // Fiotes answering each other, while one of them works or waits here.
        let talk = if live.threads().contains(thread) {
            self.talk_budget(thread).await
        } else {
            None
        };
        Ok(ThreadRow {
            parent_thread: raw.parent_thread,
            talk,
            thread: raw.thread,
            title: raw.title,
            source: raw.source,
            source_title: raw.source_title,
            task: raw.task,
            last_activity: raw.activity,
            pinned: raw.pinned,
            unread,
            participants,
            words,
            preview: last.map(|(body, ..)| preview(&body)).unwrap_or_default(),
        })
    }

    pub(super) async fn thread_mark(
        &self,
        thread: &str,
        pinned: Option<bool>,
        read: bool,
    ) -> Result<(), String> {
        self.checked_thread(thread).await?;
        let newest: Option<(String, String)> = match (read, self.predicates().await?) {
            (true, Some((_, message_in))) => store::sqlx::query_as(
                "SELECT m.created_at, m.uid FROM record_assertion a
                   JOIN record m ON m.uid = a.subject_uid AND m.kind = 'message' AND m.deleted_at IS NULL
                  WHERE a.object_uid = ?1 AND a.predicate_uid = ?2 AND a.retracted_at IS NULL
                    AND NOT EXISTS (SELECT 1 FROM record_extension tool
                                     WHERE tool.record_uid = m.uid AND tool.namespace = 'lince.tool-call')
                  ORDER BY m.created_at DESC, m.uid DESC LIMIT 1",
            )
            .bind(thread)
            .bind(message_in)
            .fetch_optional(&self.engine.store.pool)
            .await
            .map_err(|error| error.to_string())?,
            _ => None,
        };
        change(&self.view_path(), |view: &mut View| {
            match pinned {
                Some(true) if !view.pinned.iter().any(|pin| pin == thread) => {
                    if view.pinned.len() >= 1000 {
                        return Err("Unpin a thread before pinning another.".into());
                    }
                    view.pinned.push(thread.into());
                }
                Some(false) => view.pinned.retain(|pin| pin != thread),
                _ => {}
            }
            if let Some((at, message)) = newest {
                // A marker only moves forward: an older read arriving late changes nothing.
                let later = view.read.get(thread).is_none_or(|marker| {
                    (at.as_str(), message.as_str()) > (marker.at.as_str(), marker.message.as_str())
                });
                if later {
                    view.read.insert(thread.into(), Marker { at, message });
                }
            }
            Ok(())
        })?;
        self.changes.bump();
        Ok(())
    }

    pub(super) async fn new_thread(
        &self,
        source: Option<String>,
        title: String,
        recipients: Vec<Recipient>,
        choices: Vec<ThreadChoice>,
    ) -> Result<(String, String), String> {
        let recipients = distinct(recipients)?;
        let mut choices = self.checked_choices(choices).await?;
        // A thread keeps what each Fiote it addresses starts with, until someone changes it in
        // the thread: later changes to the Fiote leave it alone.
        for recipient in &recipients {
            if recipient.id == "automatic" || !self.is_fiote(&recipient.id).await? {
                continue;
            }
            if let Some(choice) = choices
                .iter_mut()
                .find(|choice| choice.fiote == recipient.id)
            {
                // Turning on Chat only before the first message still keeps the
                // starting account, model, thinking and speed.
                if choice.chat_only
                    && choice.uses_own_model()
                    && let Some(own) = self.own_choice(&recipient.id)?
                {
                    *choice = ThreadChoice {
                        chat_only: true,
                        ..own
                    };
                }
            } else if let Some(own) = self.own_choice(&recipient.id)? {
                choices.push(own);
            }
        }
        if choices.len() > PEOPLE {
            return Err(format!(
                "A thread keeps choices for at most {PEOPLE} Fiotes."
            ));
        }
        let target = match source {
            Some(source) => {
                if !nucleus::valid_uid(&source, "r") {
                    return Err("Choose the Record this thread belongs to.".into());
                }
                self.record(&source).await?;
                source
            }
            None => {
                let mut first = None;
                for recipient in &recipients {
                    if recipient.id != "automatic" && self.is_fiote(&recipient.id).await? {
                        first = Some(recipient.id.clone());
                        break;
                    }
                }
                // The regular Automatic route can also start at the Castle
                // without a selected Record. Keep Automatic as the recipient.
                if first.is_none() && recipients.iter().any(|r| r.id == "automatic") {
                    first = self.intake_selection().await?.map(|i| i.record);
                }
                first.ok_or("Choose the Record this thread belongs to, or a Fiote to talk to.")?
            }
        };
        let head = match title.trim() {
            "" => "Thread",
            head => head,
        };
        let thread = self
            .engine
            .act(
                Action::CreateThread {
                    target: target.clone(),
                    head: head.into(),
                },
                None,
            )
            .await
            .map_err(|error| error.to_string())?
            .created
            .ok_or("The thread was not created.")?;
        change(&self.standing_path(), |standing: &mut Standing| {
            standing.threads.insert(thread.clone(), recipients);
            if !choices.is_empty() {
                standing.choices.insert(thread.clone(), choices);
            }
            Ok(())
        })?;
        // The thread is listed with its recipients only now: wake the lists that read it before
        // they were saved. A thread made outside a request (a seed, a handoff) marks no change
        // otherwise.
        self.changes.bump();
        Ok((thread, target))
    }

    /// A new thread of Fiote `fiote` that it always answers, made as `NewThread` makes one.
    pub(super) async fn fiote_thread(&self, fiote: &str, title: &str) -> Result<String, String> {
        self.new_thread(
            None,
            title.into(),
            vec![Recipient {
                id: fiote.into(),
                mode: RecipientMode::Always,
            }],
            Vec::new(),
        )
        .await
        .map(|(thread, _)| thread)
    }

    /// Whether `record` is a Fiote.
    pub(super) async fn is_fiote(&self, record: &str) -> Result<bool, String> {
        Ok(nucleus::valid_uid(record, "r")
            && store::records::get_extension(&self.engine.store.pool, record, "lince.fiote")
                .await
                .map_err(|error| error.to_string())?
                .is_some())
    }

    async fn checked_choices(
        &self,
        choices: Vec<ThreadChoice>,
    ) -> Result<Vec<ThreadChoice>, String> {
        let mut kept: Vec<ThreadChoice> = Vec::new();
        for choice in choices {
            self.checked_choice(&choice).await?;
            kept.retain(|kept| kept.fiote != choice.fiote);
            kept.push(choice);
        }
        if kept.len() > PEOPLE {
            return Err(format!(
                "A thread keeps choices for at most {PEOPLE} Fiotes."
            ));
        }
        Ok(kept)
    }

    async fn checked_choice(&self, choice: &ThreadChoice) -> Result<(), String> {
        if !self.is_fiote(&choice.fiote).await? {
            return Err("Choose a Fiote for these choices.".into());
        }
        if choice.chat_only && self.load(&choice.fiote)?.is_some_and(|c| c.agent.is_some()) {
            return Err(
                "Chat only requires a model account. An agent program manages its own tools."
                    .into(),
            );
        }
        if choice.model.len() > 256 || choice.account.len() > 2048 {
            return Err("Choose an account and model from the lists.".into());
        }
        if let Some(reasoning) = &choice.reasoning
            && !matches!(
                reasoning.as_str(),
                "none" | "minimal" | "low" | "medium" | "high" | "xhigh"
            )
        {
            return Err("Choose a thinking level from the list.".into());
        }
        Ok(())
    }

    pub(super) async fn set_recipients(
        &self,
        thread: &str,
        recipients: Vec<Recipient>,
    ) -> Result<(), String> {
        self.checked_thread(thread).await?;
        let recipients = distinct(recipients)?;
        change(&self.standing_path(), |standing: &mut Standing| {
            standing.threads.insert(thread.into(), recipients);
            Ok(())
        })?;
        self.changes.bump();
        Ok(())
    }

    pub(super) async fn thread_choose(
        &self,
        thread: &str,
        choice: ThreadChoice,
    ) -> Result<(), String> {
        self.checked_thread(thread).await?;
        self.checked_choice(&choice).await?;
        // Nothing chosen returns the Fiote to its own settings in this thread.
        let reset = choice.uses_own_model() && !choice.chat_only;
        change(&self.standing_path(), |standing: &mut Standing| {
            let choices = standing.choices.entry(thread.into()).or_default();
            choices.retain(|kept| kept.fiote != choice.fiote);
            if !reset {
                if choices.len() >= PEOPLE {
                    return Err(format!(
                        "A thread keeps choices for at most {PEOPLE} Fiotes."
                    ));
                }
                choices.push(choice);
            }
            if choices.is_empty() {
                standing.choices.remove(thread);
            }
            Ok(())
        })?;
        self.changes.bump();
        Ok(())
    }

    /// Says through presence that the local person is writing in `thread`, with no text. Only
    /// sessions that may read the thread see it; `false` ends it at once.
    pub(super) async fn writing(&self, thread: &str, writing: bool) -> Result<(), String> {
        if !nucleus::valid_uid(thread, "r") {
            return Err("Choose a thread.".into());
        }
        if writing {
            self.checked_thread(thread).await?;
            self.engine.presence.cursor(
                thread,
                engine::presence::Cursor {
                    session: WRITER.into(),
                    person: None,
                    organ: None,
                    property: engine::presence::WRITING.into(),
                    anchor: String::new(),
                    focus: String::new(),
                },
            );
        } else {
            self.engine.presence.stop_writing(thread, WRITER);
        }
        Ok(())
    }

    pub(super) async fn thread_people(
        &self,
        thread: &str,
    ) -> Result<(Vec<Recipient>, Vec<ThreadChoice>, Vec<Participant>), String> {
        let mut standing: Standing = load(&self.standing_path())?;
        let recipients = standing.threads.remove(thread).unwrap_or_default();
        let choices = standing.choices.remove(thread).unwrap_or_default();
        let participants = self
            .list(
                ThreadQuery {
                    limit: 1,
                    ..Default::default()
                },
                Some(thread),
            )
            .await?
            .rows
            .into_iter()
            .next()
            .map(|row| row.participants)
            .unwrap_or_default();
        Ok((recipients, choices, participants))
    }

    /// The messages that wait in `thread` for a busy Fiote, each with that Fiote.
    pub(super) async fn thread_waiting(&self, thread: &str) -> Vec<WaitingMessage> {
        self.waiting
            .lock()
            .await
            .iter()
            .filter(|entry| entry.thread == thread)
            .flat_map(|entry| {
                entry.messages.iter().map(|message| WaitingMessage {
                    message: message.clone(),
                    fiote: entry.fiote.clone(),
                })
            })
            .collect()
    }

    /// The status of a thread no Fiote answers: who is in it, whom the next message addresses
    /// and the Fiotes that could be added. It names no Fiote: `record` is empty.
    pub(super) async fn people_status(&self, thread: &str) -> Result<Status, String> {
        self.checked_thread(thread).await?;
        let (recipients, thread_choices, participants) = self.thread_people(thread).await?;
        Ok(Status {
            recipients,
            thread_choices,
            participants,
            waiting: self.thread_waiting(thread).await,
            fiotes: self.fiote_choices().await?,
            providers: self.catalog.descriptors.clone(),
            me: Some(self.local_uid().await?),
            ..Status::default()
        })
    }
}
