//! The Laboratory's model copies (Workspace stage 030, fixture B40): three copies of one model
//! package (the Showoff's sculpture, placed as a dropped model is) side by side in the workspace
//! shown, and the selections the Topology Castle's mesh-copy scope reads: two of the three, the
//! third alone, or all three.

use lince_content::vocab::ItemId;
use lince_content::world::World;

/// The panel's button that places the copies.
pub const PLACE: &str = "Place three model copies";
/// The panel's selection buttons and the copies each selects.
pub const SELECTIONS: [(&str, &[&str]); 3] = [
    ("Select copies A and B", &[COPIES[0], COPIES[1]]),
    ("Select copy C", &[COPIES[2]]),
    ("Select all three copies", &COPIES),
];
/// The copies' titles.
pub const COPIES: [&str; 3] = ["Model copy A", "Model copy B", "Model copy C"];

/// The copies and where they stand: below the view's centre, apart.
const PLACED: [(&str, [f64; 2]); 3] = [
    (COPIES[0], [-400.0, 900.0]),
    (COPIES[1], [0.0, 900.0]),
    (COPIES[2], [400.0, 900.0]),
];

/// Places the three copies of one package, stored once (a package stored per copy would be three
/// packages); each arrives when its placement is saved.
pub fn place(w: &mut World) -> String {
    crate::sands::place_model_copies(w, super::showoff::MODEL, &PLACED);
    format!("Placing {}: three copies of one package", COPIES.join(", "))
}

/// Selects the copies titled `names`, as a click on each would; what it says.
pub fn select(w: &mut World, names: &[&str]) -> String {
    let mut found: Vec<(ItemId, &str)> = w
        .items
        .values()
        .filter_map(|it| {
            names
                .iter()
                .find(|n| **n == &*it.title)
                .map(|n| (it.id, *n))
        })
        .collect();
    found.sort_by_key(|(_, n)| names.iter().position(|m| m == n));
    if found.len() != names.len() {
        return format!(
            "Model copies: {} of {} found; place them first",
            found.len(),
            names.len()
        );
    }
    w.select(found.iter().map(|(id, _)| *id).collect());
    format!("Selected {}", names.join(", "))
}
