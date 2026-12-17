//! A behavior binding pins a source revision and keeps the editable document cold until opened.
//!
//! [`Package::bind`] is the B43 `movement-contact/1` case. [`bind_model`] binds any model name
//! to any module with its own declared ports, and [`Package::outputs`] names everything that
//! crosses the boundary, so a fidelity policy can check that a substitute supplies all of it.
use super::*;
use lince_kernel::{
    ports::{Data, Interface, Port},
    sensor,
};
pub use lince_kernel::ports::Direction;
use sha2::{Digest, Sha256};

const MODEL: &str = "movement-contact/1";
/// One port of a bound boundary: its name and whether the model writes it.
///
/// The direction is carried as a `bool` rather than a [`Direction`] because a functional
/// boundary has only two: [`bind_model`] refuses `Direction::Terminal` by name on the way in,
/// and [`interface_for`] reads `output` to pick `Port::output` or `Port::input` — the kernel
/// keeps `Port::new` private, so a direction value could not be handed to it anyway.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortSpec {
    pub name: String,
    pub output: bool,
}
/// The ports a `movement-contact/1` package binds.
fn movement_ports() -> Vec<PortSpec> {
    vec![
        PortSpec {
            name: "movement".into(),
            output: false,
        },
        PortSpec {
            name: "out".into(),
            output: true,
        },
    ]
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    schema: u8,
    model: String,
    module: Id,
    revision: u64,
    hash: [u8; 32],
    source: Vec<u8>,
    /// The declared boundary. A package written before schema 2 carries the movement ports.
    #[serde(default = "movement_ports")]
    ports: Vec<PortSpec>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortRef {
    pub pin: Pin,
    pub symbol: String,
    pub pad: String,
    pub net: Option<Id>,
    pub board_at: Point,
}
pub fn interface() -> Result<Interface> {
    Interface::new(
        MODEL,
        vec![
            Port::input(0, "movement", Data::Bool),
            Port::output(1, "out", Data::Bool),
        ],
        &[(0, 1)],
    )
    .map_err(|e| format!("{e:?}"))
}
/// The typed interface of `model` over `ports`: every input can change every output with no
/// delay, which is the only feedthrough a boundary of truth values can declare.
pub fn interface_for(model: &str, ports: &[PortSpec]) -> Result<Interface> {
    if model.trim().is_empty() || ports.is_empty() || ports.len() > 64 {
        return Err("a bound model names itself and 1 to 64 ports".into());
    }
    let typed: Vec<Port> = ports
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let id = i as u16;
            if p.output {
                Port::output(id, &p.name, Data::Bool)
            } else {
                Port::input(id, &p.name, Data::Bool)
            }
        })
        .collect();
    let mut feedthrough = Vec::new();
    for (i, p) in ports.iter().enumerate() {
        if p.output {
            continue;
        }
        for (j, q) in ports.iter().enumerate() {
            if q.output {
                feedthrough.push((i as u16, j as u16));
            }
        }
    }
    Interface::new(model, typed, &feedthrough).map_err(|e| format!("{e:?}"))
}
fn validate_ports(d: &Document, module: Id, model: &str, ports: &[PortSpec]) -> Result<()> {
    let exposed = &d
        .design()
        .modules
        .get(&module)
        .ok_or("missing module")?
        .ports;
    let mut bound = BTreeSet::new();
    for spec in ports {
        let p = *exposed
            .get(&spec.name)
            .ok_or_else(|| format!("missing {} port", spec.name))?;
        if d.design().select(p).and_then(|s| s.net).is_none() {
            return Err(format!("disconnected {}", spec.name));
        }
        if !bound.insert(p) {
            return Err("input and output share a terminal".into());
        }
    }
    interface_for(model, ports)?;
    Ok(())
}
fn validate(d: &Document, module: Id) -> Result<()> {
    validate_ports(d, module, MODEL, &movement_ports())
}
impl Package {
    pub fn bind(d: &Document, module: Id) -> Result<Self> {
        validate(d, module)?;
        let source = d.save()?;
        Ok(Self {
            schema: 1,
            model: MODEL.into(),
            module,
            revision: d.revision(),
            hash: Sha256::digest(&source).into(),
            source,
            ports: movement_ports(),
        })
    }
    /// The declared model name.
    pub fn model(&self) -> &str {
        &self.model
    }
    /// Everything this boundary writes. A substitute must supply all of it before it can
    /// replace the subtree.
    pub fn outputs(&self) -> Vec<String> {
        self.ports
            .iter()
            .filter(|p| p.output)
            .map(|p| p.name.clone())
            .collect()
    }
    /// The declared ports, in order.
    pub fn ports(&self) -> &[PortSpec] {
        &self.ports
    }
    pub fn source(&self) -> Result<Document> {
        let d = Document::reopen(&self.source)?;
        if d.revision() != self.revision {
            return Err("implementation revision mismatch".into());
        }
        Ok(d)
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn probe(&self, d: &Document, name: &str) -> Result<PortRef> {
        if d.revision() != self.revision || <[u8; 32]>::from(Sha256::digest(d.save()?)) != self.hash
        {
            return Err("board binding needs renewed evidence".into());
        }
        let p = *d.design().modules[&self.module]
            .ports
            .get(name)
            .ok_or("unknown port")?;
        let s = d.design().select(p).ok_or("missing pin")?;
        Ok(PortRef {
            pin: p,
            symbol: s.symbol_pin.into(),
            pad: s.footprint_pad.into(),
            net: s.net,
            board_at: s.board_at,
        })
    }
    pub fn save(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(|e| e.to_string())
    }
    pub fn reopen(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > 8 * 1024 * 1024 {
            return Err("module package limit".into());
        }
        let p: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if p.schema != 1
            || p.model.trim().is_empty()
            || <[u8; 32]>::from(Sha256::digest(&p.source)) != p.hash
        {
            return Err("unsupported or damaged package".into());
        }
        validate_ports(&p.source()?, p.module, &p.model, &p.ports)?;
        Ok(p)
    }
    /// Expose B43's stimulus on the same design being routed.
    pub fn expose_b43_movement(s: &mut Design) -> Result<()> {
        let module = s.modules.get_mut(&1).ok_or("missing B43 module")?;
        module.ports.insert(
            "movement".into(),
            Pin {
                instance: 2,
                terminal: 1,
            },
        );
        Ok(())
    }
    pub fn fixture() -> Result<Self> {
        let mut d = Document::reopen(include_bytes!("../tests/fixtures/b43.json"))?;
        d.edit(d.revision(), Self::expose_b43_movement)?;
        Self::bind(&d, 1)
    }
}
/// Bind `model` to `module` over `ports`: the general case of [`Package::bind`]. Every named
/// port must be exposed by the module and connected to a net, and no two may share a terminal.
pub fn bind_model(
    d: &Document,
    module: Id,
    model: &str,
    ports: &[(&str, Direction)],
) -> Result<Package> {
    let specs: Vec<PortSpec> = ports
        .iter()
        .map(|(name, direction)| match direction {
            Direction::Terminal => Err(format!(
                "port {name} is a physical terminal; a functional boundary binds signals"
            )),
            other => Ok(PortSpec {
                name: (*name).to_owned(),
                output: *other == Direction::Out,
            }),
        })
        .collect::<Result<_>>()?;
    validate_ports(d, module, model, &specs)?;
    let source = d.save()?;
    Ok(Package {
        schema: 1,
        model: model.to_owned(),
        module,
        revision: d.revision(),
        hash: Sha256::digest(&source).into(),
        source,
        ports: specs,
    })
}

/// One occurrence holds no board source decode, solver or worker. Input is a swept motion
/// segment in metres; a crossing of the one-metre detection zone holds OUT high for 100 ms.
#[derive(Default, Clone, Debug)]
pub struct Movement {
    pub now: u64,
    pub until: u64,
}
impl Movement {
    pub fn high(&self) -> bool {
        self.now < self.until
    }
    pub fn sample(&mut self, end: u64, x: f64, v: f64) -> Result<bool> {
        if end < self.now || !x.is_finite() || !v.is_finite() {
            return Err("invalid motion sample".into());
        }
        if let Some(t) = sensor::time_of_entry(self.now, x, v, 0., 1.).filter(|&t| t <= end) {
            self.until = self.until.max(t.saturating_add(100_000_000));
        }
        self.now = end;
        Ok(self.high())
    }
}
/// Hosted observation does not grant mutation. Callers supply the session's resolved grant.
pub fn edit_source(
    d: &mut Document,
    may_edit: bool,
    revision: u64,
    op: impl FnOnce(&mut Design) -> Result<()>,
) -> Result<()> {
    if !may_edit {
        return Err("Board edit denied".into());
    }
    d.edit(revision, op)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_occurrences_reopen_and_cross_probe() {
        let p = Package::fixture().unwrap();
        let restored = Package::reopen(&p.save().unwrap()).unwrap();
        let mut d = restored.source().unwrap();
        assert_eq!(restored.probe(&d, "out").unwrap().pin.instance, 6);
        let (mut a, b) = (Movement::default(), Movement::default());
        assert!(a.sample(100_000_000, -0.05, 1.).unwrap());
        assert!(!b.high());
        let rev = d.revision();
        assert!(edit_source(&mut d, false, rev, |_| Ok(())).is_err());
        edit_source(&mut d, true, rev, |_| Ok(())).unwrap();
        assert!(restored.probe(&d, "out").is_err());
    }
}
