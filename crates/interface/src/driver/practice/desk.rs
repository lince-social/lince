use super::*;
use nucleus::{DecimalValue, RecordKind};
use protein::{
    Include, Predicate, Protein, Source,
    authority::{
        AssertionRole, AssertionState, ConceptState, GraphSnapshot, RecordContent, RecordState,
    },
    record_query::{self, QueryLimits, QueryRows, ReadableIdentities, RecordScalarRow},
};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Task {
    task_id: String,
    fixture_id: String,
    pub(super) repair: bool,
    pub(super) done: bool,
    pub(super) evidence: bool,
    mins: u16,
    day: u8,
    remote: bool,
    repeat: bool,
    assertion: String,
}
impl Default for Task {
    fn default() -> Self {
        Self {
            task_id: nucleus::new_uid("r").split_off(2),
            fixture_id: nucleus::new_uid("r").split_off(2),
            repair: false,
            done: false,
            evidence: false,
            mins: 0,
            day: 1,
            remote: false,
            repeat: false,
            assertion: String::new(),
        }
    }
}
impl Task {
    pub(super) fn complete(&mut self) {
        self.done = true;
        if self.mins == 0 {
            self.mins = 15;
        }
    }
    pub(super) fn source(&self) -> String {
        let record = |id: &str, fallback: u8| {
            let uid = format!("r_{id}");
            if nucleus::valid_uid(&uid, "r") {
                uid
            } else {
                format!("r_{fallback:026}")
            }
        };
        let uid = record(&self.task_id, 1);
        let lamp = record(&self.fixture_id, 2);
        let topic = if self.repair { "repair" } else { "reading" };
        let status = if self.done { "done" } else { "open" };
        let note = self
            .assertion
            .chars()
            .filter(|c| c.is_alphanumeric() || " .,?!-".contains(*c))
            .take(80)
            .collect::<String>();
        format!(
            "Porch light (@porch: 0, is #{topic}, #{status} @lamp) {{ {uid}\n{note}\nWork {} min. Day {}. {}\n}} {uid}\n\nPorch fixture (@lamp: 0) {{ {lamp}\nInstalled by the entrance.\n}} {lamp}\n",
            self.mins,
            self.day,
            if self.evidence {
                "Receipt and visitor test attached."
            } else {
                "Evidence pending."
            }
        )
    }
    pub(super) fn matches(&self) -> Result<bool, String> {
        let source = self.source();
        let doc = lingua::parse(&source).map_err(|e| format!("{e:?}"))?;
        let projected = lingua::project(&doc).map_err(|e| format!("{e:?}"))?;
        let r = projected.records.first().ok_or("Missing task")?;
        let t = "2026-01-05T12:00:00-03:00"
            .parse()
            .map_err(|_| "Invalid date")?;
        let quantity = DecimalValue::parse_inferred("0").unwrap();
        let kind = RecordKind::Plain;
        let row = RecordScalarRow {
            uid: r.uid.clone(),
            kind,
            slug: r.slug.clone(),
            head: r.head.clone(),
            body: r.body.clone(),
            quantity,
            start_date: None,
            due_date: None,
            created_at: t,
            updated_at: t,
        };
        let fixture = projected.records.get(1).ok_or("Missing lamp")?;
        let mut scalars = vec![row.clone()];
        scalars.push(RecordScalarRow {
            uid: fixture.uid.clone(),
            slug: fixture.slug.clone(),
            head: fixture.head.clone(),
            body: fixture.body.clone(),
            ..row
        });
        let mut graph = GraphSnapshot::default();
        for r in &projected.records {
            graph.records.push(RecordState {
                uid: r.uid.clone(),
                kind,
                organ_uid: None,
                deleted: false,
                content: Some(RecordContent {
                    slug: r.slug.clone(),
                    head: r.head.clone(),
                    body: r.body.clone(),
                    quantity,
                    unit_uid: None,
                    place_uid: None,
                    extensions: Default::default(),
                }),
            });
        }
        let mut visible = ReadableIdentities::default();
        visible.records.insert(fixture.uid.clone());
        visible.records.insert(r.uid.clone());
        for (i, term) in ["repair", "open", "done", "reading"].iter().enumerate() {
            let uid = format!("c_{:026}", i + 1);
            visible.concepts.insert(uid.clone());
            graph.concepts.push(ConceptState {
                uid: uid.clone(),
                name: term.to_string(),
                parents: Default::default(),
            });
            if let Some(assertion) = r
                .assertions
                .iter()
                .find(|a| a.predicate.trim_start_matches('#') == *term)
            {
                let aid = format!("a_{:026}", i + 1);
                visible.assertions.insert(aid.clone());
                graph.assertions.push(AssertionState {
                    uid: aid,
                    subject_uid: r.uid.clone(),
                    predicate_uid: uid,
                    object_uid: assertion.object_slug.as_ref().map(|_| fixture.uid.clone()),
                    object_uri: None,
                    role: if assertion.identity {
                        AssertionRole::Identity
                    } else {
                        AssertionRole::Ordinary
                    },
                    quantity: None,
                    unit_uid: None,
                });
            }
        }
        let query = Protein {
            source: Source::Record,
            filter: vec![
                Predicate::ConceptIn(format!("c_{:026}", 1)),
                Predicate::Relation {
                    kind: format!("c_{:026}", 2),
                    direction: protein::LinkDirection::Out,
                    other: Some(fixture.uid.clone()),
                },
            ],
            fields: None,
            include: Include::default(),
            aggregate: None,
            order: vec![],
            limit: None,
        };
        let result = record_query::select_records(
            &query,
            &graph,
            &visible,
            &scalars,
            &QueryLimits::default(),
        )
        .map_err(|e| e.to_string())?;
        Ok(matches!(result.rows,QueryRows::Records(v) if v==[r.uid.as_str()]))
    }
}
#[derive(Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Desk {
    task: Task,
    snapshot: Option<Task>,
    student: Option<String>,
    page: u8,
    portuguese: bool,
    alternate: bool,
    moved: bool,
    offline: bool,
    conflict: bool,
    quiz: bool,
    outcome: String,
}
impl Desk {
    fn graph(&self, u: &mut Screen<Self>) {
        let task = &self.task;
        u.group("Porch light    /    Assertion");
        u.button(
            if task.repair {
                "Set reading"
            } else {
                "Set repair"
            },
            |s| s.task.repair = !s.task.repair,
        );
        u.button(
            if task.done {
                "Reopen task"
            } else {
                "Mark done"
            },
            |s| {
                if s.task.done {
                    s.task.done = false
                } else {
                    s.task.complete()
                }
            },
        );
        u.button("Attach evidence", |s| s.task.evidence = true);
        u.input("Work note", &task.assertion, "Update note", |s, text| {
            s.task.assertion = text
        });
        u.button("Move card", |s| s.moved = !s.moved);
        u.hint("The query selects open repairs. Changing the card position only changes the layout. Undo the move, then undo the task change.");
        u.group("Workspace tools");
        for n in [
            "Record Castle",
            "Relation Castle",
            "Protein Castle",
            "Todo",
            "Kanban",
            "Calendar",
            "Time Castle",
        ] {
            u.tool(n);
        }
        let mut a = Art::new();
        let repair = task.repair;
        let done = task.done;
        let result = task.matches();
        let count = match result {
            Ok(m) => usize::from(m).to_string(),
            Err(e) => e,
        };
        a.line(137., 79., 307., 48., MINT, 2.);
        a.line(137., 79., 307., 119., GOLD, 2.);
        a.rect(18., 54., 152., 51., PANEL);
        a.text(38., 86., "Porch light", WHITE, 18);
        a.rect(240., 26., 131., 44., MINT);
        a.rect(240., 96., 131., 44., GOLD);
        a.text(
            260.,
            54.,
            if repair { "#repair" } else { "#reading" },
            BG,
            16,
        );
        a.text(260., 124., if done { "#done" } else { "#open" }, BG, 16);
        a.rect(410., 20., 222., 129., PANEL);
        a.label(430., 52., "PROTEIN   /   live selection");
        a.text(430., 86., "#repair  +  #open", MINT, 17);
        a.text(430., 126., &format!("{count} matching"), WHITE, 20);
        for (i, title) in ["To do", "Done", "Work log"].iter().enumerate() {
            let x = 18. + i as f64 * 208.;
            a.rect(x, 174., 198., 130., PANEL);
            a.label(x + 12., 198., title);
            if i == usize::from(done) {
                let y = if self.moved { 245. } else { 214. };
                a.rect(x + 8., y, 182., 42., if done { MINT } else { SKY });
                a.text(x + 20., y + 26., "Porch light", BG, 17);
            }
        }
        a.text(448., 244., &format!("{} min", task.mins), WHITE, 22);
        a.label(
            448.,
            276.,
            if task.evidence {
                "Evidence attached"
            } else {
                "Evidence pending"
            },
        );
        u.chart("One Record    /    Three projections",a,"Task query",format!("Open repairs {count}   ·   {}   ·   {} min   ·   Fact {}\n{}",if done{"Done"}else{"To do"},task.mins,usize::from(done),task.assertion),"This private graph runs a Protein query over the Lingua Record. The regular Castles open separately and can display your own data.");
    }
    fn learn(&self, u: &mut Screen<Self>) {
        let p = self.page.min(2);
        u.group("Field manual");
        for (i, t) in ["Gate", "Return", "Check"].iter().enumerate() {
            u.button(t, move |s| s.page = i as u8);
        }
        u.button("Translate term", |s| s.portuguese = !s.portuguese);
        u.button("Set assessment", |s| s.quiz = true);
        if self.quiz {
            u.hint("Gate high, lamp dark. At 100 Ω and 5 V, what connection do you check first?");
            u.button("Change battery", |s| {
                s.student = Some("Review the measured supply first.".into())
            });
            u.button("Check return", |s| {
                s.student = Some("Passed · connect the free lead to ground.".into())
            });
        }
        u.tool("Ontology");
        u.tool("Document Viewer Castle");
        u.preset("Ailuros");
        let mut a = Art::new();
        a.rect(24., 22., 602., 275., "#ebdfc4");
        a.line(321., 31., 321., 289., "#bcaf90", 1.);
        a.text(
            47.,
            59.,
            &format!("FIELD TESTS     /     0{}", p + 1),
            BG,
            15,
        );
        let terms = [
            ["Gate", "Porta"],
            ["Return", "Retorno"],
            ["Current", "Corrente"],
        ];
        a.text(
            46.,
            117.,
            terms[p as usize][usize::from(self.portuguese)],
            "#1c605b",
            28,
        );
        let body = [
            [
                "A target charges the node.",
                "The gate reaches 4.92 V.",
                "Is the lamp drawing current?",
            ],
            [
                "The current needs a return.",
                "Look for the blue ground rail.",
                "An open lead reads 0 mA.",
            ],
            [
                "Change only the resistance.",
                "100 Ω gives about 50 mA.",
                "200 Ω gives about 25 mA.",
            ],
        ];
        for (i, t) in body[p as usize].iter().enumerate() {
            a.text(46., 167. + i as f64 * 29., t, BG, 16);
        }
        a.text(347., 59., "PROBE     /     61 ms", BG, 15);
        a.path("M350 136H400V106H567V135H600", "none", "#228779", 3.);
        a.path(
            if p == 1 {
                "M350 229H600"
            } else {
                "M350 229H433V185H573V229H600"
            },
            "none",
            "#b86520",
            3.,
        );
        a.text(351., 271., "Gate   /   lamp current", BG, 15);
        u.chart("Read and teach    /    Circuit notes",a,"Reading",format!("Page {}   ·   {}\n{}",p+1,terms[p as usize][usize::from(self.portuguese)],self.student.as_deref().unwrap_or("No response yet")),"The learner response belongs to this copy. Restart to resume the same page, assessment and response.");
    }
    fn week(&self, u: &mut Screen<Self>) {
        let t = &self.task;
        u.group("Recurring need");
        u.button("Weekly reminder", |s| s.task.repeat = !s.task.repeat);
        u.button("Log 15 minutes", |s| s.task.mins = 15);
        u.button("Finish visit", |s| s.task.complete());
        u.button("Device B", |s| s.task.remote = !s.task.remote);
        u.button("Cross midnight", |s| s.task.day = 2);
        u.button("Replay completion", |s| s.task.complete());
        u.tool("Karma Castle");
        u.tool("Frequency Castle");
        u.tool("Time Castle");
        let mut a = Art::new();
        for week in 0..2 {
            for i in 0..7 {
                let x = 18. + i as f64 * 89.;
                let y = 56. + week as f64 * 114.;
                a.rect(x, y, 80., 103., PANEL);
                a.label(x + 10., y + 25., &format!("Day {}", week * 7 + i + 1));
                if i == 0 && (week == 0 || t.repeat) {
                    a.rect(
                        x + 8.,
                        y + 48.,
                        64.,
                        32.,
                        if week == 0 && t.done { MINT } else { GOLD },
                    );
                    a.text(
                        x + 15.,
                        y + 69.,
                        if week == 0 && t.done { "Done" } else { "Visit" },
                        BG,
                        14,
                    );
                }
                if week == 0 && i + 1 == t.day {
                    a.line(x, y + 99., x + 80., y + 99., SKY, 3.);
                }
            }
        }
        a.label(
            18.,
            30.,
            "Agenda   /   Porto Alegre   ·   one local calendar",
        );
        u.chart("Week    /    One occurrence",a,"Weekly totals",format!("Device {}   ·   Day {}   ·   {} completion   ·   {} work log   ·   {} min\n{}",if t.remote{"B"}else{"A"},t.day,usize::from(t.done),usize::from(t.mins>0),t.mins,if t.repeat{"Next reminder day 8"}else{"No next reminder"}),"A simulated second device replays the same occurrence. Marking it twice never creates a second log or shifts the next reminder.");
    }
    fn backup(&self, u: &mut Screen<Self>) {
        u.group("Private snapshot");
        u.button("Save backup", |s| {
            s.snapshot = Some(s.task.clone());
            s.outcome = "Copy saved in this workspace.".into();
        });
        u.button("Restore backup", |s| {
            if let Some(t) = &s.snapshot {
                s.task = t.clone();
                s.conflict = false;
                s.outcome = "Restored.".into()
            }
        });
        u.button("Edit offline", |s| {
            s.offline = true;
            s.alternate = !s.task.repair;
        });
        u.button("Reconnect", |s| {
            s.conflict = s.offline && s.alternate != s.task.repair;
            s.offline = false;
        });
        u.button("Accept remote", |s| {
            if s.conflict {
                s.task.repair = s.alternate;
                s.conflict = false
            }
        });
        u.button("Keep local", |s| s.conflict = false);
        u.button("Export Lingua", |s| {
            let result = (|| -> std::io::Result<String> {
                let folder = tempfile::Builder::new().prefix("Lince-desk-").tempdir()?;
                std::fs::write(folder.path().join("Porch.lingua"), s.task.source())?;
                Ok(format!("Temporary copy · {}", folder.keep().display()))
            })();
            s.outcome = result.unwrap_or_else(|e| e.to_string());
        });
        u.tool("Sync Castle");
        u.tool("File Explorer Castle");
        let mut a = Art::new();
        let source = self.task.source();
        for (i, t) in source.lines().enumerate() {
            a.text(
                15.,
                45. + i as f64 * 32.,
                t,
                if i == 0 { MINT } else { WHITE },
                13,
            );
        }
        a.line(18., 228., 630., 228., DIM, 1.);
        let same = self
            .snapshot
            .as_ref()
            .is_some_and(|task| task.source() == source);
        a.text(
            18.,
            267.,
            if same {
                "Identical to backup"
            } else {
                "No matching snapshot"
            },
            GOLD,
            17,
        );
        u.chart("Recovery    /    Porch.lingua",a,"Recovery",format!("{}   ·   Backup match {}\n{}",if self.conflict{"Conflict"}else if self.offline{"Offline"}else{"Connected"},same,self.outcome),"Only the sample Record is exported. Copy the temporary file to keep it. Recovery leaves the reader, the learner and layout alone.");
    }
}
impl Lesson for Desk {
    const NAME: &'static str = "Desk";
    const TABS: &'static [&'static str] = &["Task", "Reader", "Week", "Backup"];
    fn show(&self, u: &mut Screen<Self>) {
        match u.page {
            0 => self.graph(u),
            1 => self.learn(u),
            2 => self.week(u),
            _ => self.backup(u),
        }
    }
}
#[test]
fn local_lesson_ids_become_record_links_only_in_the_exported_document() {
    let task = Task::default();
    let settings = serde_json::to_string(&task).unwrap();
    assert!(!settings.contains("r_"));
    let restored: Task = serde_json::from_str(&settings).unwrap();
    assert_eq!(restored.source(), task.source());
    assert_ne!(Task::default().source(), task.source());
    assert_ne!(restored.task_id, restored.fixture_id);
}

#[test]
fn changing_an_assertion_updates_protein() {
    let mut task = Task::default();
    assert!(!task.matches().unwrap());
    task.repair = true;
    assert!(task.matches().unwrap());
    task.complete();
    task.complete();
    assert_eq!(task.mins, 15);
    assert!(!task.matches().unwrap());
}
