//! The assembly's placements as STEP AP242 (ISO 10303-242), derived from the assembly
//! definition: `Export assembly STEP` stages `assembly/assembly.stp` as a derived member whose only
//! input is `assembly/scene.json`.
//!
//! **What it holds.** The product structure and where each occurrence stands, nothing more: one
//! `PRODUCT` per design (the assembly, each subassembly, each leaf design), one
//! `NEXT_ASSEMBLY_USAGE_OCCURRENCE` per occurrence, and its placement as an
//! `ITEM_DEFINED_TRANSFORMATION` from the child's origin to an `AXIS2_PLACEMENT_3D` in the
//! parent's shape representation, in millimetres. The assembly's own occurrences stand where the
//! mates solve them with every joint at zero ([`super::model::poses`]); a subassembly's where it
//! holds them. A leaf's shape representation holds its origin only: its solid is the part's own
//! STEP export (04), which this file does not repeat. An exploded view never reaches it.
//!
//! **Deterministic.** The same definition writes the same bytes: products in the order they are
//! first met, occurrences in slot order, reals to the nanometre and no time stamp.

use std::collections::BTreeMap;

use lince_scene::doc::{Document, Occurrence, Pose, rotate};
use lince_scene::ids::{RevisionId, SlotId};

use super::model::{self, Travel, V3};

/// Where the derived file stands in the package.
pub(crate) const PATH: &str = "assembly/assembly.stp";
/// What made it, as its derived record names the producer.
pub(crate) const PRODUCER: &str = "lince assembly placements, STEP AP242 (ISO 10303-242) writer 1";
/// The schema the file declares.
pub(crate) const SCHEMA: &str = "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }";

/// What a written file holds, for its readout.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Written {
    pub(crate) bytes: Vec<u8>,
    pub(crate) products: usize,
    pub(crate) occurrences: usize,
}

/// A STEP real: always with a point, never an exponent, to the nanometre (or 1e-9 of a unit
/// direction), and no negative zero.
fn real(v: f64) -> String {
    let rounded = (v * 1e9).round() / 1e9;
    let rounded = if rounded == 0.0 { 0.0 } else { rounded };
    let text = format!("{rounded:.9}");
    let text = text.trim_end_matches('0');
    text.to_owned()
}

/// A STEP string: quotes doubled, a backslash doubled, anything outside printable ASCII written
/// as a `\X2\` hexadecimal run (characters past U+FFFF as `?`).
fn string(text: &str) -> String {
    let mut out = String::from("'");
    for c in text.chars() {
        match c {
            '\'' => out.push_str("''"),
            '\\' => out.push_str("\\\\"),
            ' '..='~' => out.push(c),
            c if (c as u32) <= 0xFFFF => out.push_str(&format!("\\X2\\{:04X}\\X0\\", c as u32)),
            _ => out.push('?'),
        }
    }
    out.push('\'');
    out
}

/// The entities as they are written: `#n=…;` in order.
struct Out {
    lines: Vec<String>,
}

impl Out {
    fn add(&mut self, entity: String) -> usize {
        self.lines.push(entity);
        self.lines.len()
    }
}

/// One product: its definition and its shape representation's own origin.
struct Product {
    definition: usize,
    origin: usize,
    /// The items of its shape representation: its origin, then one placement per occurrence.
    items: Vec<usize>,
    name: String,
}

/// An occurrence still to be written: the parent and child products and the child's pose.
struct Usage {
    parent: RevisionId,
    child: RevisionId,
    pose: Pose,
    name: String,
}

fn axis(out: &mut Out, pose: &Pose) -> usize {
    let at: V3 = pose.metres().map(|v| v * 1e3);
    let z = rotate(pose.rotation, [0.0, 0.0, 1.0]);
    let x = rotate(pose.rotation, [1.0, 0.0, 0.0]);
    let triple = |v: V3| format!("({},{},{})", real(v[0]), real(v[1]), real(v[2]));
    let point = out.add(format!("CARTESIAN_POINT('',{})", triple(at)));
    let dz = out.add(format!("DIRECTION('',{})", triple(z)));
    let dx = out.add(format!("DIRECTION('',{})", triple(x)));
    out.add(format!("AXIS2_PLACEMENT_3D('',#{point},#{dz},#{dx})"))
}

