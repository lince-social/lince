//! A quoted service and permission to make the article are distinct.
//! Bind the second workshop's experience to the selected parts and
//! process. Preserve an unsuccessful review as well as a successful one.
use super::*;
use lince_ailuros_package::path::PackagePath;
pub(super) const LIST: &str = "release/kit-list.json";

fn digest(value: impl Serialize) -> Result<String, String> {
    serde_json::to_vec(&value)
        .map(|v| sha256_hex(&v))
        .map_err(|e| e.to_string())
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Review {
    variant: String,
    part: String,
    option: String,
    design: String,
    // Whole cents for the complete batch, excluding the part amount.
    tooling: u64,
    setup: u64,
    labor: u64,
    permission: u64,
    minutes: u64,
    workshop: String,
    evidence: String,
    // Built, inspected, account-free, open export and no consent required.
    findings: [Option<bool>; 5],
}
fn key(id: &str, part: &str, offer: &str) -> Result<Key, String> {
    Key::new("process", &digest((id, part, offer))?)
}
fn design(s: &Session, j: &Job, part: &str, name: &str) -> Result<String, String> {
    let mut inputs = j.read.clone();
    inputs.0.remove(&j.key.path());
    for p in s.sources().keys().filter(|p| {
        p.starts_with("requirements/")
            || p.starts_with("electronics/")
            || p.starts_with("mechanical/")
            || p.starts_with("assembly/")
            || p.as_str() == lince_specimen::properties::library::PATH
    }) {
        inputs.add(s, p)?
    }
    digest((
        inputs,
        &j.v.target,
        &j.v.board,
        &j.bill,
        j.option(part, name)?,
    ))
}
impl Review {
    fn read(s: &Session, j: &Job, part: &str, name: &str) -> Result<Self, String> {
        let record = key(&j.key.id, part, name)?.read::<Self>(s)?;
        if record.variant != j.key.id
            || record.part != part
            || record.option != name
            || record.design != design(s, j, part, name)?
        {
            return Err(
                "The design, supplies or process changed. Revisit the workshop trial.".into(),
            );
        }
        Ok(record)
    }
    fn assess(&self) -> Result<(), String> {
        if self.permission != 0 {
            return Err("A manufacturing permission fee blocks this process.".into());
        }
        if self.workshop.trim().is_empty() || self.evidence.trim().is_empty() {
            return Err(
                "Record another workshop and its dated production and inspection evidence.".into(),
            );
        }
        let criteria = [
            "produced the same revision",
            "inspected the same revision",
            "worked without the original shop account",
            "used no restricted export software",
            "needed no outside consent",
        ];
        for (item, result) in criteria.iter().zip(self.findings) {
            if result != Some(true) {
                return Err(format!(
                    "Workshop trial {} · {item}",
                    if result.is_none() { "open" } else { "failed" }
                ));
            }
        }
        Ok(())
    }
    fn report(&self, parts: u64) -> String {
        let quote = u128::from(parts)
            + u128::from(self.tooling)
            + u128::from(self.setup)
            + u128::from(self.labor);
        let decision = self.assess().err().unwrap_or_else(|| {
            "Workshop trial supports independent production and inspection.".into()
        });
        format!(
            "{} · {} · parts {parts}, tooling {}, setup {}, labor {} cents ({} minutes) · goods and services {quote} cents · separate permission fee {} cents\n{} · {} · {decision}\nDesign {}",
            self.part,
            self.option,
            self.tooling,
            self.setup,
            self.labor,
            self.minutes,
            self.permission,
            self.workshop,
            self.evidence,
            self.design
        )
    }
    fn values(&self) -> [String; 4] {
        [
            format!(
                "{} {} {} {} {}",
                self.tooling, self.setup, self.labor, self.permission, self.minutes
            ),
            self.workshop.clone(),
            self.evidence.clone(),
            self.findings
                .map(|r| match r {
                    Some(true) => "yes",
                    Some(false) => "no",
                    None => "?",
                })
                .join(" "),
        ]
    }
    fn record(
        s: &Session,
        j: &Job,
        part: &str,
        name: &str,
        [amounts, workshop, evidence, answers]: [String; 4],
    ) -> Result<Self, String> {
        let nums = amounts
            .split_whitespace()
            .map(|x| {
                x.parse::<u64>()
                    .map_err(|_| "Quote whole cents and labor minutes.")
            })
            .collect::<Result<Vec<_>, _>>()?;
        let [tooling, setup, labor, permission, minutes]: [u64; 5] = nums
            .try_into()
            .map_err(|_| "Enter tooling, setup, labor and permission cents, then labor minutes.")?;
        let findings = answers
            .split_whitespace()
            .map(|v| match v {
                "yes" => Ok(Some(true)),
                "no" => Ok(Some(false)),
                "?" => Ok(None),
                _ => Err("Answer yes, no or ? for each step."),
            })
            .collect::<Result<Vec<_>, _>>()?
            .try_into()
            .map_err(|_| "Record five answers for the second workshop.")?;
        Ok(Self {
            variant: j.key.id.clone(),
            part: part.into(),
            option: name.into(),
            design: design(s, j, part, name)?,
            tooling,
            setup,
            labor,
            permission,
            minutes,
            workshop,
            evidence,
            findings,
        })
    }
}
pub(super) fn eligible(s: &Session, j: &Job, part: &str, name: &str) -> Result<Review, String> {
    let review = Review::read(s, j, part, name)?;
    review.assess()?;
    let o = j.option(part, name)?;
    if o.approval.trim().is_empty() {
        return Err(
            "Approve the alternative against its specification before selecting it.".into(),
        );
    }
    if j.bill.lines[part]
        .uses
        .iter()
        .any(|u| u.class == "programming")
        && o.origin != Origin::Programmed
    {
        return Err("Use a programmed operation for a firmware occurrence.".into());
    }
    s.verified_review()
        .releasable(&revision(s))
        .map_err(|blocks| {
            format!(
                "Dependency review · {}",
                blocks
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("\n")
            )
        })?;
    Ok(review)
}
pub(super) struct Selected<'a> {
    pub name: &'a str,
    pub offer: &'a Offer,
    pub minutes: u64,
    pub inputs: Inputs,
}
pub(super) fn selected<'a>(s: &Session, j: &'a Job, part: &str) -> Result<Selected<'a>, String> {
    let opts =
        j.v.choices
            .get(part)
            .ok_or_else(|| format!("Choose a process for {part}."))?;
    let (name, offer) = opts.selected()?;
    let review = eligible(s, j, part, name)?;
    if opts.decision.as_deref() != Some(digest(&review)?.as_str()) {
        return Err(format!(
            "Review changed for {part}. Choose the process again."
        ));
    }
    let mut inputs = j.read.clone();
    inputs.add(s, &key(&j.key.id, part, name)?.path())?;
    Ok(Selected {
        name,
        offer,
        minutes: review.minutes,
        inputs,
    })
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    variant: String,
    stamp: String,
}
fn choice(target: &str, board: Option<&str>) -> Result<Key, String> {
    Key::new("handoff", &digest((target, board))?)
}
fn listing(s: &Session, j: &Job) -> Result<(Inputs, Vec<u8>), String> {
    if j.bill.lines.is_empty() {
        return Err("The selected variant contains no fitted parts.".into());
    }
    let mut read = j.read.clone();
    let mut parts = vec![];
    for (part, line) in &j.bill.lines {
        let pick = selected(s, j, part).map_err(|e| format!("{part} · {e}"))?;
        read.include(&pick.inputs)?;
        let o = pick.offer;
        // Quote, labor availability, internal notes and access terms
        // are deliberately excluded from the recipient-facing file.
        parts.push(serde_json::json!({"part":part,"quantity":line.count,"occurrences":line.uses,
            "order":o.sku,"process":o.process,"origin":o.origin,"option":pick.name,
            "inputs_at_stated_yield":o.estimate(line.count)?.gross,"yield_basis_points":o.yield_bp}));
    }
    let json = serde_json::json!({"schema":"ailuros.kit/1","configuration":j.v.target,"variant":j.key.id,"copies":j.v.copies,
        "parts":parts,"unpopulated":j.bill.skipped});
    Ok((
        read,
        serde_json::to_vec_pretty(&json).map_err(|e| e.to_string())?,
    ))
}
pub(in super::super) fn include(
    s: &Session,
    d: &mut Delivery,
    board: Option<&str>,
    paths: &mut BTreeSet<String>,
    quantities: &mut BTreeMap<String, usize>,
    omitted: &mut BTreeSet<String>,
) -> Result<(), String> {
    let chosen = choice(d.kind.id(), board)?;
    if s.bytes_of(&chosen.path()).is_none() {
        return Ok(());
    }
    let pick = chosen.read::<Choice>(s)?;
    let j = Job::read(s, &pick.variant)?;
    let (mut read, bytes) = listing(s, &j)?;
    if j.v.target != d.kind.id()
        || j.v.board.as_deref() != board
        || pick.stamp != digest((&read, sha256_hex(&bytes)))?
    {
        return Err("Revisit the selected manufacturing variant after this change.".into());
    }
    omitted.extend(j.bill.skipped.iter().map(|p| p.choice().to_owned()));
    for (part, line) in &j.bill.lines {
        if is_part(part) {
            quantities.insert(
                part.clone(),
                usize::try_from(line.count)
                    .map_err(|_| "Part count outside the cut-list range.")?,
            );
        }
    }
    read.add(s, &chosen.path())?;
    let mut inputs = vec![];
    for path in read.paths() {
        inputs.push(ObjectRef::source(s.project(), &path).map_err(|e| e.to_string())?);
        paths.insert(path);
    }
    let basis = release::Basis::new(
        "whole units",
        "occurrence IDs and component references in the selected variant",
        "approved workshop process per part, yield in basis points",
    );
    d.files.insert(
        PackagePath::new(LIST).map_err(|e| e.to_string())?,
        Produced::new(bytes, inputs, "ailuros-kit/1", &d.revision).based_on(basis),
    );
    Ok(())
}

pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>, form: Form) {
    let panel = group(w, body, "Workshop independence");
    caption(
        w,
        panel,
        "Use the saved part line and option above. Quote the batch in cents for tooling, setup, labor and manufacturing permission, then labor minutes. The parts amount follows the offer and yield.",
    );
    caption(
        w,
        panel,
        "Record five answers, yes, no or ?. Could the other workshop produce this revision, inspect it, work without the first shop's account, avoid restricted export software and proceed without outside consent?",
    );
    let row = look::wrap_row(w, panel);
    let fields = [
        ("Four costs and minutes", 225.),
        ("Second workshop", 155.),
        ("Dated trial and evidence", 245.),
        ("Five findings", 165.),
    ]
    .map(|(a, c)| forms::input(w, row, a, "", c));
    let row = look::wrap_row(w, panel);
    action(w, row, v, "Record process review", move |w, _, s| {
        let (j, p, n) = form.review(w, s)?;
        let review = Review::record(s, &j, &p, &n, fields.map(|i| text(w, i)))?;
        key(&j.key.id, &p, &n)?.edit(&review)
    });
    let vc = v.clone();
    look::button(w, row, "Load process review", move |w| {
        let Some(shared) = vc.shared(w) else {
            return vc.say(w, "Open a project first.");
        };
        let s = shared.session.borrow();
        match form
            .review(w, &s)
            .and_then(|(j, p, n)| Review::read(&s, &j, &p, &n))
        {
            Ok(r) => {
                for (id, value) in fields.into_iter().zip(r.values()) {
                    w.set_field_text(id, &value);
                }
            }
            Err(e) => vc.say(w, e),
        }
    });
    action(w, row, v, "Choose approved process", move |w, _, s| {
        let (mut j, p, n) = form.review(w, s)?;
        let r = eligible(s, &j, &p, &n)?;
        let selected =
            j.v.choices
                .get_mut(&p)
                .ok_or("Choose a recorded alternative.")?;
        selected.chosen = Some(n);
        selected.decision = Some(digest(&r)?);
        j.edit(s)
    });
    action(w, row, v, "Use variant for handoff", move |w, _, s| {
        let j = form.job(w, s)?;
        let (read, bytes) = listing(s, &j)?;
        choice(&j.v.target, j.v.board.as_deref())?.edit(&Choice {
            variant: j.key.id,
            stamp: digest((read, sha256_hex(&bytes)))?,
        })
    });
    let view = v.clone();
    look::status(w, panel, "Workshop quotation and decision", move |w| {
        let Some(shared) = view.shared(w) else {
            return Arc::from("No project opened.");
        };
        let _ = w.get(shared.turn);
        let [id, p, n] = [form.id, form.part, form.name].map(|i| forms::text(w, i));
        let s = shared.session.borrow();
        Arc::from(
            (|| -> Result<String, String> {
                let j = Job::read(&s, id.trim())?;
                let part = j.part(p.trim())?;
                let name = n.trim();
                let cost = j
                    .option(&part, name)?
                    .estimate(j.bill.lines[&part].count)?
                    .cost;
                let review = Review::read(&s, &j, &part, name)?;
                let selected = selected(&s, &j, &part)
                    .map_or_else(|e| e, |v| format!("Selected · {}", v.name));
                Ok(format!("{}\n{selected}", review.report(cost)))
            })()
            .unwrap_or_else(|e| e),
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn workshop_permission_is_separate_from_the_quote() {
        let mut r = Review {
            variant: "kit".into(),
            part: "plate".into(),
            option: "milled".into(),
            design: "rev".into(),
            tooling: 150,
            setup: 225,
            labor: 750,
            permission: 20,
            minutes: 15,
            workshop: "Another shop".into(),
            evidence: "trial a".into(),
            findings: [Some(true); 5],
        };
        let text = r.report(1000);
        assert!(text.contains("services 2125 cents") && text.contains("permission fee 20 cents"));
        assert!(r.assess().is_err());
        r.permission = 0;
        assert!(r.assess().is_ok());
        for i in 0..5 {
            r.findings[i] = None;
            assert!(r.assess().is_err());
            r.findings[i] = Some(false);
            assert!(r.assess().is_err());
            r.findings[i] = Some(true);
        }
    }
}
