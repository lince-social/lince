//! Inspect IFC quantities and the elements referenced by a BCF archive.
use lince_document::building::{Exchange, issues};
use std::{env, fs::File, io::Read};
fn read(path: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|e| e.to_string())?
        .take(8 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}
fn main() -> Result<(), String> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    if !(1..=2).contains(&args.len()) {
        return Err("Usage: building-exchange building.ifc [issues.bcfzip]".into());
    }
    let bytes = read(&args[0])?;
    let model =
        Exchange::read(std::str::from_utf8(&bytes).map_err(|_| "Expected UTF-8 IFC STEP")?)?;
    for el in model.elements.values() {
        println!("#{} {} {} {}", el.step, el.class, el.guid, el.name);
        for id in model.relationships.get(&el.step).into_iter().flatten() {
            let q = &model.quantities[id];
            println!(
                "  #{} {} {} {} (unit {:?})",
                q.step, q.name, q.kind, q.value, q.unit
            );
        }
    }
    for (id, class) in &model.unsupported {
        println!("Unsupported #{id} {class}");
    }
    if let Some(path) = args.get(1) {
        for issue in issues(&model, &read(path)?)? {
            println!("BCF {} selects {:?}", issue.topic, issue.elements);
        }
    }
    Ok(())
}
