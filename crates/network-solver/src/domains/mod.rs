//! Read-only catalogue of lumped models. The port vocabulary exists even before
//! a domain provider registers a model. Each registration owns its evidence.
pub mod fixtures;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Domain {
    Electrical,
    Thermal,
    Rotation,
    Translation,
    Hydraulic,
    Stock,
    Signal,
}

pub struct Ports {
    pub name: &'static str,
    pub across: &'static str,
    pub through: Option<&'static str>,
    pub law: &'static str,
}

impl Domain {
    pub const ALL: [Self; 7] = [
        Self::Electrical,
        Self::Thermal,
        Self::Rotation,
        Self::Translation,
        Self::Hydraulic,
        Self::Stock,
        Self::Signal,
    ];

    /// At a physical node the across value is shared and incoming through
    /// values sum to zero. Branch through values are positive from A to B.
    pub fn ports(self) -> Ports {
        let (name, across, through, law) = match self {
            Self::Electrical => (
                "Electrical",
                "Voltage (V)",
                Some("Current (A)"),
                "Kirchhoff voltage and current laws",
            ),
            Self::Thermal => (
                "Thermal",
                "Temperature (K)",
                Some("Heat flow (W)"),
                "Energy balance",
            ),
            Self::Rotation => (
                "Rotation",
                "Angular velocity (rad/s)",
                Some("Torque (N·m)"),
                "Angular momentum balance",
            ),
            Self::Translation => (
                "Translation",
                "Velocity (m/s)",
                Some("Force (N)"),
                "Linear momentum balance",
            ),
            Self::Hydraulic => (
                "Hydraulic",
                "Pressure (Pa)",
                Some("Volume flow (m³/s)"),
                "Volume conservation",
            ),
            Self::Stock => (
                "Stock and flow",
                "Stock level (kg in B54)",
                Some("Net rate (kg/s in B54)"),
                "Stock change equals integrated net inflow",
            ),
            Self::Signal => (
                "Signal",
                "Signal value (declared unit)",
                None,
                "Directed signal updates",
            ),
        };
        Ports {
            name,
            across,
            through,
            law,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Exhibit {
    pub title: &'static str,
    pub setup: &'static str,
    pub primary: bool,
    pub sample_ns: u64,
    pub sample: fixtures::Sample,
}

#[derive(Clone, Copy)]
pub struct Descriptor {
    pub id: &'static str,
    pub name: &'static str,
    pub domain: Domain,
    pub validity: &'static str,
    pub analyses: &'static str,
    pub evidence: &'static str,
    pub reductions: &'static [&'static str],
    pub exhibits: &'static [Exhibit],
}

#[derive(Default, Clone)]
pub struct Registry(BTreeMap<(Domain, &'static str), Descriptor>);

impl Registry {
    pub fn register(&mut self, descriptor: Descriptor) {
        self.0
            .insert((descriptor.domain, descriptor.id), descriptor);
    }
    pub fn remove(&mut self, domain: Domain, id: &str) {
        self.0.retain(|&(d, key), _| (d, key) != (domain, id));
    }
    pub fn models(&self, domain: Domain) -> impl Iterator<Item = &Descriptor> {
        self.0.values().filter(move |m| m.domain == domain)
    }
    pub fn exhibit(&self, domain: Domain) -> Option<&Exhibit> {
        self.models(domain)
            .flat_map(|m| m.exhibits)
            .min_by_key(|e| !e.primary)
    }
    pub fn delivered() -> Self {
        let mut registry = Self::default();
        register_electrical(&mut registry);
        register_lumped(&mut registry);
        register_electrothermal(&mut registry);
        register_signals(&mut registry);
        registry
    }
}

const DIVIDER: Exhibit = Exhibit {
    title: "Divider bench",
    setup: "5 V ideal supply · 1 kΩ upper arm · 1 kΩ lower arm · unloaded output",
    primary: true,
    sample_ns: 0,
    sample: fixtures::divider,
};
const RC: Exhibit = Exhibit {
    title: "RC step",
    setup: "5 V step · 1 kΩ · 1 µF initially at 0 V",
    primary: false,
    sample_ns: 1_000_000,
    sample: fixtures::rc,
};

fn register_electrical(registry: &mut Registry) {
    for (id, name, validity, evidence, exhibits) in [
        (
            "resistor",
            "Resistor",
            "Positive constant resistance, V = IR",
            "071 divider and sparse ladder",
            &[DIVIDER, RC][..],
        ),
        (
            "capacitor",
            "Capacitor",
            "Positive linear capacitance, I = C dV/dt",
            "B54 RC charge and discharge",
            &[RC][..],
        ),
        (
            "inductor",
            "Inductor",
            "Positive linear inductance, V = L dI/dt",
            "071 RL step",
            &[][..],
        ),
        (
            "switch",
            "Switch",
            "Scheduled changes between two finite positive resistances",
            "071 switched RL",
            &[][..],
        ),
        (
            "diode",
            "Diode",
            "Static Shockley law with positive saturation current and thermal voltage",
            "071 current-driven diode",
            &[][..],
        ),
        (
            "voltage",
            "Voltage source",
            "Ideal independent finite voltage",
            "071 unloaded divider",
            &[DIVIDER, RC][..],
        ),
        (
            "current",
            "Current source",
            "Ideal independent finite current",
            "071 current-driven diode",
            &[][..],
        ),
    ] {
        registry.register(Descriptor {
            domain: Domain::Electrical,
            id,
            name,
            validity,
            analyses: "DC and transient MNA",
            evidence,
            reductions: &[],
            exhibits,
        });
    }
}

fn register_lumped(registry: &mut Registry) {
    const THERMAL: Exhibit = Exhibit {
        title: "Thermal mass cooling",
        setup: "2 J/K, thermal resistance 1 K/W, initial excess 40 K",
        primary: true,
        sample_ns: 1_000_000_000,
        sample: fixtures::cooling,
    };
    const SPRING: Exhibit = Exhibit {
        title: "Damped spring",
        setup: "1 kg · 4 N/m · 4 N·s/m · initially at rest at 1 m",
        primary: true,
        sample_ns: 1_000_000_000,
        sample: fixtures::spring,
    };
    const TANKS: Exhibit = Exhibit {
        title: "Two tanks",
        setup: "Each tank 0.001 m³/Pa · pipe 2000 Pa·s/m³ · initial pressures 2000 and 0 Pa",
        primary: true,
        sample_ns: 1_000_000_000,
        sample: fixtures::tanks,
    };
    const STOCK: Exhibit = Exhibit {
        title: "Stock with inflow",
        setup: "3 kg initially · constant 2 kg/s inflow",
        primary: true,
        sample_ns: 1_000_000_000,
        sample: fixtures::stock,
    };
    for (domain, id, name, validity, evidence, exhibits) in [
        (
            Domain::Thermal,
            "thermal-slab-rc",
            "Slab thermal RC ladder",
            "Positive constant capacity and convection, Bi < 0.1, spatial deviation within declared limit",
            "B54 cooling and 148 energy projection",
            &[THERMAL][..],
        ),
        (
            Domain::Translation,
            "mass-spring-damper",
            "Mass, spring and damper",
            "One axis, constant mass, linear spring and viscous damping",
            "B54 critically damped displacement and velocity",
            &[SPRING][..],
        ),
        (
            Domain::Hydraulic,
            "two-tanks",
            "Tanks and pipe",
            "Incompressible fluid, constant tank areas and linear pipe resistance",
            "B54 pressure equalisation and pipe flow",
            &[TANKS][..],
        ),
        (
            Domain::Stock,
            "stock-inflow",
            "Accumulating stock",
            "Continuous amount and constant inflow; excludes capacity limits",
            "B54 integrated stock",
            &[STOCK][..],
        ),
    ] {
        registry.register(Descriptor {
            domain,
            id,
            name,
            validity,
            analyses: "Lumped transient",
            evidence,
            reductions: &[],
            exhibits,
        });
    }
}

/// Stage 162: the circuit's heat on its own thermal ladder, in the circuit's group.
fn register_electrothermal(registry: &mut Registry) {
    const HEATED: Exhibit = Exhibit {
        title: "Heated lamp",
        setup: "12 V · 24 Ω lamp · 10 kΩ, 100 µF timer · 4 K/W to ambient · 5 J/K",
        primary: false,
        sample_ns: 20_000_000_000,
        sample: crate::electrothermal::exhibit,
    };
    registry.register(Descriptor {
        domain: Domain::Thermal,
        id: crate::electrothermal::METHOD.id,
        name: "Heat from circuit losses",
        validity: crate::electrothermal::METHOD.conditions,
        analyses: "Lumped transient, solved in the circuit's group",
        evidence: "162 B44 load step against the exact piecewise-exponential solution",
        reductions: &["exact exponential integration (D15a.5)"],
        exhibits: &[HEATED],
    });
}

/// These are directed signal models. Their runtime providers live above
/// the network solver, so the Laboratory attaches the executable exhibit.
fn register_signals(registry: &mut Registry) {
    for (id, name, validity, analyses, evidence) in [
        (
            "occupied",
            "Proximity sensor",
            "Boolean occupancy input, instantaneous trigger",
            "Event propagation",
            "B42 · occupied and clear",
        ),
        (
            "movement-contact/1",
            "Movement hold",
            "Swept entry into a 1 m zone, 100 ms retriggerable hold",
            "Entry and expiration times",
            "B44 · movement-contact/1",
        ),
        (
            "gate",
            "Gate with hysteresis",
            "1 ms samples, on at 3 V and off at 1.5 V",
            "Threshold crossings and retained switch state",
            "B44 · sampled RC gate",
        ),
        (
            "lamp",
            "Switched lamp",
            "Boolean switch and finite nonnegative luminous flux",
            "Emitted flux in lumens",
            "B42 · driven lens and independent constant lens",
        ),
    ] {
        registry.register(Descriptor {
            id,
            name,
            domain: Domain::Signal,
            validity,
            analyses,
            evidence,
            reductions: &[],
            exhibits: &[],
        });
    }
}
