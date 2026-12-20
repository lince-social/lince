//! Resolve local Stepping ports against the compiler's physical solver
//! groups. Terminal potential and flow are internal unknowns of one solver.
//! Directed ports carry SI values. A stream port carries an integer stamp.

use super::*;
use lince_kernel::{Ty, ports::Data};

fn accepts(kind: &Kind, ty: Ty) -> bool {
    match (kind, ty) {
        (Kind::Stream(_), Ty::Int)
        | (Kind::Signal(Data::Int), Ty::Int)
        | (Kind::Signal(Data::Bool), Ty::Bool) => true,
        (Kind::Signal(Data::Real(symbol)), Ty::Real { dim, .. }) => {
            lince_kernel::units::unit(symbol).is_some_and(|(expected, _)| expected == dim)
        }
        _ => false,
    }
}

pub(super) fn install(
    compiled: &Compiled,
    graph: &Graph,
    mut adapters: BTreeMap<DeviceId, Box<dyn Stepping + Send>>,
    local_names: &BTreeMap<End, String>,
    authority: &mut Authority,
    refusals: &mut Vec<Refusal>,
) -> (
    BTreeMap<DeviceId, DomainId>,
    BTreeMap<End, (DomainId, PortId)>,
) {
    let names: BTreeMap<_, _> = graph.nodes.iter().map(|n| (n.device, n)).collect();
    let mut domains = BTreeMap::new();
    let mut ports = BTreeMap::new();
    let groups: BTreeMap<_, _> = compiled
        .groups
        .iter()
        .flat_map(|g| g.iter().map(move |d| (*d, g)))
        .collect();
    let mut done = BTreeSet::new();
    for device in &compiled.order {
        let Some(&group) = groups.get(device) else {
            continue;
        };
        if !done.insert(group[0]) {
            continue;
        }
        let supplied = group
            .iter()
            .copied()
            .filter(|d| adapters.contains_key(d))
            .collect::<Vec<_>>();
        let [owner] = supplied.as_slice() else {
            if supplied.is_empty() {
                refusals.push(Refusal::Launch {
                    ends: group.iter().map(|d| names[d].name.clone()).collect(),
                    why: "No solver adapter for this group".into(),
                });
            } else {
                for e in &graph.edges {
                    if group.contains(&e.from.device)
                        && group.contains(&e.to.device)
                        && names[&e.from.device]
                            .interface
                            .port(e.from.port)
                            .is_some_and(|p| matches!(p.kind, Kind::Terminal(_)))
                    {
                        refusals.push(Refusal::Launch{ends:vec![end_name(&names,e.from),end_name(&names,e.to)],why:"The connected terminals must share a solver. Supply one adapter for the group.".into()});
                    }
                }
            }
            for d in supplied {
                adapters.remove(&d);
            }
            continue;
        };
        let Some(adapter) = adapters.remove(owner) else {
            continue;
        };
        let label = adapter.name().to_owned();
        let mut local = BTreeMap::new();
        let mut shape = vec![format!(
            "{:?} {:?} {:?}",
            adapter.clock(),
            adapter.ports(),
            adapter.feedthrough()
        )];
        for id in group {
            let node = names[id];
            shape.push(format!("{:?} {}", id, node.model_hash));
            for p in &node.interface.ports {
                let expected = match p.direction {
                    Direction::In => Causality::Input,
                    Direction::Out => Causality::Output,
                    Direction::Terminal => continue,
                };
                let end = End {
                    device: *id,
                    port: p.id,
                };
                let local_name = local_names.get(&end).unwrap_or(&p.name);
                let key = if group.len() > 1 {
                    format!("{}.{local_name}", node.name)
                } else {
                    local_name.clone()
                };
                let fault = |why: String| Refusal::Launch {
                    ends: vec![end_name(&names, end), label.clone()],
                    why,
                };
                let mut matches = adapter
                    .ports()
                    .iter()
                    .enumerate()
                    .filter(|(_, q)| q.name == key);
                let Some((at, port)) = matches.next() else {
                    refusals.push(fault(format!("The solver does not expose {key}")));
                    continue;
                };
                let Ok(index) = PortId::try_from(at) else {
                    refusals.push(fault("Local adapter port index is too large".into()));
                    continue;
                };
                if matches.next().is_some() || local.contains_key(&index) {
                    refusals.push(fault(format!("The local binding for {key} is ambiguous")));
                    continue;
                }
                if expected != port.causality || !accepts(&p.kind, port.ty) {
                    refusals.push(fault(format!(
                        "Port {index} requires {expected:?} {:?}, adapter declares {:?} {:?}",
                        p.kind, port.causality, port.ty
                    )));
                    continue;
                }
                shape.push(format!("{end:?}={index}"));
                local.insert(index, end);
            }
        }
        // Verify adapter dependencies before Master indexes into a malformed
        // feedthrough pair. Extra declared edges on the document are conservative.
        for (i, o) in adapter.feedthrough() {
            if adapter
                .ports()
                .get(i as usize)
                .is_none_or(|p| p.causality != Causality::Input)
                || adapter
                    .ports()
                    .get(o as usize)
                    .is_none_or(|p| p.causality != Causality::Output)
            {
                refusals.push(Refusal::Launch {
                    ends: vec![label.clone()],
                    why: format!("Invalid local feedthrough {i} → {o}"),
                });
                continue;
            }
            if let (Some(&a), Some(&b)) = (local.get(&i), local.get(&o))
                && a.device == b.device
                && !names[&a.device]
                    .interface
                    .feedthrough
                    .contains(&(a.port, b.port))
            {
                refusals.push(Refusal::Launch {
                    ends: vec![end_name(&names, a), end_name(&names, b)],
                    why: "Declare this adapter's instantaneous dependency in the interface.".into(),
                })
            }
        }
        let model = digest(shape.iter().map(String::as_str));
        let domain = authority.add(adapter, &model);
        for id in group {
            domains.insert(*id, domain);
        }
        for (index, end) in local {
            ports.insert(end, (domain, index));
        }
    }
    for (d, adapter) in adapters {
        refusals.push(Refusal::Launch {
            ends: vec![format!("device {}", d.0), adapter.name().to_owned()],
            why: "No such device in this graph.".into(),
        })
    }
    (domains, ports)
}

