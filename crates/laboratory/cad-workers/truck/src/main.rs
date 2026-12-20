#[path = "../../truck_revolve.rs"]
mod circle;
#[path = "../../truck_family.rs"]
mod family;
#[path = "../../truck_heal.rs"]
mod step;
use circle::revolve;
use family::Cut;
use model::{Solid, builder::tsweep as extrude};
use step::heal;

const DIRECT_BORE: bool = true;
const ID: (&str, &str) = ("truck", "modeling 0.6.0, shapeops 0.4.0");

fn subtract(stock: &Solid, mut tool: Solid, tol: f64) -> Cut {
    tool.not();
    ops::and(stock, &tool, tol)
        .map(|solid| (solid, None))
        .ok_or_else(|| "truck-shapeops could not intersect the complemented tool".into())
}

fn main() -> std::process::ExitCode {
    family::run()
}