/// The assembly `placement` of `doc` as STEP AP242 placements, the assembly's product named
/// `name`.
pub(crate) fn write(doc: &Document, placement: SlotId, name: &str) -> Result<Written, String> {
    let held = doc
        .placements
        .get(&placement)
        .ok_or("the assembly's placement is gone")?;
    let frame = doc
        .resolve(&Occurrence {
            placement,
            path: Vec::new(),
        })
        .map_err(|e| e.to_string())?
        .pose;
    let back = inverse(&frame);
    let solved = model::poses(doc, placement, &Travel::new())?;
    let members = model::members(doc, placement);
    if members.is_empty() {
        return Err("the assembly has no occurrence yet".to_owned());
    }

    // The products in the order they are first met, and every occurrence to write.
    let root = held.definition;
    let mut order: Vec<RevisionId> = vec![root];
    let mut usages: Vec<Usage> = Vec::new();
    let root_def = doc
        .definitions
        .get(&root)
        .ok_or("the assembly's design is gone")?;
    for m in &members {
        let slot = root_def.slots.get(&m.slot).ok_or("an occurrence is gone")?;
        let pose = back.compose(solved.get(&m.slot).ok_or("an occurrence is not placed")?);
        usages.push(Usage {
            parent: root,
            child: slot.definition,
            pose,
            name: format!("occurrence {}", m.number),
        });
    }
    let mut next = 0;
    while next < usages.len() {
        let child = usages[next].child;
        next += 1;
        if order.contains(&child) {
            continue;
        }
        if order.len() > 4 * model::MAX_OCCURRENCES {
            return Err("the assembly names more designs than a file holds".to_owned());
        }
        order.push(child);
        let definition = doc
            .definitions
            .get(&child)
            .ok_or("a design of the assembly is gone")?;
        for (i, slot) in definition.slots.values().enumerate() {
            usages.push(Usage {
                parent: child,
                child: slot.definition,
                pose: slot.pose,
                name: format!("slot {}", i + 1),
            });
        }
    }

    let mut out = Out { lines: Vec::new() };
    let app = out.add("APPLICATION_CONTEXT('managed model based 3d engineering')".to_owned());
    out.add(format!(
        "APPLICATION_PROTOCOL_DEFINITION('international standard',\
         'ap242_managed_model_based_3d_engineering',2014,#{app})"
    ));
    let product_context = out.add(format!("PRODUCT_CONTEXT('',#{app},'mechanical')"));
    let definition_context = out.add(format!(
        "PRODUCT_DEFINITION_CONTEXT('part definition',#{app},'design')"
    ));
    let mm = out.add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))".to_owned());
    let rad = out.add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))".to_owned());
    let sr = out.add("(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT())".to_owned());
    let uncertainty = out.add(format!(
        "UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-06),#{mm},'distance_accuracy_value',\
         'confusion accuracy')"
    ));
    let context = out.add(format!(
        "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{uncertainty}))\
         GLOBAL_UNIT_ASSIGNED_CONTEXT((#{mm},#{rad},#{sr}))REPRESENTATION_CONTEXT('',''))"
    ));

    let mut products: BTreeMap<RevisionId, Product> = BTreeMap::new();
    for (i, key) in order.iter().enumerate() {
        let product_name = if *key == root {
            name.to_owned()
        } else {
            doc.definitions
                .get(key)
                .map(|d| d.name.to_string())
                .unwrap_or_default()
        };
        let product = out.add(format!(
            "PRODUCT({},{},'',(#{product_context}))",
            string(&format!("P{}", i + 1)),
            string(&product_name)
        ));
        let formation = out.add(format!("PRODUCT_DEFINITION_FORMATION('','',#{product})"));
        let definition = out.add(format!(
            "PRODUCT_DEFINITION('design','',#{formation},#{definition_context})"
        ));
        let origin = axis(&mut out, &Pose::IDENTITY);
        products.insert(
            *key,
            Product {
                definition,
                origin,
                items: vec![origin],
                name: product_name,
            },
        );
    }
    // Each occurrence: its placement in the parent's representation, then its usage.
    let mut placed: Vec<(usize, &Usage)> = Vec::new();
    for usage in &usages {
        let at = axis(&mut out, &usage.pose);
        products
            .get_mut(&usage.parent)
            .ok_or("a parent design is gone")?
            .items
            .push(at);
        placed.push((at, usage));
    }
    // Each product's shape and its representation, once every item it holds is written.
    let mut representation: BTreeMap<RevisionId, usize> = BTreeMap::new();
    for key in &order {
        let p = &products[key];
        let shape = out.add(format!("PRODUCT_DEFINITION_SHAPE('','',#{})", p.definition));
        let items = p
            .items
            .iter()
            .map(|i| format!("#{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let rep = out.add(format!(
            "SHAPE_REPRESENTATION({},({items}),#{context})",
            string(&p.name)
        ));
        out.add(format!("SHAPE_DEFINITION_REPRESENTATION(#{shape},#{rep})"));
        representation.insert(*key, rep);
    }
    for (n, (at, usage)) in placed.iter().enumerate() {
        let (parent, child) = (&products[&usage.parent], &products[&usage.child]);
        let nauo = out.add(format!(
            "NEXT_ASSEMBLY_USAGE_OCCURRENCE({},{},'',#{},#{},$)",
            string(&format!("NAUO{}", n + 1)),
            string(&usage.name),
            parent.definition,
            child.definition
        ));
        let shape = out.add(format!("PRODUCT_DEFINITION_SHAPE('','',#{nauo})"));
        let transformation = out.add(format!(
            "ITEM_DEFINED_TRANSFORMATION('','',#{},#{at})",
            child.origin
        ));
        let relation = out.add(format!(
            "(REPRESENTATION_RELATIONSHIP('','',#{},#{})\
             REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{transformation})\
             SHAPE_REPRESENTATION_RELATIONSHIP())",
            representation[&usage.child], representation[&usage.parent]
        ));
        out.add(format!("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{relation},#{shape})"));
    }

    let mut text = String::new();
    text.push_str("ISO-10303-21;\nHEADER;\n");
    text.push_str(
        "FILE_DESCRIPTION(('Lince assembly placements: the solved poses of the assembly \
         definition'),'2;1');\n",
    );
    text.push_str(&format!(
        "FILE_NAME({},'',(''),(''),'Lince','Lince','');\n",
        string("assembly.stp")
    ));
    text.push_str(&format!("FILE_SCHEMA(({}));\nENDSEC;\nDATA;\n", string(SCHEMA)));
    for (i, line) in out.lines.iter().enumerate() {
        text.push_str(&format!("#{}={line};\n", i + 1));
    }
    text.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    Ok(Written {
        bytes: text.into_bytes(),
        products: order.len(),
        occurrences: usages.len(),
    })
}

/// The inverse of a rigid pose.
fn inverse(pose: &Pose) -> Pose {
    let q = pose.rotation;
    let back = [-q[0], -q[1], -q[2], q[3]];
    let t = rotate(back, pose.metres());
    Pose::at([-t[0], -t[1], -t[2]].map(lince_scene::doc::Coordinate::binary))
        .turned_to(lince_scene::doc::normalized(back))
}
