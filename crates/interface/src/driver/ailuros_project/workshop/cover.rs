use super::{Bench, Setup, note, picture, readout, store, view};
use crate::driver::{sheet_pattern, shop_drawing};
use lince_content::{reactive::RtExt, rows::NodeIdx, vocab::ItemId, world::World};
use lince_controls::look;
use lince_ecad::{Document, Pin};
use lince_scene::Value;
use lince_world::sheet_metal::{self, Bend, Pattern, Stock};
use std::sync::Arc;

pub(super) struct Cover {
    pub flat: Pattern,
    pub section: Vec<[f64; 2]>,
    pub span: f64,
    pub socket: f64,
    pub gap: f64,
    pub sheet: String,
    pub edge: String,
}

impl Cover {
    pub fn fit(s: Setup, doc: &Document) -> Result<Self, String> {
        let design = doc.design();
        let board = &design.board;
        let span = (board.max[0] - board.min[0]) as f64 / 1e6;
        let width = (board.max[1] - board.min[1]) as f64 / 1e6 + 4.;
        let pin = design
            .select(Pin {
                instance: 6,
                terminal: 1,
            })
            .ok_or("Missing output socket J2")?;
        let socket = (pin.board_at[0] - board.min[0]) as f64 / 1e6;
        let stock = Stock {
            thickness: 1.,
            width,
            k: 0.4,
        };
        let bend = Bend {
            inside_radius: s.radius as f64,
            angle_deg: 90.,
        };
        let leg = s.flange as f64;
        let flat = sheet_metal::unfold(stock, &[leg, span + 4., leg], &[bend; 2])?;
        let folded = flat.refold()?;
        let offset = bend.inside_radius + stock.thickness * stock.k + 2.;
        let section = folded
            .rows
            .into_iter()
            .map(|(_, [z, x])| [x - offset, z])
            .collect::<Vec<_>>();
        let inner = section.iter().map(|p| p[1]).fold(0., f64::max) - stock.thickness * stock.k;
        let gap = inner - 8.;
        let sheet = format!(
            "B43@{}|1 {width} 0.4|{leg} {} {leg}|{} 90;{} 90|folded",
            doc.revision(),
            span + 4.,
            s.radius,
            s.radius
        );
        let edge = format!(
            "B43-blank@{} 0 0 {:.5} 0 0.1 0.1",
            doc.revision(),
            flat.length
        );
        Ok(Self {
            flat,
            section,
            span,
            socket,
            gap,
            sheet,
            edge,
        })
    }

    pub fn check(&self) -> Result<(), String> {
        if self.gap < 1. - 1e-8 {
            return Err(format!(
                "J2 clearance {:.1} mm · raise the cover to leave at least 1 mm.",
                self.gap
            ));
        }
        Ok(())
    }

    pub fn drawing(&self) -> Result<String, String> {
        shop_drawing::exchange(&self.edge)
    }
}

pub(super) fn show(
    w: &mut World,
    left: NodeIdx,
    right: NodeIdx,
    item: ItemId,
    bench: Bench,
    s: Setup,
) -> Result<(), String> {
    let cover = Cover::fit(s, &s.board()?.doc)?;
    look::heading(w, left, "03   /   Fit the cover");
    note(
        w,
        left,
        "The board sits 3 mm above the base. J2 projects another 5 mm. Leave at least 1 mm above the plug. Try a short flange, then check acceptance on Board.",
    );
    look::heading(w, left, "Flange length");
    let row = look::wrap_row(w, left);
    for length in [4, 6, 8, 12] {
        let n = bench.action(w, row, &format!("{length} mm"), move |s| s.flange = length);
        look::set_button_selected(w, n, s.flange == length);
    }
    look::heading(w, left, "Inside radius");
    let row = look::wrap_row(w, left);
    for radius in 1..=3 {
        let n = bench.action(w, row, &format!("R{radius}"), move |s| s.radius = radius);
        look::set_button_selected(w, n, s.radius == radius);
    }
    let text = match cover.check() {
        Ok(()) => format!("Fits · J2 clearance {:.1} mm", cover.gap),
        Err(error) => format!("Blocked · {error}"),
    };
    readout(w, left, "Connector clearance", move |_| {
        text.as_str().into()
    });
    look::heading(w, left, "Open a working copy");
    let row = look::wrap_row(w, left);
    let notice = w.signal(Arc::<str>::from(
        "Each tool starts with these dimensions. Edit the copy independently beside the bench.",
    ));
    for (caption, e, source) in [
        ("Edit pattern", sheet_pattern::ENTRY, cover.sheet.clone()),
        ("Issue drawing", shop_drawing::ENTRY, cover.edge.clone()),
    ] {
        look::button(w, row, caption, move |w| {
            let mut next = store::native_item(&e);
            next.settings
                .push(("document".into(), Value::Text(source.as_str().into())));
            let message = if store::add_beside(w, next, item) {
                format!("Added {}. Zoom out to see the copy.", e.name)
            } else {
                "Cannot place a copy in this workspace.".into()
            };
            w.set(notice, message.into());
        });
    }
    readout(w, left, "Cover tools", move |w| w.get(notice));
    look::heading(w, right, "Folded section     /     flat blank");
    let pixels = view::cover(&cover);
    picture(w, right, move |_| pixels.clone());
    let flat = &cover.flat;
    note(
        w,
        right,
        &format!(
            "Blank   {:.2} × {:.2} × {:.1} mm      ·      Bend lines at {:.2} and {:.2} mm",
            flat.length,
            flat.stock.width,
            flat.stock.thickness,
            flat.bends[0].station,
            flat.bends[1].station
        ),
    );
    note(
        w,
        right,
        "Cyan   sheet section      Gold   J2 and bend lines      Red   insufficient clearance",
    );
    note(
        w,
        right,
        "Two 90° bends with K = 0.4. The drawing measures the developed length with a ±0.1 mm tolerance.",
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unfold_refold_and_check_the_plug() {
        let s = Setup {
            jumper: true,
            ..Setup::default()
        };
        let board = s.board().unwrap();
        let cover = Cover::fit(s, &board.doc).unwrap();
        assert!((cover.gap - 2.).abs() < 1e-6);
        assert!((cover.flat.length - (50. + 2.4 * std::f64::consts::PI)).abs() < 1e-6);
        let low = Setup { flange: 6, ..s };
        assert!(low.qualify().err().unwrap().contains("J2 clearance"));
        assert!(Setup { radius: 3, ..low }.qualify().is_ok());
    }
}
