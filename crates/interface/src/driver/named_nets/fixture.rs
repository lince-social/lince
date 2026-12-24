use lince_ecad::prototype::{
    self, Command, Prototype, Seat, Tip, divider_layout, divider_sheet,
};
#[cfg(test)]
use lince_ecad::VALUE;
use lince_ecad::{Document, Id, Pin, Role};

pub const DOCUMENT: Id = prototype::DIVIDER;

pub const J1_1: Pin = Pin {
    instance: 1,
    terminal: 1,
};
#[cfg(test)]
pub const J1_2: Pin = Pin {
    instance: 1,
    terminal: 2,
};
pub const J1_3: Pin = Pin {
    instance: 1,
    terminal: 3,
};
pub const R1_1: Pin = Pin {
    instance: 2,
    terminal: 1,
};
pub const R1_2: Pin = Pin {
    instance: 2,
    terminal: 2,
};
#[cfg(test)]
pub const R2_1: Pin = Pin {
    instance: 3,
    terminal: 1,
};
#[cfg(test)]
pub const R2_2: Pin = Pin {
    instance: 3,
    terminal: 2,
};

#[cfg(test)]
pub const INTENDED: [(&str, &[Pin]); 3] = [
    ("VIN", &[J1_1, R1_1]),
    ("SENSE", &[J1_2, R1_2, R2_1]),
    ("RET", &[J1_3, R2_2]),
];

fn with_reference(mut document: Document) -> Result<Document, String> {
    let revision = document.revision();
    document.edit(revision, |d| {
        let part = d
            .instances
            .get(&J1_3.instance)
            .ok_or("J1 is not in the design")?
            .part;
        d.parts
            .get_mut(&part)
            .ok_or("J1's part is not in the design")?
            .terminals
            .get_mut(&J1_3.terminal)
            .ok_or("J1.3 is not a terminal of its part")?
            .role = Role::Reference;
        Ok(())
    })?;
    Ok(document)
}

pub fn divider() -> Result<Document, String> {
    with_reference(divider_sheet()?)
}

#[cfg(test)]
pub fn sheet(r1: &str, r2: &str) -> Result<Document, String> {
    let mut document = divider()?;
    let revision = document.revision();
    let (first, second) = (r1.to_owned(), r2.to_owned());
    document.edit(revision, move |d| {
        for (instance, value) in [(R1_1.instance, first), (R2_1.instance, second)] {
            d.instances
                .get_mut(&instance)
                .ok_or("the occurrence is not in the design")?
                .properties
                .insert(VALUE.to_owned(), value);
        }
        Ok(())
    })?;
    Ok(document)
}

#[cfg(test)]
pub fn unsupported(symbol: &str) -> Result<Document, String> {
    let mut document = divider()?;
    let revision = document.revision();
    let symbol = symbol.to_owned();
    document.edit(revision, move |d| {
        let source = d
            .instances
            .get(&R2_1.instance)
            .ok_or("R2 is not in the design")?
            .part;
        let mut part = d
            .parts
            .get(&source)
            .ok_or("R2's part is not in the design")?
            .clone();
        part.symbol = symbol;
        let fresh = d.parts.keys().next_back().map_or(1, |id| id + 1);
        d.parts.insert(fresh, part);
        d.instances
            .get_mut(&R2_1.instance)
            .ok_or("R2 is not in the design")?
            .part = fresh;
        Ok(())
    })?;
    Ok(document)
}

#[cfg(test)]
pub fn divider_board() -> Result<Document, String> {
    with_reference(prototype::divider_board()?)
}

#[cfg(test)]
pub fn unseated(document: &Document) -> Prototype {
    Prototype::on(DOCUMENT, document, divider_layout())
}

pub fn divider_bench(document: &Document) -> Result<Prototype, String> {
    let (_, authored) = prototype::divider_bench()?;
    let mut p = Prototype::on(DOCUMENT, document, divider_layout());
    for (&instance, pose) in authored.seats() {
        p.accept(
            document,
            p.revision(),
            &Command::Seat {
                instance,
                pose: Seat {
                    anchor_terminal: pose.anchor_terminal,
                    anchor_hole: pose.anchor_hole.clone(),
                    quarter_turns: pose.quarter_turns,
                },
            },
        )?;
    }
    for (&id, wire) in authored.jumpers() {
        p.accept(
            document,
            p.revision(),
            &Command::Attach {
                id,
                wire: wire.clone(),
            },
        )?;
    }
    Ok(p)
}

pub const W1: Id = 1;
pub const WRONG_ROW: &str = "E3";

pub fn wrong_row() -> Command {
    Command::Reconnect {
        id: W1,
        tip: Tip::End,
        hole: WRONG_ROW.to_string(),
    }
}

pub fn divider_bench_wrong_row(document: &Document) -> Result<Prototype, String> {
    let mut p = divider_bench(document)?;
    p.accept(document, p.revision(), &wrong_row())?;
    Ok(p)
}
