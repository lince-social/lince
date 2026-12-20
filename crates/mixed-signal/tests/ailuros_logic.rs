// non-lean-yet

//! `logic_comparison` from Ailuros 22: the saturating pixel block against the
//! Rust reference over every input pair, the first difference of a truncated
//! carry, and the four independent hardware claims.
//!
//! No simulator, synthesis tool or device takes part. The comparison is a Rust
//! sweep and the waveform is a native trace.

use lince_mixed_signal::{
    Logic,
    hdl::{
        self, Claim, Difference, Open, PIXEL_PAIRS, Timing, Trace, Value, VcdLimits,
        compare_all_pairs, compare_all_pairs_registered, first_difference, hardware_claim,
        read_vcd, readable_evidence, saturating_reference, write_vcd,
    },
};
use std::sync::atomic::AtomicBool;

/// The synthesizable block: a ninth bit preserves the overflow and a bright
/// pixel saturates bright.
fn correct_pixel(pixel: u64, bias: u64) -> u64 {
    let total = pixel + bias;
    if total & 0x100 != 0 {
        0xff
    } else {
        total & 0xff
    }
}

/// The same block with the carry bit deliberately truncated.
fn wrapping_pixel(pixel: u64, bias: u64) -> u64 {
    (pixel + bias) & 0xff
}

#[test]
fn all_65536_pairs_match_the_rust_saturating_reference() {
    assert_eq!(PIXEL_PAIRS, 65_536);
    assert_eq!(saturating_reference(0, 0), 0);
    assert_eq!(saturating_reference(1, 255), 255);
    assert_eq!(saturating_reference(255, 255), 255);
    assert_eq!(saturating_reference(100, 55), 155);

    // Combinational and registered, including the flushed final sample.
    compare_all_pairs(correct_pixel).unwrap();
    compare_all_pairs_registered(correct_pixel).unwrap();

    // A block that drops the last pair would be caught by the count, not
    // silently accepted.
    let short = |pixel: u64, bias: u64| {
        if (pixel, bias) == (255, 255) {
            0
        } else {
            correct_pixel(pixel, bias)
        }
    };
    let difference = compare_all_pairs_registered(short).unwrap_err();
    assert_eq!(difference.vector, vec![255, 255]);
    assert_eq!(difference.at_ns, u64::from(PIXEL_PAIRS));
}

#[test]
fn a_truncated_carry_locates_its_failing_vector_in_source_and_waveform() {
    // A wraparound implementation first fails at 1 + 255.
    let difference = compare_all_pairs(wrapping_pixel).unwrap_err();
    assert_eq!(difference.signal, "result");
    assert_eq!(difference.vector, vec![1, 255]);
    assert_eq!(difference.expected, "255");
    assert_eq!(difference.observed, "0");
    // Pixel 1, bias 255 is the 512th pair, applied at nanosecond 511.
    assert_eq!(difference.at_ns, 511);
    assert_eq!(
        difference,
        Difference {
            at_ns: 511,
            signal: "result".to_owned(),
            expected: "255".to_owned(),
            observed: "0".to_owned(),
            vector: vec![1, 255],
        }
    );

    // The registered wrapper sees it one edge later.
    let registered = compare_all_pairs_registered(wrapping_pixel).unwrap_err();
    assert_eq!(registered.signal, "result_q");
    assert_eq!(registered.at_ns, 512);
    assert_eq!(registered.vector, vec![1, 255]);

    // The same vector is locatable in a waveform without the source.
    let byte = |bits: u64| Value::Vector { width: 8, bits };
    let mut reference = Trace::default();
    let mut candidate = Trace::default();
    for (at_ns, pixel, bias) in [(510_u64, 1_u64, 254_u64), (511, 1, 255)] {
        reference.push("pixel", at_ns, byte(pixel)).unwrap();
        reference.push("bias", at_ns, byte(bias)).unwrap();
        reference
            .push(
                "result",
                at_ns,
                byte(u64::from(saturating_reference(pixel as u8, bias as u8))),
            )
            .unwrap();
        candidate.push("pixel", at_ns, byte(pixel)).unwrap();
        candidate.push("bias", at_ns, byte(bias)).unwrap();
        candidate
            .push("result", at_ns, byte(wrapping_pixel(pixel, bias)))
            .unwrap();
    }
    let located = first_difference(&reference, &candidate).unwrap();
    assert_eq!(located.at_ns, 511);
    assert_eq!(located.signal, "result");
    assert_eq!(located.expected, "11111111");
    assert_eq!(located.observed, "00000000");
    // The vector carries the other signals: bias then pixel, in name order.
    assert_eq!(located.vector, vec![255, 1]);
    assert!(first_difference(&reference, &reference).is_none());
}

