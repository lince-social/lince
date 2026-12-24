use lince_content::world::World;

pub fn open(w: &mut World) {
    super::panel::open(w);
}

pub(super) fn said(report: &serde_json::Value, path: &str) -> String {
    let count = |key: &str| {
        report
            .get(key)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    };
    let (passed, failed) = (count("passed"), count("failed"));
    let first = report
        .get("cases")
        .and_then(serde_json::Value::as_array)
        .and_then(|cases| {
            cases
                .iter()
                .find(|c| c.get("passed").and_then(serde_json::Value::as_bool) != Some(true))
        });
    match first {
        None => format!("Laboratory: {passed} of {passed} cases passed. Report: {path}"),
        Some(case) => {
            let text = |pointer: &str| {
                case.pointer(pointer)
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
            };
            let line = case
                .pointer("/failure/line")
                .and_then(serde_json::Value::as_u64)
                .map(|l| format!(":{l}"))
                .unwrap_or_default();
            format!(
                "Laboratory: {failed} of {} cases failed. {}: {}{line}: {}. Report: {path}",
                passed + failed,
                text("/case"),
                text("/failure/file"),
                text("/failure/reason")
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_is_said_in_one_line() {
        let all = serde_json::json!({ "passed": 3, "failed": 0, "cases": [{ "case": "a", "passed": true }] });
        assert_eq!(
            said(&all, "/tmp/r.json"),
            "Laboratory: 3 of 3 cases passed. Report: /tmp/r.json"
        );
        let one = serde_json::json!({ "passed": 2, "failed": 1, "cases": [{ "case": "a", "passed": true }, { "case": "b", "passed": false, "failure": { "file": "cases/b.case", "line": 7, "reason": "no button “Run”" } }] });
        assert_eq!(
            said(&one, "/tmp/r.json"),
            "Laboratory: 1 of 3 cases failed. b: cases/b.case:7: no button “Run”. Report: /tmp/r.json"
        );
    }
}
