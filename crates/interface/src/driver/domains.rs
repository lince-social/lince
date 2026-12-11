//! The Laboratory's registered model table and its runnable Showoff benches.
use std::{collections::BTreeSet, rc::Rc};

use lince_content::{
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind},
    style::{Align, LayoutStyle, Sizing, Visual},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_network_solver::domains::{Descriptor, Domain, Exhibit, Registry};
use lince_workspace::model::StoreGroup;

use crate::store::Entry;

pub const KIND: &str = "laboratory.domains";
pub const ENTRY: Entry = Entry {
    kind: KIND,
    name: "Domains",
    description: "Physical ports, model limits and runnable reference experiments",
    size: [470., 410.],
    group: StoreGroup::Castles,
};

struct Models(Signal<Rc<Registry>>);

fn models(w: &mut World) -> Rc<Models> {
    if let Some(existing) = w.ext::<Models>() {
        return existing;
    }
    let root = w.rt.root();
    let mut registry = Registry::delivered();
    let lamp = registry
        .models(Domain::Signal)
        .find(|m| m.id == "lamp")
        .copied();
    if let Some(lamp) = lamp {
        registry.register(Descriptor {
            exhibits: &[Exhibit {
                title: "Sensor and lamp",
                setup: "Cross at 0 ns · check the hold at 100 ms, the two switching thresholds and an 800 lm lamp",
                primary: true,
                sample_ns: 100_000_000,
                sample: super::sensor_lamp::sample,
            }],
            ..lamp
        });
    }
    let state = w.within(root, |w| w.signal(Rc::new(registry)));
    let models = Rc::new(Models(state));
    w.set_ext(models.clone());
    models
}

/// A newly installed provider can register or replace a descriptor even when
/// the table is already open. Each World owns its catalogue.
pub fn register(w: &mut World, descriptor: Descriptor) {
    let models = models(w);
    let mut registry = w.peek(models.0).expect("root catalogue");
    Rc::make_mut(&mut registry).register(descriptor);
    w.set_always(models.0, registry);
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Table,
    Bench(Domain, &'static str),
}

pub fn declare(w: &mut World, item: ItemId, title: &str) {
    let models = models(w);
    let root = w.kept_scope(item);
    let page = w.within(root, |w| w.signal(Page::Table));
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| {
            let body = w.node(
                root,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.))
                    .pad(10.)
                    .gap(5.)
                    .scroll_y(),
                look::panel_visual(),
            );
            let models = models.clone();
            w.effect(move |w| {
                let registry = w.get(models.0);
                let current = w.get(page);
                w.untrack(|w| match current {
                    Page::Table => table(w, body, &registry, page),
                    Page::Bench(domain, title) => {
                        look::button(w, body, "Back to domains", move |w| {
                            w.set(page, Page::Table)
                        });
                        if let Some(exhibit) = registry
                            .models(domain)
                            .flat_map(|m| m.exhibits)
                            .find(|e| e.title == title)
                        {
                            bench(w, body, exhibit);
                        } else {
                            look::paragraph(
                                w,
                                body,
                                look::BODY,
                                look::INK,
                                "This exhibit is no longer registered.",
                            );
                        }
                    }
                });
            });
        }),
    );
}

fn table(w: &mut World, body: NodeIdx, registry: &Registry, page: Signal<Page>) {
    look::label(w, body, look::TITLE, look::INK, "Physical domains");
    look::paragraph(
        w,
        body,
        look::SMALL,
        look::MUTED,
        "Ports share an across value at a node. Incoming flows sum to zero. Positive branch flow runs from A to B.",
    );
    let header = look::row(w, body, 4.);
    for (title, width) in [
        ("Domain", 106.),
        ("Ports and law", 128.),
        ("Models and limits", 180.),
    ] {
        let col = column(w, header, width);
        look::label(w, col, look::SMALL, look::MUTED, title);
    }
    for domain in Domain::ALL {
        let ports = domain.ports();
        let row = w.node(
            body,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.))
                .gap(4.)
                .align(Align::Start, Align::Start),
            Visual::NONE,
        );
        let name = column(w, row, 106.);
        let variables = column(w, row, 128.);
        let catalogue = column(w, row, 180.);
        let mut exhibits = BTreeSet::new();
        let first = registry.exhibit(domain);
        if let Some(title) = first.map(|exhibit| exhibit.title) {
            look::button(w, name, ports.name, move |w| {
                w.set(page, Page::Bench(domain, title))
            });
        } else {
            look::paragraph(w, name, look::BODY, look::INK, ports.name);
        }
        look::paragraph(w, variables, look::SMALL, look::INK, ports.across);
        look::paragraph(
            w,
            variables,
            look::SMALL,
            look::INK,
            ports.through.unwrap_or("No through variable"),
        );
        look::paragraph(w, variables, look::SMALL, look::MUTED, ports.law);
        if registry.models(domain).next().is_none() {
            look::paragraph(w, catalogue, look::SMALL, look::MUTED, "Models absent");
        }
        for model in registry.models(domain) {
            look::paragraph(w, catalogue, look::BODY, look::INK, model.name);
            for detail in [model.validity, model.analyses, model.evidence] {
                look::paragraph(w, catalogue, look::SMALL, look::MUTED, detail);
            }
            for reduction in model.reductions {
                look::paragraph(w, catalogue, look::SMALL, look::MUTED, reduction);
            }
            for exhibit in model.exhibits {
                exhibits.insert(exhibit.title);
            }
        }
        for title in exhibits {
            look::button(w, name, title, move |w| {
                w.set(page, Page::Bench(domain, title))
            });
        }
    }
}

fn column(w: &mut World, parent: NodeIdx, width: f32) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fixed(width)).gap(3.),
        Visual::NONE,
    )
}

fn bench(w: &mut World, body: NodeIdx, exhibit: &Exhibit) {
    look::label(w, body, look::TITLE, look::INK, exhibit.title);
    look::paragraph(w, body, look::BODY, look::INK, exhibit.setup);
    look::paragraph(
        w,
        body,
        look::SMALL,
        look::MUTED,
        &format!("Sample at {} ns", exhibit.sample_ns),
    );
    match (exhibit.sample)(exhibit.sample_ns) {
        Ok(readings) => {
            for reading in readings {
                look::paragraph(
                    w,
                    body,
                    look::BODY,
                    look::INK,
                    &format!(
                        "{}: {:.6} {}",
                        reading.quantity, reading.actual, reading.unit
                    ),
                );
                look::paragraph(
                    w,
                    body,
                    look::SMALL,
                    look::MUTED,
                    &format!(
                        "Reference {:.6} ± {} {} · {}",
                        reading.reference,
                        reading.tolerance,
                        reading.unit,
                        if reading.within_tolerance() {
                            "within tolerance"
                        } else {
                            "outside tolerance"
                        }
                    ),
                );
            }
        }
        Err(error) => {
            look::paragraph(
                w,
                body,
                look::BODY,
                look::INK,
                &format!("Solver stopped: {error:?}"),
            );
        }
    }
}
