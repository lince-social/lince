//! Inspect a bounded local pack without any network lookup.
use lince_specimen::properties::pack::{Kind, Pack};
use std::io::Read;
fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [path, material, temp, pressure] = args.as_slice() else {
        return Err("expected pack.json material kelvin pressure_pa".into());
    };
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let pack = Pack::import(&bytes)?;
    let t = temp.parse().map_err(|_| "bad temperature")?;
    let p = pressure.parse().map_err(|_| "bad pressure")?;
    for c in pack.inspect() {
        println!(
            "{} [{}] · {} · {:?}",
            c.id,
            c.source_revision,
            c.method,
            c.value.si()
        );
    }
    for kind in [Kind::Density, Kind::Elastic, Kind::Conductivity] {
        println!("{kind:?}: {:?}", pack.resolve(material, kind, t, p));
    }
    Ok(())
}
