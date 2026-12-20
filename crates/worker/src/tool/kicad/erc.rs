//! Read KiCad's versioned JSON ERC report. Missing lists must never look like zero findings.
use std::{collections::BTreeSet, path::Path};

use serde::Deserialize;

use super::{REVIEWED, ReadLimits, text};

#[derive(Deserialize)]
struct Report {
    #[serde(rename = "$schema")]
    schema: String,
    coordinate_units: String,
    kicad_version: String,
    source: String,
    sheets: Vec<Sheet>,
}

#[derive(Deserialize)]
struct Sheet {
    path: String,
    uuid_path: String,
    violations: Vec<Violation>,
}

#[derive(Deserialize)]
struct Violation {
    #[serde(rename = "type")]
    kind: String,
    description: String,
    severity: String,
    items: Vec<Member>,
}

#[derive(Deserialize)]
struct Member {
    description: String,
    uuid: String,
}

pub(super) fn validate(name: &str, bytes: &[u8]) -> Result<(), String> {
    text(name, bytes)?;
    read_erc(bytes, ReadLimits::DEFAULT).map(drop)
}
pub(super) fn diagnose(_: &str, bytes: &[u8]) -> Vec<String> {
    read_erc(bytes, ReadLimits::DEFAULT).unwrap_or_else(|why| vec![why])
}

fn field(value: &str, max: usize) -> Result<(), String> {
    if value.trim().is_empty() || value.len() > max || value.chars().any(char::is_control) {
        return Err("The electrical report has an empty, unsafe or oversized field".into());
    }
    Ok(())
}

/// Each line identifies the sheet and all the objects KiCad named in one finding.
/// Retain the original JSON as evidence alongside these bounded messages.
pub fn read_erc(bytes: &[u8], limits: ReadLimits) -> Result<Vec<String>, String> {
    if bytes.len() > limits.max_bytes {
        return Err("Electrical report exceeds the byte limit".into());
    }
    let report: Report =
        serde_json::from_slice(bytes).map_err(|e| format!("Incomplete electrical report ({e})"))?;
    if report.schema != "https://schemas.kicad.org/erc.v1.json"
        || report.coordinate_units != "mm"
        || !REVIEWED.contains(&report.kicad_version.as_str())
        || Path::new(&report.source)
            .file_name()
            .and_then(|s| s.to_str())
            != Some("project.kicad_sch")
        || report.sheets.is_empty()
        || report.sheets.len() > limits.max_nets
    {
        return Err("Unexpected electrical report version, units, source or sheet count".into());
    }
    let mut paths = BTreeSet::new();
    let mut root = false;
    let mut count = 0;
    let mut size = 0;
    let mut findings = Vec::new();
    for sheet in report.sheets {
        field(&sheet.path, 1024)?;
        field(&sheet.uuid_path, 1024)?;
        if !sheet.path.starts_with('/')
            || !sheet.uuid_path.starts_with('/')
            || sheet.uuid_path.len() < 2
            || sheet.uuid_path.matches('/').count() > limits.max_depth
            || !paths.insert(sheet.uuid_path)
            || (sheet.path == "/" && root)
        {
            return Err("Invalid or repeated electrical report sheet".into());
        }
        root |= sheet.path == "/";
        for v in sheet.violations {
            count += 1 + v.items.len();
            if count > limits.max_nodes
                || !matches!(
                    v.severity.as_str(),
                    "warning" | "error" | "exclusion" | "excluded" | "info"
                )
            {
                return Err("Too many electrical report entries or unknown severity".into());
            }
            field(&v.kind, 256)?;
            field(&v.description, 4096)?;
            let mut line = format!(
                "{} · {} [{}] {}",
                sheet.path, v.severity, v.kind, v.description
            );
            for member in v.items {
                field(&member.description, 4096)?;
                field(&member.uuid, 128)?;
                line.push_str(&format!(" · {} ({})", member.description, member.uuid));
            }
            size += line.len();
            if size > limits.max_bytes {
                return Err("Electrical report exceeds the display limit".into());
            }
            findings.push(line);
        }
    }
    if !root {
        return Err("Missing root sheet in electrical report".into());
    }
    Ok(findings)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn electrical_report_needs_its_own_source_and_explicit_findings() {
        let mut source = serde_json::json!({
            "$schema":"https://schemas.kicad.org/erc.v1.json","coordinate_units":"mm",
            "source":"project.kicad_sch","kicad_version":"10.0.1",
            "sheets":[{"path":"/","uuid_path":"/divider","violations":[]}]
        });
        let read = |s: &serde_json::Value| read_erc(s.to_string().as_bytes(), ReadLimits::DEFAULT);
        assert_eq!(read(&source).unwrap(), Vec::<String>::new());
        let v = serde_json::json!({"type":"pin_not_connected","severity":"error","description":"Disconnected",
                              "items":[{"description":"J1.2","uuid":"terminal-2"}]});
        source["sheets"][0]["violations"] = serde_json::json!([v]);
        assert!(read(&source).unwrap()[0].contains("J1.2 (terminal-2)"));
        source["source"] = "other.kicad_sch".into();
        assert!(read(&source).is_err());
        source["source"] = "project.kicad_sch".into();
        source["sheets"][0]
            .as_object_mut()
            .unwrap()
            .remove("violations");
        assert!(read(&source).is_err());
    }
}
