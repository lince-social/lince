//! Losing a supply, boot medium or host can disable another supply.
//! Follow those edges together, once per placement, for both previews.
use super::*;

pub(super) fn hosts(system: &SystemRecord) -> BTreeSet<&str> {
    system
        .parts
        .iter()
        .filter(|p| p.kind == PartKind::Host)
        .map(|p| p.placement.as_str())
        .chain(
            system
                .sockets
                .iter()
                .filter(|s| s.capabilities.contains("host"))
                .map(|s| s.placement.as_str()),
        )
        .filter(|name| *name != HOST)
        .collect()
}

/// The generic host names a specific placement only if it is unambiguous.
/// A part whose independence is unknown cannot promise uninterrupted service.
pub(super) fn propagate(
    system: &SystemRecord,
    down: &mut BTreeSet<String>,
    power: Option<(&PowerRecord, &Account)>,
    mut report: impl FnMut(String),
) {
    let hosts = hosts(system);
    let host = hosts.first().copied().filter(|_| hosts.len() == 1);
    let mut unplaced = BTreeSet::new();
    let mut queue = down.iter().cloned().collect::<Vec<_>>();
    while let Some(placement) = queue.pop() {
        let mut stop = |name: &str, reason: Option<String>| {
            if down.insert(name.to_owned()) {
                if let Some(reason) = reason {
                    report(format!("{name}: {reason}"));
                }
                queue.push(name.to_owned());
            }
        };
        if placement == HOST || Some(placement.as_str()) == host {
            stop(HOST, None);
            if let Some(host) = host {
                stop(host, None);
            }
            for part in &system.parts {
                if part.kind == PartKind::Host {
                    continue;
                }
                let why = match part.keeps_running {
                    Some(true) => continue,
                    Some(false) => "stops when the host stops",
                    None => "whether it keeps running without the host is unknown",
                };
                stop(&part.placement, Some(why.to_owned()));
            }
        }
        for part in &system.parts {
            if part
                .boot
                .iter()
                .any(|p| p != OWN_FIRMWARE && p == &placement)
            {
                stop(
                    &part.placement,
                    Some(format!("cannot boot without {placement}")),
                );
            }
        }
        let Some((record, account)) = power else {
            continue;
        };
        for supply in system.power.iter().filter(|p| p.placement == placement) {
            let part = &supply.part;
            let source = record.supply.as_ref().is_some_and(|s| &s.plus.part == part);
            for load in &account.loads {
                if &load.part == part || !(source || load.via.contains(part)) {
                    continue;
                }
                let mut linked = false;
                for fed in system.power.iter().filter(|p| p.part == load.part) {
                    linked = true;
                    stop(
                        &fed.placement,
                        Some(format!("loses power through {part} ({placement})")),
                    );
                }
                if !linked {
                    // Record an unplaced electrical load without inventing a module for it.
                    unplaced.insert(format!(
                        "load {} loses power through {part}; no placement is linked to it",
                        load.part
                    ));
                }
            }
        }
    }
    for note in unplaced {
        report(note);
    }
}
