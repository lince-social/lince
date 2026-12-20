use super::{Candidate, Catalog, Session, sha256_hex};
use crate::{parts, session::Staged, sources::read_model_selections};
use lince_ailuros_package::Role;
use lince_ecad::kicad::{board::BoardFile, sheet::SheetFile};
use std::collections::BTreeMap;

/// An asset is separately distributable. A symbol used inside a sheet and the
/// symbol library a builder might distribute are two different candidates.
pub(super) fn asset_kind(path: &str) -> Option<(&'static str, &'static str)> {
    let lower = path.to_ascii_lowercase();
    let ext = lower.rsplit('.').next()?;
    Some(match ext {
        "kicad_sym" => ("symbol-library", "distribute symbol collection"),
        "kicad_mod" => ("footprint-library", "distribute footprint"),
        "step" | "stp" | "wrl" | "stl" | "obj" | "3mf" => {
            ("mechanical-asset", "rebuild housing and assembly")
        }
        "lib" | "spice" | "cir" | "sub" | "mod" if path.starts_with("electronics/") => {
            ("simulation-model", "repeat electrical simulation")
        }
        "woff" | "woff2" | "ttf" | "otf" => ("font", "print drawings"),
        "png" | "jpg" | "jpeg" | "svg" if !path.starts_with("evidence/") => {
            ("artwork", "redistribute artwork")
        }
        "bit" | "elf" | "bin" | "hex" if path.starts_with("firmware/") => {
            ("binary-firmware", "install controller")
        }
        "lef" | "def" | "spef" | "gds" | "gdsii" | "oas" | "lib"
            if path.starts_with("silicon/") =>
        {
            ("process-file", "fabricate silicon")
        }
        "a" | "so" | "dll" | "dylib" => ("binary-library", "link binary library"),
        _ => return None,
    })
}

