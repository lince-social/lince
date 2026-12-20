//! An incomplete component can be kept before all its contacts are mapped.
//! Check the input to every drawing operation before displaying such a file.
use super::*;

fn inside(n: i64) -> Result<String> {
    if n.unsigned_abs() > MAX_COORD as u64 {
        return Err("The component draft extends outside the drawing frame".into());
    }
    Ok(nm_to_mm(n))
}

impl ComponentDraft {
    pub fn check_draft(&self) -> Result<()> {
        let mut copy = Self::new(&self.name, &self.reference)?;
        if let Some(value) = &self.nominal {
            if value.len() > 128 || value.trim().is_empty() || value.chars().any(char::is_control) {
                return Err("Invalid nominal Value in component draft".into());
            }
            copy.nominal = Some(value.clone());
        }
        if let Some(device) = self.primitive {
            let value = self.nominal.as_deref().and_then(|s| s.parse().ok())
                .ok_or("Missing two-terminal model value")?;
            copy.native_device(device, value)?;
        }
        copy.draw_body(&inside(self.body[0])?, &inside(self.body[1])?)?;
        if self.pins.len() > MAX_DRAWN_PINS
            || self.pads.len() > MAX_SKETCHED_PADS
            || self.leads.len() > MAX_LEADS
            || self.limits.len() > 4
        {
            return Err("Too many contacts or limits in the component draft".into());
        }
        for pad in &self.pads {
            copy.add_pad(
                &pad.number,
                pad.kind.name(),
                pad.shape.name(),
                &inside(pad.at[0])?,
                &inside(pad.at[1])?,
                &inside(pad.size[0])?,
                &inside(pad.size[1])?,
                &pad.drill.map(inside).transpose()?.unwrap_or_default(),
            )?;
            if pad.unused {
                copy.mark_unused(&pad.number, true)?;
            }
        }
        for lead in &self.leads {
            copy.add_lead(
                &lead.number,
                &inside(lead.at[0])?,
                &inside(lead.at[1])?,
                &inside(lead.diameter)?,
            )?;
        }
        let mut slots = BTreeSet::new();
        let mut names = BTreeSet::new();
        for pin in self.pins.iter().filter(|p| p.stacked_on.is_none()) {
            if !(1..=MAX_UNITS).contains(&pin.unit)
                || pin.slot >= Self::capacity(self.body, pin.side)
                || !slots.insert((pin.unit, pin.side, pin.slot))
                || !names.insert(&pin.number)
            {
                return Err(format!(
                    "Invalid or occupied position on pin {}",
                    pin.number
                ));
            }
            let mut single = Self::new(&self.name, &self.reference)?;
            single.body = copy.body;
            single.add_pin(
                &pin.number,
                &pin.name,
                pin.electrical.name(),
                pin.side.name(),
            )?;
            for (function, role) in &pin.alternates {
                single.add_alternate(&pin.number, function, role.name())?;
            }
            let mut restored = single.pins.remove(0);
            restored.slot = pin.slot;
            restored.unit = pin.unit;
            copy.pins.push(restored);
        }
        for pin in &self.pins {
            if let Some(host) = &pin.stacked_on {
                if !names.contains(host) {
                    return Err(format!("Missing visible pin {host}"));
                }
                copy.join(&pin.number, host)?;
            }
        }
        // A builder may add a visible pin after a stack. Preserve the original display order.
        let order: BTreeMap<_, _> = self
            .pins
            .iter()
            .enumerate()
            .map(|(i, p)| (&p.number, i))
            .collect();
        copy.pins
            .sort_by_key(|p| order.get(&p.number).copied().unwrap_or(usize::MAX));
        if let Some(outline) = self.outline {
            copy.measure_outline(
                &inside(outline.size[0])?,
                &inside(outline.size[1])?,
                &inside(outline.centre[0])?,
                &inside(outline.centre[1])?,
            )?;
        }
        for limit in &self.limits {
            copy.set_limit(limit.kind, &limit.text)?;
        }
        if let Some(solid) = &self.solid {
            copy.link_solid(solid)?;
        }
        if let Some(pose) = self.pose {
            if let Some(extent) = pose.extent {
                for n in extent.into_iter().flatten() {
                    inside(n)?;
                }
            }
            copy.align_body(
                pose.extent,
                &inside(pose.offset[0])?,
                &inside(pose.offset[1])?,
                &inside(pose.offset[2])?,
                &(u16::from(pose.quarter_turns) * 90).to_string(),
            )?;
        }
        if let Some(r) = self.reserve {
            copy.reserve_space(&inside(r.clearance)?, &inside(r.removal)?)?;
        }
        // Rebinding to the checked model and its digest belongs to the behavior reader.
        if let Some(link) = &self.model {
            if !link.file.starts_with("experiments/")
                || !link.file.ends_with(".json")
                || link.file.contains(['\\', '\0'])
                || link.file.split('/').any(|s| matches!(s, "" | "." | ".."))
                || link.revision.trim().is_empty()
                || link.digest.len() != 64
                || !link.digest.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("Invalid behavior link in component draft".into());
            }
            copy.link_model(Some(link.clone()));
        }
        if &copy != self {
            return Err(
                "The component draft does not round trip through its drawing operations".into(),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn draft_before_the_last_contact_keeps_the_same_pin_slots() {
        let mut d = ComponentDraft::new("Partial", "R").unwrap();
        d.add_pin("1", "A", "passive", "left").unwrap();
        d.add_pin("2", "B", "passive", "right").unwrap();
        d.add_lead("1", "0", "0", "0.4").unwrap();
        let mut copy: ComponentDraft =
            serde_json::from_slice(&serde_json::to_vec(&d).unwrap()).unwrap();
        copy.check_draft().unwrap();
        assert_eq!(d, copy);
        copy.pins[0].slot = usize::MAX;
        assert!(copy.check_draft().is_err());
    }
}
