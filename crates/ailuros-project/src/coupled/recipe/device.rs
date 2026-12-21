//! Build a typed interface and its keyed occurrence together. A definition
//! declares the physical boundary only. A solver still needs an explicit
//! model and a mapping to that model's local ports.

use crate::{
    endpoints,
    session::{Edit, Session},
};
use lince_kernel::ports::DeviceId;
use lince_scene::{
    doc::{
        self, Definition, DefinitionKind, Direction, DocOp, Interface, Placement, Port, Pose,
        TerminalKind,
    },
    ids::{ObjectId, PortId, RevisionId, SlotId},
};

fn direction(word: &str) -> Result<Direction, String> {
    match word {
        "in" => Ok(Direction::Input),
        "out" => Ok(Direction::Output),
        _ => Err(format!(
            "Use in or out for the signal direction, received {word:?}."
        )),
    }
}

fn port(description: &str) -> Result<Port, String> {
    let mut words = description.split_whitespace();
    let name = words.next().ok_or("Enter a name and kind for each port.")?;
    if name.contains('.') || name.contains('=') {
        return Err(format!("Use a port name without . or = in {name:?}."));
    }
    let id = PortId::generate();
    match words.collect::<Vec<_>>().as_slice() {
        [domain] => {
            let kind = TerminalKind::ALL
                .into_iter()
                .find(|t| t.word() == *domain)
                .ok_or_else(|| format!("{name} has an unknown terminal domain {domain:?}."))?;
            Ok(Port::terminal(id, name.into(), kind, kind.across().into()))
        }
        [way, signal] => {
            if !matches!(*signal, "bool" | "integer" | "count" | "cycles" | "logic4")
                && lince_kernel::units::unit(signal).is_none()
            {
                return Err(format!(
                    "{name} needs a known unit or signal type, received {signal:?}."
                ));
            }
            Ok(Port::directed(
                id,
                name.into(),
                direction(way)?,
                (*signal).into(),
            ))
        }
        [way, "stream", format] => Ok(Port::stream(
            id,
            name.into(),
            direction(way)?,
            (*format).into(),
            (*format).into(),
        )),
        _ => Err(format!(
            "Supply a domain or a direction and type for {name}."
        )),
    }
}

