//! Read the reviewed takeoff and source occurrence pegs from JSON on standard input.
use engine::design_reconciliation::Requirement;
use std::io::{self, Read};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = String::new();
    io::stdin().take(2_000_001).read_to_string(&mut input)?;
    if input.len() > 2_000_000 {
        return Err("review exceeds size limit".into());
    }
    let requirement: Requirement = serde_json::from_str(&input)?;
    match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [] => println!("{}", serde_json::to_string_pretty(&requirement.review()?)?),
        [occurrence, actor] => println!(
            "{}",
            serde_json::to_string_pretty(&requirement.proposed_action(occurrence, actor)?)?
        ),
        _ => return Err("expected optional occurrence and acting participant".into()),
    }
    Ok(())
}
