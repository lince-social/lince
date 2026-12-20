//! Manufacturing follows every path through the active assembly definition.
//! A slot inside a repeated subassembly has one definition but several uses.
//! Hiding it in a particular view does not change population.
use super::*;
use crate::driver::ailuros_project::assembly::model;

pub(super) struct Leaf {
    pub root: SlotId,
    pub path: Vec<SlotId>,
    pub design: String,
}
impl Leaf {
    pub fn tag(&self) -> String {
        self.path
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("/")
    }
    pub fn object(&self, project: &ProjectId) -> Result<ObjectRef, String> {
        ObjectRef::new(
            project.clone(),
            self.path.clone(),
            Discipline::Assembly,
            ObjectKey::Placement(self.root),
        )
        .map_err(|e| e.to_string())
    }
}

pub(super) fn leaves(doc: &Document) -> Result<Vec<Leaf>, String> {
    let Some(root) = model::assembly(doc)? else {
        return Ok(Vec::new());
    };
    let mut rows = Vec::new();
    for occurrence in doc
        .occurrences(root)
        .map_err(|e| e.to_string())?
        .into_iter()
        .skip(1)
    {
        let item = doc.resolve(&occurrence).map_err(|e| e.to_string())?;
        let definition = doc
            .definitions
            .get(&item.definition)
            .ok_or("Missing occurrence design.")?;
        if occurrence.path.len() > model::MAX_NESTING + 1 {
            return Err("Review the nesting depth of the assembly before making a kit.".into());
        }
        if !definition.slots.is_empty() {
            continue;
        }
        let design = definition.name.to_string();
        if design.is_empty() || design.starts_with(model::SUBASSEMBLY) {
            return Err(format!("Resolve the empty assembly member {design}."));
        }
        rows.push(Leaf {
            root,
            path: occurrence.path,
            design,
        });
    }
    Ok(rows)
}

/// For a standalone layout the board itself is the root. In a kit, repeat
/// its population for each assembled instance, keeping one fabrication file.
pub(super) fn copies(leaves: &[Leaf], design: &str) -> Vec<Vec<SlotId>> {
    let mut locations = leaves
        .iter()
        .filter(|l| l.design == design)
        .map(|leaf| {
            let mut p = vec![leaf.root];
            p.extend_from_slice(&leaf.path);
            p
        })
        .collect::<Vec<_>>();
    if locations.is_empty() {
        locations.push(Vec::new());
    }
    locations
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::scene::parse_decimal;
    #[test]
    fn repeated_assemblies_expand_to_distinct_board_and_part_occurrences() {
        const BOARD: &str = "electronics/sensor.kicad_pcb";
        const PLATE: &str = "mechanical/back.json";
        let mut doc = Document::new();
        let zero = parse_decimal("0").unwrap();
        let add = |doc: &mut Document, name: &str| {
            let (ops, _) = model::add_occurrence(doc, name, [zero; 3], zero).unwrap();
            for op in ops {
                op.apply(doc).unwrap();
            }
        };
        add(&mut doc, BOARD);
        add(&mut doc, PLATE);
        let root = model::assembly(&doc).unwrap().unwrap();
        let (ops, _) = model::make_subassembly(&doc, root, "instrument", &[1, 2]).unwrap();
        for op in ops {
            op.apply(&mut doc).unwrap();
        }
        add(&mut doc, "subassembly:instrument");
        let rows = leaves(&doc).unwrap();
        assert_eq!(rows.len(), 4);
        for design in [BOARD, PLATE] {
            let copies = copies(&rows, design);
            assert_eq!(copies.len(), 2);
            assert_eq!(copies[0][0], root);
            assert_ne!(copies[0][1], copies[1][1]);
            assert_eq!(copies[0][2], copies[1][2]);
        }
        let project = ProjectId("shop".into());
        let objects = rows
            .iter()
            .map(|l| l.object(&project).unwrap())
            .collect::<BTreeSet<_>>();
        assert_eq!(objects.len(), 4);
        assert_eq!(copies(&[], BOARD), [Vec::<SlotId>::new()]);
    }
}
