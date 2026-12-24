use std::collections::{BTreeMap, BTreeSet};

use lince_ecad::catalogue::{Choice, Fork, Outcome, PAGE_LIMIT, Package, Query, Review};
use lince_ecad::{Board, Design, Document, Instance, Module, Net, Pin};

use super::parts::{LibraryCopy, NONE_OPENED, copies};

pub const TITLE: &str = "Update a library part";
pub const WORKING: &str =
    "Update a library part: comparing the two newest revisions of the opened library…";
pub const NO_THREAD: &str = "Update a library part: the run could not start.";

const PART: u64 = 1;
const GND: u64 = 1;

pub fn showcase() -> (String, Vec<String>) {
    let all = copies();
    let Some(newer) = all.last() else {
        return (format!("{TITLE}: {NONE_OPENED}"), Vec::new());
    };
    let older = all[..all.len() - 1]
        .iter()
        .rev()
        .find(|c| c.catalogue == newer.catalogue && c.revision != newer.revision);
    match older {
        None => (
            format!(
                "{TITLE}: open an earlier release of {} in Ailuros Project too; an update is \
                 reviewed between two revisions of one library, and none is made up",
                newer.catalogue
            ),
            Vec::new(),
        ),
        Some(older) => showcase_on(older, newer),
    }
}

pub(crate) fn showcase_on(older: &LibraryCopy, newer: &LibraryCopy) -> (String, Vec<String>) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => return (format!("{TITLE}: {e}"), Vec::new()),
    };
    let mut lines = Vec::new();
    match runtime.block_on(run(older, newer, &mut lines)) {
        Ok(status) => (status, lines),
        Err(e) => (format!("{TITLE}: {e}"), lines),
    }
}

fn short(hash: &str) -> &str {
    hash.get(..19).unwrap_or(hash)
}

fn circuit() -> Design {
    Design {
        parts: BTreeMap::new(),
        instances: BTreeMap::new(),
        modules: BTreeMap::from([(
            1,
            Module {
                parent: None,
                ports: BTreeMap::new(),
            },
        )]),
        nets: BTreeMap::from([(
            GND,
            Net {
                name: "GND".into(),
                pins: BTreeSet::new(),
            },
        )]),
        wires: BTreeMap::new(),
        board: Board {
            min: [0, 0],
            max: [30_000_000, 14_000_000],
            copper: BTreeMap::new(),
        },
    }
}

fn instance(label: &str, x: i64) -> Instance {
    Instance::placed(PART, 1, label.into(), [x, 5_000_000], [x, 7_000_000])
}

async fn rows(copy: &LibraryCopy) -> Result<Vec<(String, String, Option<String>)>, String> {
    let mut cat = copy.open().await?;
    let mut out = Vec::new();
    loop {
        let page = cat
            .search(&Query {
                offset: out.len(),
                limit: PAGE_LIMIT,
                ..Query::default()
            })
            .await?;
        let done = page.hits.is_empty() || out.len() + page.hits.len() >= page.matches;
        out.extend(
            page.hits
                .into_iter()
                .map(|h| (h.entry.library, h.entry.key, h.entry.revision)),
        );
        if done {
            break;
        }
    }
    cat.close().await?;
    Ok(out)
}

async fn package(copy: &LibraryCopy, library: &str, key: &str) -> Result<Package, String> {
    let mut cat = copy.open().await?;
    let fetched = cat.fetch(library, key).await?;
    cat.close().await?;
    Ok(fetched.package())
}

fn mapping(doc: &Document) -> Result<String, String> {
    let part = doc
        .design()
        .parts
        .get(&PART)
        .ok_or("the part left the document")?;
    Ok(part
        .terminals
        .values()
        .map(|t| {
            format!(
                "pin {} ({}) → model pin {}",
                t.pin,
                t.label,
                t.model_pin.as_deref().unwrap_or("none")
            )
        })
        .collect::<Vec<_>>()
        .join(", "))
}

fn shared(doc: &Document) -> bool {
    [1, 2].into_iter().all(|terminal| {
        let of = |instance| {
            doc.design()
                .select(Pin { instance, terminal })
                .map(|s| s.model_pin.map(String::from))
        };
        of(1).is_some() && of(1) == of(2)
    })
}

fn review_lines(lines: &mut Vec<String>, review: &Review) {
    for c in &review.changes {
        lines.push(format!("Review: {}", c.describe()));
    }
    for r in &review.renamed {
        lines.push(format!("Renamed: {r}"));
    }
    for a in &review.added {
        lines.push(format!("Added: {a}"));
    }
    for r in &review.removed {
        lines.push(format!("Removed: {r}"));
    }
    for n in &review.notices {
        lines.push(format!("Notice: {n}"));
    }
    for p in review.problems() {
        lines.push(format!("Problem: {p}"));
    }
}