impl Catalog {
    pub(super) fn sources(&mut self, s: &Session, path: &str, file: &Staged) {
        if file.role == Role::Derived {
            return;
        }
        if path.ends_with(".kicad_sch") {
            self.sheet(s, path, &file.bytes)
        } else if path.ends_with(".kicad_pcb") {
            self.board(s, path, &file.bytes)
        } else if path == crate::sources::MODEL_SELECTIONS_PATH {
            match read_model_selections(&file.bytes) {
                Ok(models) => {
                    for m in models {
                        let Some(source) = s.sources().get(&m.file) else {
                            self.gap(&format!("Missing model {} for {}", m.file, m.occurrence));
                            continue;
                        };
                        if m.digest != source.digest {
                            self.gap(&format!(
                                "Stale model pin · {} needs {}",
                                m.occurrence, m.file
                            ))
                        }
                        let kind = asset_kind(&m.file)
                            .unwrap_or(("behavior-model", "simulate selected behavior"));
                        let model = self.add(
                            Candidate::new(
                                kind.0,
                                &m.file,
                                "file",
                                &m.file,
                                &source.digest,
                                kind.1,
                            )
                            .payload(&source.digest),
                        );
                        let identity = serde_json::to_string(&m).expect("finite selection");
                        let mut c = Candidate::new(
                            "model-binding",
                            path,
                            &m.occurrence,
                            &format!(
                                "{} · {} {} · {}",
                                m.occurrence, m.model, m.model_revision, m.variant
                            ),
                            &identity,
                            "simulate selected behavior",
                        );
                        c.requires.insert(model);
                        c.paths.insert(m.file);
                        self.add(c);
                    }
                }
                Err(_) => self.gap("Unreadable model selections."),
            }
        } else if path.starts_with(parts::DIRECTORY)
            && (path.ends_with("/closure.json") || path.ends_with("/fork.json"))
        {
            self.supplier(path, file)
        } else if let Some((kind, op)) = asset_kind(path) {
            self.add(
                Candidate::new(kind, path, "file", path, &file.digest, op).payload(&file.digest),
            );
        }
        if path.contains("/vendor/") && path.starts_with("firmware/") {
            let vendor = path.split_once("/vendor/").map(|v| v.1).unwrap_or_default();
            let name = vendor.split('/').next().unwrap_or_default();
            if !name.is_empty() {
                let mut c = Candidate::new(
                    "vendored-source",
                    path,
                    "file",
                    name,
                    &file.digest,
                    "redistribute vendored source",
                )
                .payload(&file.digest);
                c.item.source = "staged vendor directory".into();
                self.add(c);
            }
        }
    }
    fn supplier(&mut self, path: &str, file: &Staged) {
        let Ok(package) = parts::pinned(path, &file.bytes) else {
            return self.gap(&format!("Unreadable supplier package · {path}"));
        };
        let row = &package.entry;
        let mut part = Candidate::new(
            "supplier-package",
            path,
            "file",
            &format!(
                "{} · {} · {}",
                row.library,
                row.key,
                row.revision
                    .as_deref()
                    .unwrap_or(&package.catalogue_revision)
            ),
            &file.digest,
            "source and replace part",
        )
        .payload(&file.digest);
        for artifact in &package.files {
            let mut c = Candidate::new(
                "supplier-artifact",
                path,
                &format!("{}:{}", artifact.kind.name(), artifact.path),
                &format!("{} · {}", row.key, artifact.kind.name()),
                &artifact.sha256,
                "incorporate supplied artifact",
            );
            c.hint = row.rights.of(artifact.kind).license.clone();
            c.item.sha256 = Some(artifact.sha256.clone());
            c.item.included = true;
            c.item.digest_scope = Some("member inside a supplier package".into());
            part.requires.insert(self.add(c));
        }
        if !package.withheld.is_empty() {
            self.gap(&format!(
                "{} excluded supplier files · {path}",
                package.withheld.len()
            ))
        }
        self.add(part);
    }
    fn sheet(&mut self, s: &Session, path: &str, bytes: &[u8]) {
        let Ok(sheet) = SheetFile::parse(path, bytes) else {
            return self.gap(&format!("Unreadable schematic · {path}"));
        };
        let mut symbols = BTreeMap::new();
        for lib in sheet.lib_symbols() {
            let Some(span) = sheet.source().span(lib.node) else {
                self.gap("Missing symbol definition.");
                continue;
            };
            let hash = sha256_hex(&bytes[span.start..span.end]);
            let mut symbol = Candidate::new(
                "symbol",
                path,
                &lib.name,
                &lib.name,
                &hash,
                "incorporate schematic symbol",
            );
            symbol.hint = lib
                .property("License")
                .or_else(|| lib.property("Licence"))
                .map(|p| p.value.clone());
            symbols.insert(lib.name.clone(), self.add(symbol));
        }
        for instance in sheet.symbols() {
            let mut part = Candidate::new(
                "physical-part",
                path,
                &instance.uuid,
                &format!(
                    "{} · {} · {}",
                    instance.reference, instance.value, instance.lib_id
                ),
                &format!(
                    "{}\0{}\0{}",
                    instance.lib_id,
                    instance.value,
                    instance.footprint.as_deref().unwrap_or_default()
                ),
                "purchase and replace part",
            );
            if let Err(why) = self.order(s, &mut part, instance) {
                self.gap(&format!("{} · {why}", instance.reference));
                self.unresolved.insert(part.item.id.clone());
            }
            match symbols.get(&instance.lib_id) {
                Some(id) => {
                    part.requires.insert(id.clone());
                }
                None => self.gap(&format!(
                    "Missing definition · {} needs {}",
                    instance.reference, instance.lib_id
                )),
            }
            if let Some(footprint) = instance
                .footprint
                .as_deref()
                .filter(|f| !f.trim().is_empty())
            {
                let c = Candidate::new(
                    "footprint",
                    path,
                    footprint,
                    footprint,
                    footprint,
                    "fabricate footprint",
                );
                part.requires.insert(self.add(c));
            }
            self.add(part);
        }
        let parent = path.rsplit_once('/').map_or("", |(a, _)| a);
        for child in sheet.sheets() {
            let file = format!("{parent}/{}", child.file.trim_start_matches("./"));
            if !s.sources().contains_key(&file) {
                self.gap(&format!("Missing sheet · {path} needs {}", child.file))
            }
        }
    }
    fn board(&mut self, s: &Session, path: &str, bytes: &[u8]) {
        let Ok(board) = BoardFile::parse(path, bytes) else {
            return self.gap(&format!("Unreadable board · {path}"));
        };
        for p in board.placements() {
            let mut fp = Candidate::new(
                "board-footprint",
                path,
                &p.uuid,
                &format!("{} · {}", p.reference().unwrap_or("?"), p.lib_id),
                &p.lib_id,
                "fabricate board",
            );
            if let Some(node) = board.source().node(p.node) {
                for model in node.children("model").filter_map(|node| node.text(1)) {
                    let parent = path.rsplit_once('/').map_or("", |(a, _)| a);
                    let relative = model
                        .strip_prefix("${KIPRJMOD}/")
                        .unwrap_or(model)
                        .trim_start_matches("./");
                    let file = format!("{parent}/{relative}");
                    if let Some(src) = s.sources().get(&file) {
                        let (kind, op) = asset_kind(&file)
                            .unwrap_or(("mechanical-asset", "rebuild housing and assembly"));
                        fp.requires.insert(
                            self.add(
                                Candidate::new(kind, &file, "file", &file, &src.digest, op)
                                    .payload(&src.digest),
                            ),
                        );
                    } else {
                        let c = Candidate::new(
                            "external-model",
                            path,
                            model,
                            &format!("3D model for {}", p.lib_id),
                            model,
                            "check physical clearance",
                        );
                        let id = self.add(c);
                        self.gap(&format!("Uncovered 3D reference · {} needs {id}", p.lib_id));
                        fp.requires.insert(id);
                    }
                }
            }
            self.add(fp);
        }
    }
}
