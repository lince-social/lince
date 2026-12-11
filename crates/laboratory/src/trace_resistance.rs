pub const METHOD: &str = "study.trace_resistance/1";
use crate::study_input::*;
use serde::Deserialize;
use std::collections::BTreeMap;
#[derive(Deserialize)]
struct Fixture {
    id: u32,
    revision: u32,
    design: Design,
}
#[derive(Deserialize)]
struct Design {
    board: Board,
    nets: BTreeMap<u64, Net>,
}
#[derive(Deserialize)]
struct Board {
    copper: BTreeMap<u64, Copper>,
}
#[derive(Deserialize)]
struct Net {
    name: String,
}
#[derive(Deserialize)]
struct Copper {
    net: u64,
    at: [i64; 2],
    shape: Shape,
}
#[derive(Deserialize)]
enum Shape {
    Track {
        end: [i64; 2],
        width: i64,
        side: String,
    },
    Via {},
}
pub fn run(bytes: &[u8], p: &[u8]) -> Answer {
    source(bytes, include_bytes!("../../ecad/tests/fixtures/b43.json"))?;
    let f: Fixture = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let [id, t, load, supply] = fields(p)?;
    let id = integer(&id, "copper ID", 1..=7)? as u64;
    let t = number(&t, "thickness µm", 10.0..=100.)?;
    let load = number(&load, "series load Ω", 0.1..=1e4)?;
    let supply = number(&supply, "supply V", 0.0..=5.)?;
    let c = f
        .design
        .board
        .copper
        .get(&id)
        .ok_or("missing source track")?;
    let Shape::Track { end, width, side } = &c.shape else {
        return Err(format!("Copper {id} is a via; unsupported geometry"));
    };
    if side != "Top" {
        return Err(format!("Copper {id} is on unsupported layer {side}"));
    }
    let net = &f.design.nets.get(&c.net).ok_or("unknown track net")?.name;
    let length = ((end[0] - c.at[0]) as f64).hypot((end[1] - c.at[1]) as f64);
    let ohms = 1.724e-8 * (length * 1e-9) / (*width as f64 * 1e-9 * t * 1e-6);
    let current = supply / (ohms + load);
    // B43's independent drawing dimensions are in mm. Only its named reference track
    // has a separate measurement, other top tracks still have the ideal-series comparison.
    // The reference shares neither the routed geometry nor the authored resistivity: the
    // drawing's 5 mm × 0.30 mm and the International Annealed Copper Standard, a
    // conductivity of 58.0 MS/m at 20 °C (100 % IACS, IEC 60028). The authored 1.724e-8 Ω·m
    // is that standard to four figures, so the two must agree within 0.01 %.
    let reference = if id == 4 {
        let expected = 5e-3 / (58.0e6 * 0.30e-3 * t * 1e-6);
        let residual = ohms - expected;
        let check = comparison("Track 4 resistance", residual, 1e-4 * expected, "Ω");
        format!(
            "Drawing 5 mm × 0.30 mm · IACS 58.0 MS/m reference {expected:.9} Ω · residual {residual:.3e} Ω ({:.4} %, tolerance 0.01 %)\n{check}",
            100. * residual / expected
        )
    } else {
        "Independent drawing checkpoint belongs to track 4".into()
    };
    Ok(format!("B{} rev {} · {net} · top track {id} · {:?} → {:?} nm\n20 °C · DC · top copper 10–100 µm · excludes vias, AC and bottom tracks\n{length} nm · {ohms:.9} Ω\n{reference}\nIdeal load {:.8} V · with trace {:.8} V · drop {:.8} V · current {current:.8} A",f.id,f.revision,c.at,end,supply,current*load,current*ohms).into_bytes())
}
