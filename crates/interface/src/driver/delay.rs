use crate::operations::plan::{Accepted, Proposals, S1, S1_LATE, Scenario, b14};
use crate::operations::preview::evaluate;

pub const BENCH: &str = "Delay preview";

pub fn bench() -> (String, Vec<String>) {
    let accepted = match Accepted::new(b14()) {
        Ok(a) => a,
        Err(why) => return (format!("{BENCH}: the plan was refused: {why}"), Vec::new()),
    };
    let before = accepted.inspect();
    let mut scenario = Scenario::branch(accepted.snapshot());
    if let Err(why) = scenario.delay(S1, S1_LATE) {
        return (format!("{BENCH}: {why}"), Vec::new());
    }
    let mut proposals = Proposals::default();
    let Some((status, mut lines)) = evaluate(&scenario, &mut proposals) else {
        return (
            format!("{BENCH}: the calculation left its exact range"),
            Vec::new(),
        );
    };
    lines.push(format!("Accepted ledger before · {}", before.line()));
    let dropped = scenario.discard();
    let proposed = proposals.all().len();
    lines.push(format!(
        "Discarded the scenario · {dropped} {} and {proposed} proposals dropped; nothing \
         ordered, reserved or sent",
        if dropped == 1 { "change" } else { "changes" }
    ));
    let after = accepted.inspect();
    let same = if after == before {
        "unchanged"
    } else {
        "changed"
    };
    lines.push(format!(
        "Accepted ledger after discard · {same} · {}",
        after.line()
    ));
    (
        format!("{status}; accepted ledger {same} after discard"),
        lines,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_leaves_the_accepted_ledger_unchanged() {
        let (status, lines) = bench();
        assert!(
            status.ends_with("swept 4 of 7 events; accepted ledger unchanged after discard"),
            "{status}"
        );
        assert!(lines.iter().any(|l| l.starts_with(
            "Accepted ledger after discard · unchanged · 3 movements, 6 postings, sum 0, 35012 \
             units available · revision "
        )));
        assert!(
            lines.contains(
                &"Discarded the scenario · 1 change and 2 proposals dropped; nothing ordered, \
              reserved or sent"
                    .to_string()
            )
        );
    }
}