/// Stepping values already use SI units. The document's display conversion
/// never multiplies the solver value a second time. Master::connect checks
/// both the dimensional exponents and the frame on each wire.
pub(super) fn connect(
    authority: &mut Authority,
    ports: &BTreeMap<End, (DomainId, PortId)>,
    edge: &Edge,
    stream: bool,
) -> Result<(), String> {
    let from = *ports
        .get(&edge.from)
        .ok_or("The writer has no local adapter port.")?;
    let to = *ports
        .get(&edge.to)
        .ok_or("The reader has no local adapter port.")?;
    if edge.sign == Sign::Positive && edge.sample_ns == 0 && edge.delay_ns == 0 {
        return authority.connect(from, to).map_err(|e| e.to_string());
    }
    let ty = authority
        .master()
        .domain(from.0)
        .and_then(|d| d.ports().get(from.1 as usize))
        .ok_or("The writer has no local adapter port.")?
        .ty;
    let exchange = lince_kernel::master::Exchange::new(
        ty,
        edge.sign == Sign::Negated,
        edge.sample_ns,
        edge.delay_ns,
    )?;
    let exchange = if stream {
        exchange.idle(Value::Int(-1))?
    } else {
        exchange
    };
    let id = authority.add(
        Box::new(exchange),
        &format!(
            "exchange/1/{ty:?}/{:?}/{}/{}",
            edge.sign, edge.sample_ns, edge.delay_ns
        ),
    );
    authority
        .connect(from, (id, 0))
        .map_err(|e| e.to_string())?;
    authority.connect((id, 1), to).map_err(|e| e.to_string())
}