#[test]
fn a_missing_synthesis_provider_leaves_the_trace_readable_and_the_claim_open() {
    let simulated = [Claim::Simulated {
        trace: "logic/pixels.vcd".to_owned(),
    }];
    let open = hardware_claim(&simulated);
    assert!(open.is_open());
    let Open::Yes { reason } = &open else {
        panic!("a block with no netlist cannot be closed");
    };
    assert!(reason.contains("synthesis"));
    assert!(reason.contains("simulation evidence stays readable"));
    // The trace is still readable, and still labelled as simulation.
    let readable = readable_evidence(&simulated);
    assert_eq!(readable["simulation"], ["logic/pixels.vcd"]);
    assert!(!readable.contains_key("synthesis"));

    // Each claim is independent: a netlist does not close timing, and closed
    // timing is not a fabricated part.
    let mut claims = simulated.to_vec();
    claims.push(Claim::Synthesized {
        netlist: "logic/correct_pixel.synth.v".to_owned(),
        tool: "yosys".to_owned(),
    });
    assert!(hardware_claim(&claims).is_open());
    claims.push(Claim::TimingClosed {
        report: "verification/timing-ss.rpt".to_owned(),
        corner: "ss-0p9v-125c".to_owned(),
    });
    let Open::Yes { reason } = hardware_claim(&claims) else {
        panic!("an unfabricated block leaves silicon qualification open");
    };
    assert!(reason.contains("fabricated"));
    claims.push(Claim::Fabricated {
        lot: "evidence/lot-0001".to_owned(),
        process: "test-process".to_owned(),
    });
    let Open::No { evidence } = hardware_claim(&claims) else {
        panic!("all four claims close the hardware question");
    };
    assert_eq!(evidence.len(), 4);

    // Simulation, synthesis, timing and fabrication stay distinguishable.
    let readable = readable_evidence(&claims);
    assert_eq!(readable.len(), 4);
    for kind in ["simulation", "synthesis", "timing", "fabrication"] {
        assert_eq!(readable[kind].len(), 1, "{kind} evidence is not separate");
    }

    // No evidence at all is open on simulation first.
    assert!(hardware_claim(&[]).is_open());
}

#[test]
fn a_trace_round_trips_through_the_bounded_vcd_reader_and_writer() {
    let mut trace = Trace::default();
    for (at_ns, level) in [(0_u64, Logic::Low), (4, Logic::High), (9, Logic::Z)] {
        trace.push("clk", at_ns, Value::Scalar(level)).unwrap();
    }
    for (at_ns, bits) in [(0_u64, 0_u64), (4, 1365), (9, 2730)] {
        trace
            .push("counts", at_ns, Value::Vector { width: 12, bits })
            .unwrap();
    }
    assert_eq!(trace.span_ns(), 9);
    assert_eq!(trace.changes(), 6);
    assert_eq!(trace.at("counts", 5).unwrap().number(), Some(1365));
    assert_eq!(trace.at("counts", 3).unwrap().number(), Some(0));
    assert_eq!(trace.at("clk", 9), Some(Value::Scalar(Logic::Z)));
    assert_eq!(trace.at("absent", 0), None);

    let mut document = Vec::new();
    write_vcd(&trace, &mut document).unwrap();
    let text = String::from_utf8(document.clone()).unwrap();
    assert!(text.contains("$timescale 1ns $end"));
    assert!(text.contains("$var wire 12 s1 counts $end"));
    assert!(text.contains("$dumpvars"));
    assert!(text.contains("#4"));
    let read_back = read_vcd(&document, VcdLimits::default()).unwrap();
    assert_eq!(read_back, trace);
    assert!(first_difference(&trace, &read_back).is_none());
}

