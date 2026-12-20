//! Resolve a selected model through its declared port map. An occurrence
//! can also carry bindings for contacts that belong to another component.

use super::{
    Address, BTreeMap, BTreeSet, Bindings, Definition, ModelSelection, Sheet, Terminal,
    bound_terminal,
};

pub(super) struct Mapping {
    pub parts: BTreeSet<Address>,
    pins: BTreeMap<String, Terminal>,
    conflict: Option<String>,
}

impl Mapping {
    /// Only different units of one physical component can share a selection.
    /// A display name alone is ambiguous across repeated sheet placements.
    pub fn ordered(
        &self,
        sheet: &Sheet,
        selection: &ModelSelection,
        definition: &Definition,
    ) -> Result<Vec<Terminal>, String> {
        let id = &selection.occurrence;
        if let Some(conflict) = &self.conflict {
            return Err(conflict.clone());
        }
        let (path, symbol) = self
            .parts
            .first()
            .ok_or("This model has no bound electrical terminals.")?;
        let h = &sheet.hierarchy;
        let reference = h.part(path, symbol);
        let mut units = BTreeSet::new();
        let first = h
            .symbol(path, symbol)
            .ok_or("The selected symbol is absent.")?;
        for (p, uuid) in &self.parts {
            let unit = h.symbol(p, uuid).ok_or("The selected unit is absent.")?;
            if p != path
                || h.part(p, uuid) != reference
                || unit.lib_id != first.lib_id
                || !units.insert(unit.unit)
            {
                return Err(format!(
                    "{id} · the mapped pins span different parts. Review the pin map for {reference}."
                ));
            }
        }
        if let Some(extra) = selection
            .ports
            .keys()
            .find(|port| !definition.ports.contains(port))
        {
            return Err(format!(
                "{id} · this model has no port {extra}. Review the pin map."
            ));
        }
        let mut used = BTreeSet::new();
        let mut terminals = Vec::with_capacity(definition.ports.len());
        for port in &definition.ports {
            let terminal = self
                .pins
                .get(port)
                .ok_or_else(|| format!("{id} · bind {port} to a sheet pin first."))?;
            if !used.insert(&terminal.pin) {
                return Err(format!(
                    "{id} · {port} repeats pin {} of {reference}. Review the pin map.",
                    terminal.pin
                ));
            }
            terminals.push(terminal.clone());
        }
        if terminals.is_empty() {
            return Err(format!("{id} has no electrical ports."));
        }
        Ok(terminals)
    }
}

/// Find every owner before expanding anything, so a later model cannot
/// silently replace an earlier one or clear a refusal at the same pins.
pub(super) fn assignments(
    sheet: &Sheet,
    selections: &[ModelSelection],
    bound: &Bindings,
) -> Vec<Mapping> {
    let mut owners = BTreeMap::<(String, String), usize>::new();
    let mut all = Vec::<Mapping>::with_capacity(selections.len());
    for (index, selection) in selections.iter().enumerate() {
        let pins: BTreeMap<_, _> = selection
            .ports
            .iter()
            .filter_map(|(name, port)| {
                let record = bound.get(&selection.occurrence, port)?;
                Some((name.clone(), bound_terminal(sheet, record)?))
            })
            .collect();
        let mut parts: BTreeSet<_> = pins
            .values()
            .map(|t| (t.path.clone(), t.symbol.clone()))
            .collect();
        // Even a broken selection must block the component it belongs to.
        if parts.is_empty() {
            parts.extend(
                bound
                    .records()
                    .filter(|b| b.occurrence == selection.occurrence)
                    .filter_map(|r| bound_terminal(sheet, r))
                    .map(|t| (t.path, t.symbol)),
            );
        }
        let mut conflict = None;
        for (path, symbol) in &parts {
            let reference = sheet.hierarchy.part(path, symbol);
            let previous = *owners
                .entry((path.clone(), reference.clone()))
                .or_insert(index);
            if previous != index {
                let why = format!(
                    "Two model selections cover {reference} · {} and {}",
                    selections[previous].occurrence, selection.occurrence
                );
                all[previous].conflict = Some(why.clone());
                conflict = Some(why);
            }
        }
        all.push(Mapping {
            parts,
            pins,
            conflict,
        });
    }
    all
}
