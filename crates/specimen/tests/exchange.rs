use lince_specimen::{
    Source, crystal, macromolecule,
    mol::{self, AtomId, BondId},
};
const SDF: &str = include_str!("data/example.sdf");
const CIF: &str = include_str!("data/cell.cif");
const PDBX: &str = include_str!("data/example.mmcif");
fn export(source: &Source<'_>) -> String {
    let mut out = Vec::new();
    source.write_to(&mut out).unwrap();
    String::from_utf8(out).unwrap()
}
#[test]
fn edit_export_reorder_and_repair() {
    let mut molecule = mol::read_sdf(SDF).unwrap().remove(0);
    assert_eq!(export(&molecule.source), SDF);
    let co = BondId::between(AtomId(1), AtomId(0));
    molecule.set_bond_order(co, 2).unwrap();
    let edited = export(&molecule.source);
    assert_eq!(edited, SDF.replace("  1  2  1  0", "  1  2  2  0"));
    let mut rows: Vec<_> = edited.lines().collect();
    rows.swap(4, 5);
    rows[7] = "  2  1  2  0";
    rows[8] = "  2  3  1  0";
    let reordered = rows.join("\n");
    let reload = mol::read_mol(&reordered).unwrap();
    assert_eq!(
        molecule.match_reordered(&reload).unwrap(),
        [AtomId(1), AtomId(0), AtomId(2)]
    );
    assert_eq!(reload.isotope(AtomId(2)), Some(15));
    let symmetric = SDF
        .replace(" O   ", " N   ")
        .replace("M  ISO  1   3  15\n", "");
    let ambiguous = mol::read_mol(&symmetric).unwrap();
    assert!(ambiguous.match_reordered(&ambiguous).is_err());
    let stereo = SDF.replace("  1  2  1  0", "  1  2  1  6");
    let wedge = mol::read_mol(&stereo).unwrap();
    assert!(!wedge.diagnostics.is_empty());
    assert_eq!(export(&wedge.source), stereo);
}
#[test]
fn nonorthogonal_cell_expansion_and_patches() {
    let mut crystal = crystal::read_cif(CIF).unwrap();
    assert_eq!(crystal.sites()[1].fractional[0].uncertainty, Some(0.01));
    assert!((crystal.volume_angstrom3() - 100. * 3f64.sqrt()).abs() < 1e-8);
    assert_eq!(crystal.supercell([2, 3, 1], 18).unwrap().len(), 18);
    assert!(crystal.supercell([2, 3, 1], 17).is_err());
    let contents = crystal.cell_content().unwrap();
    assert_eq!(contents[&6], 1.);
    assert_eq!(contents[&8], 1.);
    assert!(
        crystal
            .edit_site("O1", ["0", "0", "0"], Some("1.1"))
            .is_err()
    );
    assert_eq!(export(&crystal.source), CIF);
    crystal
        .edit_site("O1", [".125(2)", ".1", ".2"], None)
        .unwrap();
    let mut out = Vec::new();
    crystal.write_to(&mut out).unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        CIF.replace(".25(1)", ".125(2)")
    );
    crystal.edit_site("O1", ["0", "0", "0"], None).unwrap();
    assert!(crystal.write_to(Vec::new()).is_err());
    assert!(crystal::read_cif(&CIF.replace("_cell_angle_beta 90", "_cell_angle_beta 0")).is_err());
}
#[test]
fn screw_operator_and_non_p1_refusal() {
    let screw = CIF.replace("-x,-y,-z", "-x,y+1/2,-z");
    let c = crystal::read_cif(&screw).unwrap();
    let images = c.supercell([1; 3], 10).unwrap();
    assert!(
        images
            .iter()
            .any(|i| i.source_site == 0 && i.fractional == [0., 0.5, 0.])
    );
    let absent = CIF.replace(
        "loop_\n_space_group_symop_operation_xyz\n'x,y,z'\n'-x,-y,-z'",
        "_space_group_IT_number 2",
    );
    assert!(crystal::read_cif(&absent).is_err());
}
#[test]
fn protein_residue_and_alternate_identity_survive_source_reorder() {
    let mut entry = macromolecule::read_mmcif(PDBX).unwrap();
    assert_eq!(entry.chain("A"), Some(0..3));
    assert!(!entry.sequence["A"][1].observed);
    let key = entry
        .sites()
        .iter()
        .find(|k| k.alternate == "B")
        .unwrap()
        .clone();
    assert_eq!(entry.occupancy(&key).unwrap().value, 0.4);
    let missing = entry
        .sites()
        .iter()
        .find(|k| k.atom == "O")
        .unwrap()
        .clone();
    assert!(entry.move_site(&missing, [2.; 3]).is_err());
    entry.move_site(&key, [2., 1., 3.]).unwrap();
    entry
        .annotate(&key.residue, "inspect alternate site")
        .unwrap();
    let s = export(&entry.source);
    assert!(s.contains("19 O O . GLY A 1 ? ? ? ?"));
    let mut lines: Vec<_> = s.lines().collect();
    let first = lines.iter().position(|l| l.starts_with("17 C")).unwrap();
    lines.swap(first, first + 2);
    let reordered = lines.join("\n");
    let re = macromolecule::read_mmcif(&reordered).unwrap();
    assert_eq!(re.annotations()[&key.residue], "inspect alternate site");
    assert_eq!(re.sites(), entry.sites());
    assert_eq!(re.atoms().positions[re.index(&key).unwrap()], [2., 1., 3.]);
    assert_eq!(re.source_serial(&key), Some("18"));
}

#[test]
fn conformer_selection_uses_a_unique_title() {
    let two = format!("{}{}", SDF.replace("example", "first"), SDF);
    let records = mol::read_sdf(&two).unwrap();
    let second = mol::select_conformer(&records, "example").unwrap();
    assert_eq!(export(&second.source), SDF);
    let repeated = SDF.repeat(2);
    assert!(mol::select_conformer(&mol::read_sdf(&repeated).unwrap(), "example").is_err());
}

#[test]
fn represented_amount_is_independent_of_display_and_sample() {
    let mut crystal = crystal::read_cif(CIF).unwrap();
    let original = crystal.sites().len();
    let images = crystal.supercell([2, 1, 1], 16).unwrap();
    let counts = &mut crystal.source.metadata.population;
    counts.amount_mol = Some(1.);
    counts.represented_population = Some(6.02214076e23);
    counts.rendered_instances = images.len();
    let decoded: lince_specimen::Metadata =
        serde_json::from_slice(&serde_json::to_vec(&crystal.source.metadata).unwrap()).unwrap();
    assert_eq!(decoded.population.sample_sites, 0);
    assert_eq!(decoded.population.replicas, 0);
    assert_eq!(decoded.population.rendered_instances, 6);
    assert_eq!(crystal.sites().len(), original);
}