#[test]
fn the_vcd_reader_refuses_an_oversized_document_too_many_signals_and_changes() {
    let limits = VcdLimits::default();
    assert_eq!(limits.max_bytes, 4 * 1024 * 1024);
    assert_eq!(limits.max_signals, 256);
    assert_eq!(limits.max_changes, 65_536);

    let mut trace = Trace::default();
    for index in 0..8_u64 {
        trace
            .push(&format!("n{index}"), index, Value::Scalar(Logic::High))
            .unwrap();
    }
    let mut document = Vec::new();
    write_vcd(&trace, &mut document).unwrap();
    read_vcd(&document, limits).unwrap();

    let tight = VcdLimits {
        max_bytes: 16,
        ..limits
    };
    assert!(
        read_vcd(&document, tight)
            .unwrap_err()
            .contains("over the 16 byte limit")
    );
    let few = VcdLimits {
        max_signals: 4,
        ..limits
    };
    assert!(
        read_vcd(&document, few)
            .unwrap_err()
            .contains("more than 4 signals")
    );
    let brief = VcdLimits {
        max_changes: 3,
        ..limits
    };
    assert!(
        read_vcd(&document, brief)
            .unwrap_err()
            .contains("more than 3 changes")
    );

    // A change naming a signal that was never declared is refused by name.
    assert!(
        read_vcd(
            b"$timescale 1ns $end\n$var wire 1 s0 a $end\n$enddefinitions $end\n#0\n1s9\n",
            limits
        )
        .unwrap_err()
        .contains("s9")
    );
    // A different timescale is not the kernel time base.
    assert!(
        read_vcd(b"$timescale 1ps $end\n$enddefinitions $end\n", limits)
            .unwrap_err()
            .contains("1ps")
    );
    // Time may not move backwards.
    assert!(
        read_vcd(
            b"$timescale 1ns $end\n$var wire 1 s0 a $end\n$enddefinitions $end\n#4\n1s0\n#1\n0s0\n",
            limits
        )
        .unwrap_err()
        .contains("backwards")
    );
}

#[test]
fn the_structural_evaluator_still_works_and_now_carries_its_waveform() {
    assert_eq!(hdl::METHOD, "structural-hdl/1");
    let cancel = AtomicBool::new(false);
    hdl::reference(&cancel).unwrap();

    let run = hdl::evaluate(
        "and y a b\ndff q y clk\n@0 clk 0\n@0 a 0\n@0 b 0\n@1 b 1\n@2 a 1\n@2 b 0\n@3 b 1\n@4 clk 1\n@5 b 0",
        &cancel,
    )
    .unwrap();
    // The old surface is untouched.
    assert!(run.part.terminals().contains(&"q".to_owned()));
    assert!(!run.changes.is_empty());
    // The waveform is the same transitions, by name.
    let y = run.waveform("y").unwrap();
    assert_eq!(
        y,
        [
            (0, Value::Scalar(Logic::Low)),
            (3, Value::Scalar(Logic::High)),
            (5, Value::Scalar(Logic::Low)),
        ]
        .as_slice()
    );
    assert_eq!(
        run.waveform("q").unwrap(),
        [(4, Value::Scalar(Logic::High))].as_slice()
    );
    assert_eq!(run.timing.span_ns, 5);
    assert_eq!(run.timing.microsteps, 1);
    assert_eq!(run.timing.changes, run.changes.len());
    assert_ne!(run.timing, Timing::default());

    // The waveform leaves and returns through VCD.
    let mut document = Vec::new();
    write_vcd(&run.trace, &mut document).unwrap();
    let read_back = read_vcd(&document, VcdLimits::default()).unwrap();
    assert_eq!(read_back.at("q", 4), Some(Value::Scalar(Logic::High)));

    // An unsupported construct is still refused with its line.
    assert_eq!(
        hdl::evaluate("always clk", &cancel).unwrap_err(),
        "Line 1: unsupported construct always"
    );
}

