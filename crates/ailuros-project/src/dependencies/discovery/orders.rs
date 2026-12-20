//! A selected order can change while the symbol, value and footprint
//! remain the same. Identify the order and each of its linked assets.
use super::{Candidate, Catalog, Session, sha256_hex};
use lince_ecad::{
    catalogue::{ArtifactKind, component},
    kicad::{sheet::SymbolInstance, symbol},
};

impl Catalog {
    pub(super) fn order(
        &mut self,
        s: &Session,
        part: &mut Candidate,
        instance: &SymbolInstance,
    ) -> Result<(), String> {
        let Some((id, code)) = instance.component_order()? else {
            return Ok(());
        };
        let path = component::path(id)?;
        let member = s.require_current(&path)?;
        let record = component::Record::read(&path, &member.bytes)?;
        if instance.lib_id != record.symbol {
            return Err(format!(
                "Reconcile {} with its order {id}.",
                instance.reference
            ));
        }
        let order = record.order(code)?;
        part.item.revision =
            sha256_hex(format!("{}\0{}\0{}", part.item.revision, member.digest, code).as_bytes());
        part.paths.insert(path.clone());
        part.label
            .push_str(&format!(" · {} {code}", record.manufacturer));
        let mut selected = Candidate::new(
            "component-order",
            &path,
            code,
            &format!(
                "{} {code} · {} · {}",
                record.manufacturer, record.reference, order.package
            ),
            &member.digest,
            "purchase and replace part",
        );
        for a in &record.assets {
            let kind = a.kind.name();
            let actual = s.require_current(&a.path).and_then(|file| {
                if a.kind == ArtifactKind::Symbol {
                    let name = record
                        .symbol
                        .split_once(':')
                        .ok_or("Missing library nickname.")?
                        .1;
                    Ok(sha256_hex(
                        symbol::definition_text(&a.path, &file.bytes, name)?.as_bytes(),
                    ))
                } else {
                    Ok(file.digest.clone())
                }
            });
            let mut asset = Candidate::new(
                "component-asset",
                &path,
                kind,
                &format!("{} · {kind} · {}", record.symbol, a.revision),
                &serde_json::to_string(a).expect("component asset fields"),
                match a.kind {
                    ArtifactKind::Symbol => "incorporate schematic symbol",
                    ArtifactKind::Footprint => "fabricate footprint",
                    ArtifactKind::Model3d => "check physical clearance",
                    ArtifactKind::Simulation => "simulate selected behavior",
                },
            );
            asset.hint.clone_from(&a.rights.license);
            asset.paths.insert(a.path.clone());
            if !actual
                .as_ref()
                .is_ok_and(|hash| Some(hash) == a.digest.as_ref())
            {
                self.gap(&format!(
                    "Missing or changed {kind} · {id} needs {}",
                    a.path
                ));
                self.unresolved.insert(asset.item.id.clone());
            } else if a.kind != ArtifactKind::Symbol
                && let Some(hash) = &a.digest
            {
                asset = asset.payload(hash);
            }
            selected.requires.insert(self.add(asset));
        }
        part.requires.insert(self.add(selected));
        Ok(())
    }
}
