//! Exercise the source-to-waveform route, independent of external tools.
use lince_mixed_signal::hdl::{
    VcdLimits, capture,
    sv::{
        Design,
        timeline::{self, EXAMPLE, INPUTS, RULES, simulate},
    },
};

#[test]
fn parameterized_ram_read_and_source_cursor() {
    let d = Design::with_parameters(EXAMPLE, "samples", timeline::parameters("WIDTH=8").unwrap())
        .unwrap();
    assert_eq!(d.clocks().into_iter().collect::<Vec<_>>(), ["clk"]);
    let r = simulate(d, INPUTS, RULES, "").unwrap();
    assert_eq!(r.failures, 0, "{:?}", r.findings);
    assert!(r.window("stage.q 15").unwrap().contains("[2a]"));
    assert!(r.window("line=14 15").unwrap().contains("ram[2]"));
    assert!(r.window("q 25").unwrap().contains("[xxxxxxxx]"));
    let v = capture::write_tracks(&r.tracks, &r.times, "samples").unwrap();
    let parsed = capture::read(&v, VcdLimits::default()).unwrap();
    assert_eq!(parsed.at("samples.ram[2]", 5).unwrap().number(), Some(42));
    assert_eq!(parsed.at("samples.stage.q", 15).unwrap().number(), Some(42));
    let d = Design::with_parameters(
        EXAMPLE,
        "samples",
        timeline::parameters("WIDTH=12").unwrap(),
    )
    .unwrap();
    assert_eq!(d.read("stage.q").unwrap().width, 12);
}
#[test]
fn simultaneous_nonblocking_read_and_inconclusive_writes() {
    let source = "module mem(input logic clk, we, a, input logic [3:0] d,output logic [3:0] q);
    logic [3:0] m [1:0];
    always_ff @(posedge clk) begin
        if (we) m[a]<=d;
        q<=m[0];
    end endmodule";
    let d = Design::parse(source, "mem").unwrap();
    let t = simulate(
        d,
        "clock clk 10 40; 0 we 1; 0 a 0; 0 d 9; 11 d 10; 21 a x; 21 d 11; 30 we 0",
        "expect 5 q x; expect 15 q 9; expect 25 q 10; expect 35 q 4'b101x",
        "",
    )
    .unwrap();
    assert_eq!(t.failures, 0, "{:?}", t.findings);
}
#[test]
fn detect_feedback_or_unsupported_before_stimulus() {
    for src in [
        "module m(output logic x); assign x=!x; endmodule",
        "module m(output logic x); initial x=0; endmodule",
        "module m(input logic a,output logic x); logic q=a; assign x=q; endmodule",
        "module m(input logic clk,output wire x); always @(posedge clk) x<=1; endmodule",
        "module m(input logic clk,output logic x); wire a; always @(posedge clk) a<=1; assign x=a; endmodule",
        "module m(output logic x); m self(.x(x)); endmodule",
        "module m(input logic a,output logic x); wire c=!a; always_ff @(posedge c) x<=a; endmodule",
        "module m(input logic a,output logic x); always_ff @(posedge a) x<=1; assign x=a; endmodule",
    ] {
        assert!(Design::parse(src, "m").is_err())
    }
}
#[test]
fn gate_reference_and_timing_findings_share_the_clock() {
    let source =
        "module m(input logic clk,a,b,output logic q); always_ff @(posedge clk) q<=a&b; endmodule";
    let r = simulate(
        Design::parse(source, "m").unwrap(),
        "clock clk 10 20; 0 a 0; 0 b 1; 4 a 1; 6 a 0",
        "pulse clk 4; setup a clk 2; hold a clk 2; expect 15 q 0",
        "and y a b; dff q y clk",
    )
    .unwrap();
    assert_eq!(r.compared, r.times.len());
    assert_eq!(r.failures, 2, "{:?}", r.findings);
    assert_eq!((r.findings[0].ns, r.findings[1].ns), (5, 6));
}
