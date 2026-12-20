//! Parent connections and independent changes to an existing sheet symbol.
use super::*;

// Match the full printed name. Both parts of a name may themselves contain dots.
pub(super) fn parent(p: &ProjectSheet, label: &str) -> Result<Option<(PinId, Point)>> {
    let root = p.at("/").ok_or("Missing root sheet")?;
    let mut found = None;
    for child in root.sheets() {
        for port in &child.ports {
            if format!("{}.{}", child.name, port.name) != label {
                continue;
            }
            let id = PinId::root(&child.uuid, &port.name);
            if found.is_some()
                || p.parts()?.iter().any(|s| {
                    s.pins
                        .keys()
                        .any(|n| format!("{}.{n}", s.reference) == label)
                })
            {
                return Err(format!(
                    "{label} names several terminals. Rename the instance first."
                ));
            }
            if p.graph().open.contains(&id) {
                return Err(format!("Remove the no-connect marker from {label} first"));
            }
            found = Some((id, port.at));
        }
    }
    Ok(found)
}

pub(super) fn rename(
    p: &ProjectSheet,
    root: &SheetFile,
    name: &str,
    to: &str,
    after: &mut Files,
) -> Result<String> {
    valid(to)?;
    let child = selected(root, name)?;
    if root.sheets().iter().any(|s| s.name == to || s.uuid == to) {
        return Err(format!(
            "Give the instance a new, unique name. {to} is in use."
        ));
    }
    stage(
        root,
        vec![set_property(root, child.node, "Sheetname", to)?],
        p.root(),
        after,
    )?;
    Ok(format!(
        "Rename {} → {to} · /{} · keep annotations and wiring to {}",
        child.name, child.uuid, child.file
    ))
}

fn retitle(sheet: &SheetFile, node: usize, from: &str, to: &str) -> Result<Rewrite> {
    let mut with = take(sheet, node)?;
    if with.text(1) != Some(from) {
        return Err(format!("Expected terminal {from}"));
    }
    let Node::List(parts) = &mut with else {
        return Err("Missing pin name".into());
    };
    parts[1] = word(to);
    Ok(Rewrite::Replace { node, with })
}

pub(super) fn change(
    p: &ProjectSheet,
    root: &SheetFile,
    instance: &str,
    from: &str,
    to: &str,
    after: &mut Files,
) -> Result<String> {
    valid(to)?;
    let child = selected(root, instance)?;
    let s = leaf(p, child)?;
    if occurrences(p)?
        .iter()
        .filter(|(_, _, other)| other.source().file() == s.source().file())
        .count()
        != 1
    {
        return Err(format!(
            "Fork {} first. {} is shared.",
            child.name, child.file
        ));
    }
    let mut pins = child.ports.iter().filter(|port| port.name == from);
    let pin = pins
        .next()
        .ok_or_else(|| format!("No terminal {from} on {}", child.name))?;
    if pins.next().is_some()
        || child.ports.iter().any(|other| other.name == to)
        || s.labels().iter().any(|label| label.text == to)
    {
        return Err(format!(
            "Use a single existing port and a new name. Review {from} and {to} on {}.",
            child.name
        ));
    }
    let labels = s
        .labels()
        .iter()
        .filter(|l| l.kind == LabelKind::Hierarchical && l.text == from)
        .map(|l| retitle(s, l.node, from, to))
        .collect::<Result<Vec<_>>>()?;
    if labels.is_empty() {
        return Err(format!("Missing child terminal {from} in {}", child.file));
    }
    stage(s, labels, &child.file, after)?;
    stage(
        root,
        vec![retitle(root, pin.node, from, to)?],
        p.root(),
        after,
    )?;
    Ok(format!(
        "{} /{} · {from} → {to} on the parent and {} · keep pin {}, connected labels and component identities",
        child.name, child.uuid, child.file, pin.uuid
    ))
}
