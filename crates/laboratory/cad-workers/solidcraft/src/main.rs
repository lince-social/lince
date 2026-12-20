#[path = "../../truck_revolve.rs"]
mod circle;
#[path = "../../truck_family.rs"]
mod family;
#[path = "../../truck_heal.rs"]
mod step;
use circle::revolve;
use family::Cut;
use lince_laboratory::bracket::history::History;
use model::{Solid, builder::tsweep as extrude};
use step::heal;

const DIRECT_BORE: bool = true;
const ID: (&str, &str) = (
    "SolidCraft + truck patches",
    "SolidCraft 0.18.2 / 4927214976ff, truck-modeling 0.6.0",
);

fn subtract(stock: &Solid, mut tool: Solid, tol: f64) -> Cut {
    tool.not();
    // Stock and tool are disjoint input topologies. Only the patched API
    // knows which faces were actually split when it made the result.
    let (solid, origins) =
        ops::and_with_history(stock, &tool, tol).ok_or("SolidCraft Boolean failed")?;
    let Some(origins) = origins else {
        return Ok((solid, None));
    };
    if origins.faces.len() != solid.face_iter().count() {
        return Err("Incomplete SolidCraft face history".into());
    }
    // Handles are local to each operation. Map stock face i+1 to output
    // indices above the stock range, retaining ids for untouched faces.
    let n = stock.face_iter().count() as u64;
    let mut history = History::default();
    for i in 1..=n {
        history.map.entry(i).or_default();
    }
    for (i, origin) in origins.faces.iter().enumerate() {
        let out = n + 1 + i as u64;
        match origin.source.operand {
            0 => {
                let input = origin.source.face as u64 + 1;
                let children = history.map.get_mut(&input).ok_or("Invalid face origin")?;
                children.insert(if origin.kept { input } else { out });
                if !origin.kept {
                    history.modified.entry(input).or_default().insert(out);
                }
            }
            1 => {
                history.generated.insert(out);
            }
            _ => return Err("Invalid SolidCraft Boolean operand".into()),
        }
    }
    for (&input, children) in &history.map {
        if children.is_empty() {
            history.deleted.insert(input);
        }
    }
    Ok((solid, Some(history)))
}

fn main() -> std::process::ExitCode {
    family::run()
}