/// Propose a new device in the active assembly. A missing or invalid port
/// rejects the entire proposal before anything is staged.
pub fn place_device(s: &Session, typed_key: &str, declarations: &str) -> Result<Edit, String> {
    let key = typed_key.trim();
    if key.is_empty() || key.contains(['.', ';', '=']) || key.chars().any(char::is_whitespace) {
        return Err("Enter a device key without spaces, dots, semicolons or equals signs.".into());
    }
    if doc::keyed(s.scene(), key).is_some() {
        return Err(format!(
            "Placement key {key} already belongs to another occurrence."
        ));
    }
    let mut ports = Vec::new();
    for declaration in declarations.split(';') {
        if ports.len() == doc::MAX_PORTS {
            return Err(format!(
                "A device accepts at most {} ports.",
                doc::MAX_PORTS
            ));
        }
        let entry = port(declaration)?;
        if ports.iter().any(|p: &Port| p.name == entry.name) {
            return Err(format!("The device already declares port {}.", entry.name));
        }
        ports.push(entry);
    }
    ports.sort_by_key(|p| p.id);
    let interface = Interface { revision: 1, ports };
    let slot = SlotId::generate();
    // The kernel checks units, directions and port counts before publication.
    // Device numbers belong to a graph, flags and labels belong to the design.
    endpoints::device(key, slot, DeviceId(0), &interface).map_err(|e| e.to_string())?;
    let revision = RevisionId::generate();
    let mut placement = Placement::new(revision, Pose::IDENTITY);
    placement.key = Some(key.into());
    Ok(Edit::Scene(vec![
        DocOp::Define {
            key: revision,
            definition: Definition {
                part: ObjectId::generate(),
                name: key.into(),
                kind: DefinitionKind::Device { interface },
                source: None,
                requires: vec![],
                local_only: false,
                slots: Default::default(),
            },
        },
        DocOp::Place { slot, placement },
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        coupled::{
            compile,
            recipe::{Binding, Endpoint, Recipe},
        },
        session::Seed,
    };

    fn add(s: &mut Session, key: &str, ports: &str) {
        let edit = place_device(s, key, ports).unwrap();
        let proposal = s.preview(&edit).unwrap();
        assert!(proposal.conflicts.is_empty());
        s.apply(proposal).unwrap();
    }

    #[test]
    fn keyed_devices_connect_electrical_thermal_mechanical_and_sampled_ports_from_a_blank_assembly()
    {
        let (mut s, _) = Session::new_project("Stand", Seed::Assembly).unwrap();
        for bad in [
            "",
            "v in V; v out V",
            "p therml",
            "sense in invisible",
            "temperature K",
            "frame stream rgb",
            "malformed.name in V",
        ] {
            assert!(place_device(&s, "motor", bad).is_err(), "{bad}");
        }
        assert!(s.scene().placements.is_empty() && s.scene().definitions.is_empty());
        add(
            &mut s,
            "motor",
            "supply electrical; heat thermal; shaft rotation; speed out V; video out stream rgb",
        );
        assert!(place_device(&s, "motor", "return electrical").is_err());
        add(
            &mut s,
            "bench",
            "feed electrical; sink thermal; axis rotation; sample in V; frame in stream rgb",
        );
        let shaft = Endpoint::lookup(&s, " motor.shaft ").unwrap();
        assert!(Endpoint::lookup(&s, "bench.missing").is_err());
        let (object, description) = shaft.placement(&s).unwrap();
        assert!(description.contains("motor.shaft") && description.contains("terminal"));
        let invalid = Binding::new(&s, "motor.shaft", "bench.feed", "base", "+", "0", "0").unwrap();
        let mut r = Recipe::default();
        let why = r
            .propose(&s, &invalid)
            .err()
            .expect("shaft is not a supply");
        assert!(
            why.contains("motor.shaft") && why.contains("bench.feed"),
            "{why}"
        );
        for (a, b) in [("supply", "feed"), ("heat", "sink"), ("shaft", "axis")] {
            let request = Binding::new(
                &s,
                &format!("motor.{a}"),
                &format!("bench.{b}"),
                "base",
                "+",
                "0",
                "0",
            )
            .unwrap();
            let (next, preview) = r.propose(&s, &request).unwrap();
            assert!(
                preview.contains("base frame") && preview.contains("as written"),
                "{preview}"
            );
            r = next;
            assert!(r.propose(&s, &request).is_err(), "duplicate {a}");
        }
        let sense = Binding::new(
            &s,
            "motor.speed",
            "bench.sample",
            "base",
            "-",
            "1000000",
            "25",
        )
        .unwrap();
        let (r, preview) = r.propose(&s, &sense).unwrap();
        assert!(
            preview.contains("V · negated · base frame · every 1000000 ns · delay 25 ns"),
            "{preview}"
        );
        let saved: Recipe = serde_json::from_slice(&r.write().unwrap()).unwrap();
        let compiled = compile(&saved.graph(&s).unwrap()).unwrap();
        assert_eq!(compiled.nodes.len(), 3);
        assert_eq!(compiled.writers.len(), 1);
        // Sort a new key before both devices. The stored endpoints identify
        // the same placements despite their different compiler indices.
        add(&mut s, "a", "enable in bool");
        assert_eq!(object, shaft.placement(&s).unwrap().0);
        assert_eq!(compile(&saved.graph(&s).unwrap()).unwrap().nodes.len(), 3);
        s.undo().unwrap();
        s.undo().unwrap();
        assert!(saved.graph(&s).is_err());
        add(
            &mut s,
            "bench",
            "feed electrical; sink thermal; axis rotation; sample in V; frame in stream rgb",
        );
        let stale = saved
            .graph(&s)
            .err()
            .expect("a new device cannot inherit a binding by name");
        assert!(stale.contains("removed or exchanged"), "{stale}");
        let video = Binding::new(&s, "motor.video", "bench.frame", "base", "+", "0", "0").unwrap();
        let (_, preview) = Recipe::default().propose(&s, &video).unwrap();
        assert!(preview.contains("Frames (rgb)"), "{preview}");
    }
}
