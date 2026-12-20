use lince_worker::tool::{adapter, fpga};
#[test]
fn retain_negative_slack_and_refuse_unconstrained_clocks() {
    let report=br#"{"utilization":{"SB_IO":{"used":25,"available":206}},
        "fmax":{"clk":{"constraint":100,"achieved":80}},
        "critical_paths":[{"from":"posedge clk","to":"posedge clk","path":[{"delay":3.25},{"delay":9.25}]}]}"#;
    let mut t = fpga::timing(report).unwrap();
    assert_eq!(t.margin(100).unwrap(), -2.5);
    assert!(t.margin(50).is_err());
    t.paths[0].1 = "posedge other".into();
    assert_eq!(t.crossings(), ["posedge clk → posedge other"]);
    assert!(t.margin(100).is_err());
    t.frequencies.clear();
    t.paths.clear();
    assert!(t.margin(50).is_err());
    t.paths.push(("<async>".into(), "<async>".into(), 12.5));
    assert_eq!(t.margin(50).unwrap(), 7.5);
}
#[test]
fn design_only_adapters_keep_intermediates_separate() {
    assert_eq!(adapter("icarus.elaborate").unwrap().inputs, &["design.sv"]);
    assert_eq!(fpga::SYNTH.inputs, &["design.sv"]);
    assert_eq!(fpga::ROUTE.inputs, &["netlist.json", "io.pcf"]);
    assert_eq!(fpga::PACK.inputs, &["routed.asc"]);
    assert_eq!(fpga::PACK.outputs, &["design.bin"]);
    assert!(fpga::routing(b".device 1k\n.logic_tile 1 1\n.io_tile 0 1\n").is_err());
    assert!(fpga::bitstream(&[0; 1024]).is_err());
}
