use lince_spaces::simulation::{Evidence, Pages};
use nucleus::simulation::Observation;
use simulation::artifacts::Bundle;
use std::sync::Arc;

struct Book {
    bundle: Bundle,
    timeline: Vec<usize>,
}
pub(super) fn pages(bundle: Bundle) -> Arc<dyn Pages> {
    let timeline = bundle
        .events
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            matches!(
                e.observation,
                Observation::CommittedQuantity { .. } | Observation::LoanQuantity { .. }
            )
            .then_some(i)
        })
        .collect();
    Arc::new(Book { bundle, timeline })
}
impl Pages for Book {
    fn page(&self, section: Evidence, index: usize) -> (usize, String) {
        let b = &self.bundle;
        let count = match section {
            Evidence::Result | Evidence::Scenario => 1,
            Evidence::Events => b.events.len(),
            Evidence::Timeline => self.timeline.len(),
            Evidence::Cycles => b.result.cycles.len(),
            Evidence::Findings => b.findings.len(),
            Evidence::Records => b.records.len(),
        };
        let pages = count.max(1).div_ceil(20);
        let from = index.min(pages - 1) * 20;
        let range = from..(from + 20).min(count);
        let content = match section {
            Evidence::Result => serde_json::to_string_pretty(&serde_json::json!({
                "result":b.result, "checks":b.scenario.checks,"cost":b.cost,"build":b.manifest.build,
                "sources":b.manifest.sources,"capture_budget_exhausted":b.record_budget_exhausted,
            })),
            Evidence::Scenario => serde_json::to_string_pretty(&b.scenario),
            Evidence::Records => serde_json::to_string_pretty(&b.records[range]),
            Evidence::Findings => serde_json::to_string_pretty(&b.findings[range]),
            Evidence::Events => serde_json::to_string_pretty(&b.events[range]),
            Evidence::Timeline => Ok(self.timeline[range]
                .iter()
                .filter_map(|&i| {
                    let e = &b.events[i];
                    let (unit, record, before, after, at) = match &e.observation {
                        Observation::CommittedQuantity {
                            record,
                            before,
                            after,
                            at_ms,
                            ..
                        } => ("stored", record, before, after, at_ms),
                        Observation::LoanQuantity {
                            record,
                            before,
                            after,
                            at_ms,
                            ..
                        } => ("available", record, before, after, at_ms),
                        _ => return None,
                    };
                    Some(format!(
                        "{} · {} · {} · {unit}: {} → {} {}",
                        chrono::DateTime::from_timestamp_millis(*at)
                            .map_or_else(|| at.to_string(), |d| d.to_rfc3339()),
                        e.cell,
                        record.as_str(),
                        before.value,
                        after.value,
                        after.unit.as_ref().map_or("", |u| u.as_str())
                    ))
                })
                .collect::<Vec<_>>()
                .join("\n")),
            Evidence::Cycles => Ok(if count == 0 {
                "No Rule cycles observed".into()
            } else {
                b.result.cycles[range]
                    .iter()
                    .map(super::cycles::describe)
                    .collect::<Vec<_>>()
                    .join("\n\n")
            }),
        };
        (pages, content.unwrap_or_else(|e| e.to_string()))
    }
}
