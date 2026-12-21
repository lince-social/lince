//! The same registered adder can be evaluated on an FPGA without
//! adopting a board. No programming cable or vendor service is a test input.
use super::*;
use implementation::{Phase, adoption};
use lince_ailuros_project::{logic::Rebuild, session::sha256_hex};
use lince_worker::tool::fpga as device;

fn probe(id: &str) {
    let tool = External::fpga_reference(id);
    println!(
        "{} · {} · {}",
        tool.pin(),
        tool.fingerprint().unwrap(),
        tool.check_fpga().unwrap()
    );
}

#[test]
#[ignore = "requires the locked FPGA tools and a delegated worker"]
fn xor_cell_with_yosys() {
    probe("yosys.synthesize");
}

#[test]
#[ignore = "requires the locked FPGA tools and a delegated worker"]
fn xor_pads_with_nextpnr() {
    probe("nextpnr.ice40");
}

#[test]
#[ignore = "requires the locked FPGA tools and a delegated worker"]
fn empty_image_with_icepack() {
    probe("icepack.bitstream");
}

fn select(id: &'static str) -> Result<External, String> {
    Ok(if id == "icarus.elaborate" {
        External::icarus_reference(id)
    } else {
        External::fpga_reference(id)
    })
}

// HX8K CT256 pad identities from the pinned IceStorm icebox pin table.
// F9 is the global buffer input at (17,33,1). These are simulation pin
// assignments only. No physical wires or firmware bridges are claimed.
fn constraints() -> String {
    let mut pcf = String::from("# MHz 25\nset_io clk F9\n");
    for (bus, pads) in [
        ("pixel", ["A1", "A2", "A5", "A6", "A7", "A9", "A10", "A11"]),
        ("bias", ["B1", "B2", "B3", "B4", "B5", "B6", "B7", "B8"]),
        (
            "result",
            ["B9", "B10", "B11", "B12", "B13", "B14", "B15", "B16"],
        ),
    ] {
        for (i, pad) in pads.iter().enumerate() {
            pcf.push_str(&format!("set_io {bus}[{i}] {pad}\n"));
        }
    }
    pcf
}

fn retain(s: &mut Session, id: &str, phase: &str, job: Job) {
    job().unwrap().stage(s).unwrap();
    let report = Receipt::read(s, id, phase).unwrap();
    println!("{}", report.summary(s));
    report.carry(s, &mut Inputs::default()).unwrap();
}

#[test]
#[ignore = "requires Icarus and the locked offline FPGA flow under worker confinement"]
fn registered_ice40_build_repeats_without_adopting_unwired_hardware() {
    with_project(|s, case| {
        let host = s.scene().installed_at("PX-03").unwrap();
        let id = &case.verified;
        let file = path(id, "io.pcf");
        let pcf = constraints();
        change(
            s,
            Edit::Source {
                path: file.clone(),
                bytes: pcf.as_bytes().to_vec(),
            },
        );
        let job = implementation::prepare(s, id.clone(), Phase::Elaborate, select).unwrap();
        retain(s, id, "elaboration", job);
        let job = external::prepare(s, id, false, select).unwrap();
        retain(s, id, "synthesis", job);
        let get = |session: &Session, name: &str| {
            session
                .require_current(&path(id, name))
                .unwrap()
                .bytes
                .to_vec()
        };
        let cells = device::resources(&get(s, "netlist.json")).unwrap();
        let flops: usize = cells
            .iter()
            .filter(|(k, _)| k.starts_with("SB_DFF"))
            .map(|(_, n)| *n)
            .sum();
        assert_eq!(
            flops, 24,
            "all 16 inputs and 8 outputs must remain registered"
        );
        assert!(cells.get("SB_LUT4").copied().unwrap_or(0) > 0);
        let job = implementation::prepare(s, id.clone(), Phase::Route, select).unwrap();
        retain(s, id, "routing", job);
        let timing = device::timing(&get(s, "timing.json")).unwrap();
        assert_eq!(timing.resources["SB_IO"].0, 25);
        assert_eq!(timing.frequencies.len(), 1);
        assert!(timing.crossings().is_empty());
        let margin = timing.margin(25).unwrap();
        assert!(margin >= 0.);
        let route = implementation::read(s, id).unwrap();
        assert!(route.registered);
        assert_eq!(route.target, device::TARGET);
        assert_eq!(route.mhz, 25);
        assert_eq!(route.margin_ns, Some(margin));
        let job = implementation::prepare(s, id.clone(), Phase::Pack, select).unwrap();
        retain(s, id, "bitstream", job);
        let image = get(s, "design.bin");
        device::bitstream(&image).unwrap();
        let job = adoption::rebuild(s, id.clone(), select).unwrap();
        retain(s, id, "rebuild", job);
        let replay: Rebuild = serde_json::from_slice(&get(s, "rebuild.json")).unwrap();
        assert_eq!(replay.image, sha256_hex(&image));
        assert_eq!(replay.target, device::TARGET);

        // A correct offline image cannot fill the missing physical links.
        assert_eq!(route.gaps().len(), 25);
        let refusal = adoption::choice(s, id.clone(), "unprogrammed".into()).unwrap_err();
        assert_eq!(refusal, route.gaps().join("\n"));
        assert_eq!(s.scene().installed_at("PX-03"), Some(host));
        change(
            s,
            Edit::Source {
                path: file,
                bytes: pcf.replace("MHz 25", "MHz 50").into_bytes(),
            },
        );
        assert!(s.require_current(&path(id, "design.bin")).is_err());
        assert!(adoption::rebuild(s, id.clone(), select).is_err());
    });
}
