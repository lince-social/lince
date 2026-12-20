//! State transfer must preserve the identities and polarity of the
//! capacitors and inductors whose voltage and current the solver carries.
use super::{BTreeMap, Element, ElementId, Group, Live, Model};

impl Live {
    pub(crate) fn storage(&self) -> BTreeMap<ElementId, String> {
        let map = &self.compiled.checked.map;
        let mut identities = BTreeMap::new();
        for e in &self.circuit.elements {
            let kind = match e.model {
                Model::Capacitor { .. } => "charge",
                Model::Inductor { .. } => "flux",
                _ => continue,
            };
            let part = map.part_of(e.id).map(|p| &p.terminals);
            let primitive = self.bindings().values().find_map(|b| {
                if b.refused.is_some() {
                    return None;
                }
                let i = usize::try_from(e.id.checked_sub(b.key.first_element)?).ok()?;
                let spec = b.definition.elements.get(i)?;
                Some((&b.definition.id, &spec.id, &spec.pins))
            });
            identities.insert(
                e.id,
                format!("{kind} {} {} {part:?} {primitive:?}", e.a, e.b),
            );
        }
        identities
    }
}

/// Work on a private group. A value change projects all stored energy
/// through one edit. Remove and insert only when the topology changes.
pub(super) fn revise(
    group: &mut Group,
    had: &[Element],
    want: &[Element],
    meter: ElementId,
) -> Option<(usize, usize)> {
    let same = |a: &Element, b: &Element| {
        a.id == b.id
            && a.a == b.a
            && a.b == b.b
            && std::mem::discriminant(&a.model) == std::mem::discriminant(&b.model)
    };
    let old: BTreeMap<_, _> = had
        .iter()
        .filter(|e| e.id != meter)
        .map(|e| (e.id, e))
        .collect();
    let next: BTreeMap<_, _> = want.iter().map(|e| (e.id, e)).collect();
    let mut removed = 0;
    for e in had {
        if e.id == meter || !next.get(&e.id).is_some_and(|n| same(e, n)) {
            group.remove(group.revision(), e.id).ok()?;
            if e.id != meter {
                removed += 1
            }
        }
    }
    let mut inserted = 0;
    let mut edits = Vec::new();
    for e in want {
        if let Some(o) = old.get(&e.id).filter(|o| same(o, e)) {
            if o.model != e.model {
                edits.push((e.id, e.model));
            }
        } else {
            group.insert(group.revision(), *e).ok()?;
            inserted += 1;
        }
    }
    if !edits.is_empty() {
        group.edit_batch(group.revision(), &edits).ok()?;
    }
    Some((removed, inserted))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changing_capacitance_keeps_the_charged_voltage() {
        let mut parts = [
            Element {
                id: 1,
                a: 1,
                b: 0,
                model: Model::Voltage { volts: 5. },
            },
            Element {
                id: 2,
                a: 1,
                b: 2,
                model: Model::Resistor { ohms: 1000. },
            },
            Element {
                id: 3,
                a: 2,
                b: 0,
                model: Model::Capacitor {
                    farads: 1e-6,
                    initial_volts: 0.,
                },
            },
        ];
        let mut group = lince_network_solver::groups(1, 1, &parts, &[0])
            .unwrap()
            .remove(0);
        group.advance_to(1_000_000).unwrap();
        let voltage = group.volts(2).unwrap();
        assert!(voltage > 0. && voltage < 5.);
        let had = group.elements();
        parts[2].model = Model::Capacitor {
            farads: 2e-6,
            initial_volts: 0.,
        };
        assert_eq!(revise(&mut group, &had, &parts, 4), Some((0, 0)));
        assert!((voltage - group.volts(2).unwrap()).abs() < 1e-9);
        group.advance_to(2_000_000).unwrap();
        assert!(group.volts(2).unwrap() > voltage);
    }
}