async fn run(
    older: &LibraryCopy,
    newer: &LibraryCopy,
    lines: &mut Vec<String>,
) -> Result<String, String> {
    let before = rows(older).await?;
    let after: BTreeMap<(String, String), Option<String>> = rows(newer)
        .await?
        .into_iter()
        .map(|(library, key, revision)| ((library, key), revision))
        .collect();
    let (library, key) = before
        .into_iter()
        .find(|(library, key, revision)| {
            after
                .get(&(library.clone(), key.clone()))
                .is_some_and(|r| r != revision)
        })
        .map(|(library, key, _)| (library, key))
        .ok_or_else(|| {
            format!(
                "no part's revision differs between {} and {}",
                older.folder, newer.folder
            )
        })?;

    let mut fork = Fork::new(package(older, &library, &key).await?)?;
    let pin = fork.pin();
    lines.push(format!(
        "Pinned {} at revision {} · catalogue {} · from {}",
        pin.source,
        pin.revision,
        short(&pin.catalogue_revision),
        older.folder
    ));
    for (kind, path, sha) in &pin.files {
        lines.push(format!("Pinned {} {path} · {}", kind.name(), short(sha)));
    }

    let part = fork.part()?;
    let mut doc = Document::new(114, circuit())?;
    doc.edit(1, |d| {
        lince_ecad::catalogue::place(d, PART, part.clone(), 1, instance("U1", 10_000_000))?;
        lince_ecad::catalogue::place(d, PART, part.clone(), 2, instance("U2", 20_000_000))?;
        d.connect(
            Pin {
                instance: 1,
                terminal: 1,
            },
            GND,
        )?;
        d.connect(
            Pin {
                instance: 2,
                terminal: 1,
            },
            GND,
        )
    })?;
    lines.push(format!(
        "Placed U1 and U2 from one definition · document revision {} · {}",
        doc.revision(),
        mapping(&doc)?
    ));

    let upstream = package(newer, &library, &key).await?;
    lines.push(format!(
        "Upstream {} revision {} fetched from {}",
        upstream.entry.key,
        upstream.entry.revision.as_deref().unwrap_or("not stated"),
        newer.folder
    ));
    let mut review = fork.review(&upstream, &doc, PART)?;
    review_lines(lines, &review);
    let conflicts: Vec<_> = review
        .changes
        .iter()
        .filter(|c| c.outcome == Outcome::Conflict)
        .map(|c| c.key.clone())
        .collect();
    for k in &conflicts {
        review.choose(k, Choice::Local)?;
        lines.push(format!("Kept local: {}", k.describe()));
    }
    let preview = review.preview()?;
    lines.push(format!(
        "Preview, unpublished: version {} · document still at revision {}",
        preview.version,
        doc.revision()
    ));
    let from = pin.revision;
    let accepted = fork.accept(review, &mut doc)?;
    if !shared(&doc) {
        return Err("U1 and U2 no longer share their definition".into());
    }
    let on_gnd = [1, 2].into_iter().all(|instance| {
        doc.design()
            .select(Pin {
                instance,
                terminal: 1,
            })
            .is_some_and(|s| s.net == Some(GND))
    });
    lines.push(format!(
        "Accepted as document revision {}: U1 and U2 {}",
        accepted.revision,
        mapping(&doc)?
    ));
    lines.push(format!(
        "Pinned revision {} · version {} · {}",
        fork.pin().revision,
        accepted.part.version,
        if on_gnd {
            "both first terminals still on GND"
        } else {
            "a first terminal left GND"
        }
    ));
    let to = fork.pin().revision;

    let revision = fork.undo(accepted, &mut doc)?;
    lines.push(format!(
        "Undone as document revision {revision}: pinned revision {}, {}",
        fork.pin().revision,
        mapping(&doc)?
    ));
    if !on_gnd {
        return Err("a first terminal left GND".into());
    }
    Ok(format!(
        "{TITLE}: accepted {key} revision {to} over revision {from}, then undid it"
    ))
}

#[cfg(test)]
mod tests {
    use super::super::parts::samples;

    #[test]
    fn the_showcase_reviews_the_newer_release_accepts_and_undoes() {
        let older = samples::copy(false).unwrap();
        let newer = samples::copy(true).unwrap();
        let (status, lines) = super::showcase_on(&older, &newer);
        assert_eq!(
            status,
            "Update a library part: accepted LED-RED-0603 revision 2 over revision 1, then undid it",
            "{lines:#?}"
        );
        for line in [
            "Review: pin 1 model pin: pinned none · upstream A · local none · taken from upstream",
            "Review: pin 2 model pin: pinned A · upstream K · local A · taken from upstream",
            "Renamed: pin 1 renamed K → CATHODE upstream: still terminal 1, matched by its number, not its name",
            "Accepted as document revision 3: U1 and U2 pin 1 (CATHODE) → model pin A, pin 2 (ANODE) → model pin K",
            "Undone as document revision 4: pinned revision 1, pin 1 (K) → model pin none, pin 2 (A) → model pin A",
        ] {
            assert!(lines.iter().any(|l| l == line), "{line}\n{lines:#?}");
        }
    }
}