#[test]
fn logic_comparison() {
    use hdl::{capture,sv::{Design,pixels::{self,Vector}}};
    let compare = |text: &str| {
        let design = Design::parse(text, "correct_pixel").unwrap();
        pixels::compare(design, ["pixel", "bias", "result"], Vector::exhaustive(), 0).unwrap()
    };
    let good = compare(pixels::START);
    assert_eq!(good.vectors.len(), 65536);
    assert_eq!(good.failed, 0);
    assert!(good.first.is_none());
    let output = good.track("result").unwrap();
    for (i, pair) in good.vectors.iter().enumerate() {
        let sum = u16::from(pair.pixel) + u16::from(pair.bias);
        let value = u16::from_str_radix(output.sample(i).unwrap(), 2).unwrap();
        assert_eq!(value, sum.min(255));
    }
    let waveform = capture::write(&good, "correct_pixel").unwrap();
    let evidence = [Claim::Simulated { trace: "logic/camera/native.vcd".into() }];
    assert!(hardware_claim(&evidence).is_open());
    assert_eq!(readable_evidence(&evidence)["simulation"], ["logic/camera/native.vcd"]);
    let limits = VcdLimits { max_bytes: 16<<20, max_signals: 8, max_changes: 300_000 };
    let offline = capture::read(&waveform, limits).unwrap();
    assert_eq!(offline.at("correct_pixel.result", 511).unwrap().number(), Some(255));
    let shortened = pixels::START.replace("total[8] ? 8'hff : total[7:0]", "total[7:0]");
    let bad = compare(&shortened);
    let first = bad.first.as_ref().unwrap();
    assert_eq!((first.index, first.ns, first.pixel, first.bias), (511, 511, 1, 255));
    assert_eq!(first.expected, 255);
    assert_eq!(first.observed, "00000000");
    assert_eq!(shortened.lines().nth(first.line - 1).unwrap().trim(), "assign result = total[7:0];");
    assert!(bad.window("line=6 511").unwrap().contains("[0]"));
    let vcd = capture::read(&capture::write(&bad, "correct_pixel").unwrap(), limits).unwrap();
    assert_eq!(vcd.at("correct_pixel.total", 511).unwrap().number(), Some(256));
    assert_eq!(vcd.at("correct_pixel.result", 511).unwrap().number(), Some(0));
}

#[test]
fn independent_capture_keeps_scopes_unknown_bits_and_delta_order() {
    let bytes = b"$timescale 1 ps $end $scope module tb $end $scope module dut $end
        $var wire 8 ! y [7:0] $end $upscope $end $var reg 8 ! alias $end $upscope $end
        $enddefinitions $end #0 $dumpvars bx ! $end #999 b10xz ! #1000 b1 ! b10 !";
    let t = hdl::capture::read(bytes, VcdLimits::default()).unwrap();
    assert_eq!(t.tick_fs, 1000);
    assert_eq!(t.at("tb.dut.y", 0).unwrap().text(), "xxxxxxxx");
    assert_eq!(t.at_tick("tb.alias", 999).unwrap().text(), "000010xz");
    assert_eq!(t.at("tb.dut.y", 1).unwrap().number(), Some(2));
    let tiny = VcdLimits { max_changes: 7, ..VcdLimits::default() };
    assert!(hdl::capture::read(bytes, tiny).is_err());
}
