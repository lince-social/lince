//! Starting point for an ideal source or a passive with a per-instance Value.
//! These are plain editable symbols with the same simulation properties read
//! from imported KiCad symbols.
use super::super::super::{Castle, bench};
use lince_content::{rows::NodeIdx, world::World};
use lince_controls::look;
use lince_ecad::kicad::component::{ComponentDraft, Primitive};
use std::rc::Rc;

fn quantity(text: &str, unit: &str) -> Result<f64, String> {
    let entry = bench::parse(text)?;
    if entry.unit != unit || !entry.value.is_finite() {
        return Err(format!("Enter a finite value in {unit}, received {text}"));
    }
    Ok(entry.value)
}

fn device(name: &str, kind: &str, value: &str, initial: &str) -> Result<ComponentDraft, String> {
    let (device, unit, pitch) = match kind.trim().to_ascii_uppercase().as_str() {
        "V" => (Primitive::Voltage, "V", "2.54"),
        "R" => (Primitive::Resistor, "Ω", "10.16"),
        "C" => (
            Primitive::Capacitor {
                initial_volts: quantity(initial, "V")?,
            },
            "F",
            "2.54",
        ),
        _ => return Err("Choose V (ideal DC source), R (resistor) or C (capacitor)".into()),
    };
    let mut d = ComponentDraft::new(name.trim(), device.device())?;
    d.draw_body("5.08", "7.62")?;
    d.add_pin("1", "+", "passive", "left")?;
    d.add_pin("2", "-", "passive", "right")?;
    d.add_lead("1", "0", "0", "0.5")?;
    d.add_lead("2", pitch, "0", "0.5")?;
    d.native_device(device, quantity(value, unit)?)?;
    Ok(d)
}

pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    let field = super::super::field;
    let name = field(w, row, "Device name", "Battery", 145.);
    let kind = field(w, row, "Device V R C", "V", 50.);
    let value = field(w, row, "Device nominal", "5 V", 140.);
    let initial = field(w, row, "Initial capacitor voltage", "0 V", 160.);
    let v = view.clone();
    look::button(w, row, "New two-terminal device", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open or start a project first.");
        };
        let read = |n| look::field_text(w, n);
        let d = match device(&read(name), &read(kind), &read(value), &read(initial)) {
            Ok(d) => d,
            Err(why) => return v.say(w, format!("Device refused · {why}")),
        };
        let said = format!(
            "{} · {} · {} · pin 1 positive · ideal device with an editable sheet Value · no rating, losses or aging",
            d.name,
            d.reference,
            read(value)
        );
        let library = &shared.work.library;
        *library.component.borrow_mut() = Some(d);
        library.previewed.borrow_mut().take();
        library.model.borrow_mut().take();
        library.composer.take();
        library.refused.borrow_mut().take();
        library.terminal.borrow_mut().take();
        shared.changed(w);
        v.say(w, said)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_initial_voltage_is_kept_independently_of_the_sheet_value() {
        let c = device("Storage", "C", "10 µF", "1.6666666666666667 V").unwrap();
        c.check_draft().unwrap();
        let symbol = c.symbol_draft();
        assert_eq!(
            symbol
                .properties
                .iter()
                .find(|p| p.key == "Sim.Params")
                .unwrap()
                .value,
            "ic=1.6666666666666667"
        );
        assert!(device("Storage", "C", "10 kΩ", "0 V").is_err());
        assert!(device("Storage", "C", "10 µF", "1 s").is_err());
    }
}
