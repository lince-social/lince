//! A board from a project's sheet, written through the KiCad codec the way the project's own writer
//! writes one (`Session::add_board_from_sheet_with` in `lince-ailuros-project`): a blank board of
//! the copper stack and the outline, then every part of the sheet placed once with
//! `PlaceLibraryFootprint`, its library footprint copied whole and each pad on the sheet net of
//! its pin. `lince-ecad` sits below that writer and cannot call it, so its tests start from the
//! same kind of bytes this way, with the anchors each test works out by hand.
use lince_ecad::Point;
use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::circuit::ProjectSheet;
use lince_ecad::kicad::component::local_footprint;
use lince_ecad::kicad::edit::{self, Change, Edit, Target};
use lince_ecad::kicad::sexpr::Source;
use lince_ecad::kicad::{BOARD_VERSION, Identities, Side, nm_to_mm};
use std::collections::BTreeMap;

/// The board `files`' sheet becomes on `copper` (front first) inside a `outline` rectangle from
/// the origin, each part on the front, unturned, at its anchor in `at`; with the file name KiCad
/// opens it under, the root sheet's stem.
pub fn placed(
    files: &BTreeMap<String, Vec<u8>>,
    copper: &[&str],
    outline: Point,
    at: &[(&str, Point)],
    ids: &mut Identities,
) -> Result<(String, BoardFile), String> {
    let sheet = ProjectSheet::read(files)?;
    let file = format!("{}.kicad_pcb", sheet.root().trim_end_matches(".kicad_sch"));
    // Every symbol pin of a terminal takes the net the projection names, as the writer does.
    let projection = sheet.project(files, 1)?;
    let mut net_of = BTreeMap::new();
    for net in projection.document.design().nets.values() {
        for pin in &net.pins {
            net_of.insert(*pin, net.name.clone());
        }
    }
    // KiCad 10 numbers F.Cu 0, B.Cu 2 and In<n>.Cu 2 + 2n.
    let mut layers = Vec::new();
    for name in copper {
        let id = match *name {
            "F.Cu" => 0,
            "B.Cu" => 2,
            inner => {
                let n: i64 = inner
                    .trim_start_matches("In")
                    .trim_end_matches(".Cu")
                    .parse()
                    .map_err(|_| format!("{inner} is not a copper layer name"))?;
                2 + 2 * n
            }
        };
        layers.push(format!("({id} \"{name}\" signal)"));
    }
    let blank = format!(
        "(kicad_pcb (version {BOARD_VERSION}) (generator \"lince\")\n  (general (thickness 1.6)) \
         (paper \"A4\")\n  (layers {} (1 \"F.Mask\" user) (3 \"B.Mask\" user) (13 \"F.Paste\" user) \
         (15 \"B.Paste\" user) (5 \"F.SilkS\" user) (7 \"B.SilkS\" user) (25 \"Edge.Cuts\" user) \
         (31 \"F.CrtYd\" user) (29 \"B.CrtYd\" user) (35 \"F.Fab\" user) (33 \"B.Fab\" user))\n  \
         (setup (pad_to_mask_clearance 0))\n  (gr_rect (start 0 0) (end {} {}) (stroke (width \
         0.05) (type default)) (fill no) (layer \"Edge.Cuts\") (uuid \"{}\")))\n",
        layers.join(" "),
        nm_to_mm(outline[0]),
        nm_to_mm(outline[1]),
        ids.next()
    );
    let mut edits = Vec::new();
    for part in sheet.parts()? {
        let anchor = at
            .iter()
            .find(|(reference, _)| *reference == part.reference)
            .map(|(_, point)| *point)
            .ok_or_else(|| format!("no anchor is given for {}", part.reference))?;
        let (_, library) = local_footprint(files, &part.footprint)?;
        let nets = part
            .pins
            .iter()
            .filter_map(|(number, pin)| {
                let net = net_of.get(projection.pins.get(pin)?)?;
                Some((number.clone(), net.clone()))
            })
            .collect();
        edits.push(Edit {
            file: file.clone(),
            target: Target::Root,
            change: Change::PlaceLibraryFootprint {
                text: String::from_utf8(library.bytes().to_vec()).map_err(|e| e.to_string())?,
                lib_id: part.footprint.clone(),
                uuid: ids.next(),
                at: anchor,
                rotation_mdeg: 0,
                side: Side::Front,
                path: Some(part.path.clone()),
                reference: part.reference.clone(),
                value: part
                    .footprint
                    .split_once(':')
                    .map_or(part.footprint.as_str(), |(_, name)| name)
                    .to_owned(),
                nets,
            },
        });
    }
    let mut sources = BTreeMap::from([(file.clone(), Source::parse(&file, blank.as_bytes())?)]);
    let staged = edit::apply(&mut sources, &edits)?;
    let board = BoardFile::parse(&file, &staged.bytes[&file])?;
    Ok((file, board))
}
