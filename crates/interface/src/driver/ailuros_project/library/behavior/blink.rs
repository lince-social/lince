//! `blink_circuit` (Blink, "Verify `blink_circuit`. With `τ = R1 C1`, each half-cycle lasts
//! `τ ln(2)`, about 500 ms. Check 20 successive edges, alternating off and on. Allow 1 ms per
//! half-cycle and 2 ms accumulated error after 20 edges. Compare to a separate analytic
//! calculation, then repeat at a different display rate.").
//!
//! The builder's route, from a blank project: the LED comes from the starting library (`Start
//! from example` → LED) and the inverting Schmitt trigger from New component → Behavior (family
//! `Schmitt trigger`, Model value `continuous`), each published into the project as `Publish
//! revision` writes it; the sheet is drawn with a synthetic ideal 5 V battery (KiCad's `V`
//! model), R1 = 72,134.752 Ω from Q to SENSE, C1 = 10 µF from SENSE to RET starting at 5/3 V
//! (`ic=`), R2 = 300 Ω from Q to the LED's anode and the LED to RET, each part linking its model
//! through `Ailuros Model` and `Ailuros Model Pins`. `Compile circuit` at RET, then `Run compiled
//! circuit` with no display frame, a 60 Hz frame and a 1 ms frame. No timer drives the run: every
//! edge is a crossing the solver located.

use lince_ailuros_project::session::{Edit, Expectation, SaveOutcome, Seed, Session};
use lince_ecad::kicad::SHEET_VERSION;
use lince_ecad::kicad::sheet::SheetFile;
use lince_mixed_signal::behavior;
use lince_mixed_signal::trigger::{Cause, Edge, Level};
use lince_network_solver::Crossing;

use super::starting::{Started, start};
use super::{Authored, Family, author};
use crate::driver::experiment::checked::Checked;
use crate::driver::experiment::compiled::{
    Compiled, LIMITS_PATH, Limit, RATING_CAVEAT, Ran, Reading, compile, keep_limits, kept_limits,
};
use crate::driver::experiment::selected::{Sheet, part_value_edit, typed_part_value};
use crate::driver::experiment::study::{operating_point, temperature};

const R1_OHMS: f64 = 72_134.752;
const C1_FARADS: f64 = 10e-6;
const RAIL: f64 = 5.;
const UPPER: f64 = 10. / 3.;
const LOWER: f64 = 5. / 3.;
/// Through the twentieth edge (about 10 s) and short of the twenty-first (about 10.5 s).
const SPAN_NS: u64 = 10_250_000_000;

fn close(found: f64, expected: f64, tolerance: f64, what: &str) {
    assert!(
        (found - expected).abs() <= tolerance,
        "{what}: {found} is not within {tolerance} of {expected}"
    );
}

/// Publish a model as `Publish revision` does: the bytes at the model's own path.
fn publish(session: &mut Session, model: &Authored) {
    let edit = Edit::Source {
        path: model.file.clone(),
        bytes: model.bytes.clone(),
    };
    let preview = session.preview(&edit).expect("the model previews");
    session.apply(preview).expect("the model is published");
}

/// `Ailuros Model` as the component links a published model: `<file>#<revision>`.
fn link(model: &Authored) -> String {
    format!("{}#{}", model.file, model.definition.revision)
}

/// The digest a part linking `model` pins: the SHA-256 of the model file's bytes.
fn digest(model: &Authored) -> String {
    lince_ailuros_project::session::sha256_hex(&model.bytes)
}

fn uuid(n: u32) -> String {
    format!("00000000-0000-4000-8000-{n:012x}")
}

/// A library symbol whose pins sit at `pins` = (number, x, y, angle) from its anchor.
fn library(lib_id: &str, pins: &[(&str, &str, &str, u32)]) -> String {
    let bare = lib_id.rsplit(':').next().unwrap_or(lib_id);
    let mut drawn = String::new();
    for (number, x, y, angle) in pins {
        drawn.push_str(&format!(
            "        (pin passive line (at {x} {y} {angle}) (length 1.27) (name \"~\") (number \
             \"{number}\"))\n"
        ));
    }
    format!(
        "    (symbol \"{lib_id}\" (pin_names (hide yes)) (in_bom yes) (on_board yes)\n      \
         (property \"Reference\" \"X\" (at 2 0 0))\n      (symbol \"{bare}_1_1\"\n{drawn}      \
         ))\n"
    )
}

/// Pin 1 above the anchor, pin 2 below it.
const TWO: [(&str, &str, &str, u32); 2] = [("1", "0", "3.81", 270), ("2", "0", "-3.81", 90)];
/// VCC above, RET below, SENSE left, Q right.
const FOUR: [(&str, &str, &str, u32); 4] = [
    ("1", "0", "7.62", 270),
    ("2", "0", "-7.62", 90),
    ("3", "-7.62", "0", 0),
    ("4", "7.62", "0", 180),
];

/// One placed part at (`x`, 50) with its fields, and a label naming the net at each pin: `nets`
/// holds each net with the pin's place on the sheet.
fn place(
    n: u32,
    (lib_id, reference, value): (&str, &str, &str),
    x: u32,
    nets: &[(&str, String, String)],
    fields: &[(&str, String)],
) -> String {
    let symbol = 0x100 + 0x10 * n;
    let mut text = format!(
        "  (symbol (lib_id \"{lib_id}\") (at {x} 50 0) (unit 1)\n    (uuid \"{}\")\n    \
         (property \"Reference\" \"{reference}\" (at {x} 45 0))\n    (property \"Value\" \
         \"{value}\" (at {x} 55 0))\n",
        uuid(symbol)
    );
    for (key, value) in fields {
        text.push_str(&format!("    (property \"{key}\" \"{value}\" (at {x} 60 0))\n"));
    }
    text.push_str("  )\n");
    for (k, (net, lx, ly)) in nets.iter().enumerate() {
        text.push_str(&format!(
            "  (label \"{net}\" (shape passive) (at {lx} {ly} 0) (uuid \"{}\"))\n",
            uuid(symbol * 10 + 1 + k as u32)
        ));
    }
    text
}

/// A two-pin part: `top` on pin 1, `bottom` on pin 2.
fn two(
    n: u32,
    part: (&str, &str, &str),
    (top, bottom): (&str, &str),
    fields: &[(&str, String)],
) -> String {
    let x = 20 + 20 * n;
    place(
        n,
        part,
        x,
        &[
            (top, x.to_string(), "46.19".to_owned()),
            (bottom, x.to_string(), "53.81".to_owned()),
        ],
        fields,
    )
}

/// The lamp drawn on a blank project, its LED and trigger published as the editor publishes
/// them.
pub(crate) fn lamp() -> Session {
    let (mut session, _) = Session::new_project("Blink", Seed::Sheet).expect("a blank project");
    let Ok(Started::Part {
        model: Some(led), ..
    }) = start("LED")
    else {
        panic!("the starting library has the LED");
    };
    let trigger = author(Family::Trigger, "continuous", behavior::EVALUATORS[0])
        .expect("a continuous Schmitt trigger is authored");
    publish(&mut session, &led);
    publish(&mut session, &trigger);

    let root = Sheet::of(&session).expect("the blank sheet").path;
    let identity = SheetFile::parse(&root, session.bytes_of(&root).expect("the root"))
        .expect("the root reads")
        .uuid()
        .to_owned();
    let libraries: String = ["Lince:VDC", "Lince:R", "Lince:C", "Lince:LED"]
        .iter()
        .map(|l| library(l, &TWO))
        .chain(std::iter::once(library("Lince:Schmitt", &FOUR)))
        .collect();
    let u1 = 200_u32;
    let body = [
        two(
            0,
            ("Lince:VDC", "V1", "5V"),
            ("VCC", "RET"),
            &[
                ("Sim.Device", "V".to_owned()),
                ("Sim.Params", "dc=5".to_owned()),
                ("Sim.Pins", "1=+ 2=-".to_owned()),
            ],
        ),
        two(1, ("Lince:R", "R1", "72134.752"), ("Q", "SENSE"), &[]),
        two(
            2,
            ("Lince:C", "C1", "10u"),
            ("SENSE", "RET"),
            &[
                ("Sim.Device", "C".to_owned()),
                ("Sim.Params", format!("c=10u ic={}", 5. / 3.)),
            ],
        ),
        two(3, ("Lince:R", "R2", "300"), ("Q", "ANODE"), &[]),
        two(
            4,
            ("Lince:LED", "D1", "LED"),
            ("ANODE", "RET"),
            &[
                ("Ailuros Model", link(&led)),
                ("Ailuros Model Pins", "1=A,2=K".to_owned()),
                ("Ailuros Model Digest", digest(&led)),
            ],
        ),
        place(
            5,
            ("Lince:Schmitt", "U1", "Schmitt"),
            u1,
            &[
                ("VCC", u1.to_string(), "42.38".to_owned()),
                ("RET", u1.to_string(), "57.62".to_owned()),
                ("SENSE", format!("{}.38", u1 - 8), "50".to_owned()),
                ("Q", format!("{}.62", u1 + 7), "50".to_owned()),
            ],
            &[
                ("Ailuros Model", link(&trigger)),
                ("Ailuros Model Pins", "1=VCC,2=RET,3=SENSE,4=Q".to_owned()),
                ("Ailuros Model Digest", digest(&trigger)),
            ],
        ),
    ]
    .concat();
    let text = format!(
        "(kicad_sch (version {SHEET_VERSION}) (generator \"lince\")\n  (uuid \"{identity}\") \
         (paper \"A4\")\n  (lib_symbols\n{libraries}  )\n{body}  (sheet_instances\n    (path \
         \"/\" (page \"1\"))\n  ))\n"
    );
    let edit = Edit::Source {
        path: root,
        bytes: text.into_bytes(),
    };
    let preview = session.preview(&edit).expect("the sheet previews");
    session.apply(preview).expect("the sheet applies");
    session
}

/// The lamp drawn and compiled at RET, at 27 °C: `Compile circuit`.
fn compiled_lamp() -> (Sheet, Compiled) {
    compiled_of(&lamp())
}

/// `session`'s design compiled at RET, at 27 °C.
fn compiled_of(session: &Session) -> (Sheet, Compiled) {
    let sheet = Sheet::of(session).expect("the drawn lamp reads");
    let ret = sheet.resolve("RET").expect("RET");
    let compiled = compile(&sheet, &ret, temperature("27 °C").expect("a temperature"))
        .expect("Compile circuit");
    assert!(compiled.unsolved.is_empty(), "{}", compiled.findings_line());
    (sheet, compiled)
}

/// A part's reading at the end of `ran`.
fn reading(ran: &Ran, part: &str) -> Reading {
    ran.part(part)
        .cloned()
        .unwrap_or_else(|| panic!("{part} is read: {:?}", ran.parts))
}

/// What the run says the battery V1 delivers and the trigger U1 draws, amperes.
fn supply(ran: &Ran) -> (f64, f64) {
    let delivered = ran
        .sources
        .iter()
        .find(|(p, _)| p == "V1")
        .map(|(_, a)| *a)
        .expect("V1 delivers");
    let drawn = ran
        .drawn
        .iter()
        .find(|(p, _)| p == "U1")
        .map(|(_, a)| *a)
        .expect("U1 draws");
    (delivered, drawn)
}

/// The separate analytic calculation: from `v0` with Q high C1 charges towards 5 V through R1,
/// `v = 5 − (5 − v0) e^(−t/τ)`, and reaches 10/3 V after `τ ln((5 − v0) / (5 − 10/3))`; with Q low
/// it discharges towards 0 V, `v = v0 e^(−t/τ)`, and reaches 5/3 V after `τ ln(v0 / (5/3))`. Each
/// edge instant in seconds and Q after it, for `count` edges from 5/3 V with Q high.
fn analytic(count: usize) -> Vec<(f64, Level)> {
    analytic_with(R1_OHMS, count)
}

/// [`analytic`] with R1 of `r1_ohms`.
fn analytic_with(r1_ohms: f64, count: usize) -> Vec<(f64, Level)> {
    let tau = r1_ohms * C1_FARADS;
    let (mut t, mut v, mut high) = (0., LOWER, true);
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let (dt, next) = if high {
            (tau * ((RAIL - v) / (RAIL - UPPER)).ln(), UPPER)
        } else {
            (tau * (v / LOWER).ln(), LOWER)
        };
        t += dt;
        v = next;
        high = !high;
        out.push((t, if high { Level::High } else { Level::Low }));
    }
    out
}

/// Twenty edges of U1, each a located crossing at its own threshold, alternating off (Q low)
/// and on (Q high); each half-cycle within 1 ms of the analytic one and each instant within 2 ms
/// of the analytic instant.
fn check_edges(edges: &[(String, Edge)], expected: &[(f64, Level)], what: &str) {
    assert_eq!(edges.len(), 20, "{what}: twenty edges in {SPAN_NS} ns, {edges:?}");
    let (mut previous, mut previous_expected) = (0., 0.);
    for (index, ((part, edge), (at, level))) in edges.iter().zip(expected).enumerate() {
        let n = index + 1;
        assert_eq!(part, "U1", "{what}: edge {n} is the trigger's");
        assert_eq!(edge.cause, Cause::Crossing, "{what}: edge {n} is a located crossing");
        assert_eq!(edge.output, Some(*level), "{what}: edge {n} alternates off and on");
        let threshold = if *level == Level::Low { UPPER } else { LOWER };
        close(edge.sense_volts, threshold, 1e-3, &format!("{what}: edge {n}'s threshold"));
        let seconds = edge.at_ns as f64 * 1e-9;
        close(
            seconds - previous,
            at - previous_expected,
            1e-3,
            &format!("{what}: half-cycle {n}"),
        );
        close(seconds, *at, 2e-3, &format!("{what}: edge {n} accumulated"));
        (previous, previous_expected) = (seconds, *at);
    }
}

#[test]
fn blink_circuit() {
    // The analytic half-cycle is τ ln 2, about 500 ms, and every one of the twenty is the same.
    let expected = analytic(20);
    let half = R1_OHMS * C1_FARADS * std::f64::consts::LN_2;
    close(half, 0.5, 1e-3, "τ ln 2");
    close(expected[19].0, 20. * half, 1e-9, "twenty analytic half-cycles");

    let session = lamp();
    let sheet = Sheet::of(&session).expect("the drawn lamp reads");
    let ret = sheet.resolve("RET").expect("RET");
    let at = |net: &str| sheet.resolve(net).unwrap_or_else(|e| panic!("{net}: {e}"));
    let mut compiled = compile(&sheet, &ret, temperature("27 °C").expect("a temperature"))
        .expect("Compile circuit");
    assert!(
        compiled.unsolved.is_empty() && compiled.missing.is_empty(),
        "{}",
        compiled.findings_line()
    );
    assert!(compiled.groups_line().contains("U1"), "{}", compiled.groups_line());
    // Drawn initial state: C1 at 5/3 V, Q high at the battery's 5 V, the LED lit at 2 V.
    close(compiled.volts(&at("SENSE")).unwrap(), LOWER, 1e-9, "C1 at the start");
    close(compiled.volts(&at("Q")).unwrap(), RAIL, 1e-9, "Q high at the start");
    close(compiled.volts(&at("ANODE")).unwrap(), 2., 1e-3, "the lit LED at the start");

    // One run, read once at its end.
    let reference = compiled.run(&sheet, SPAN_NS, None).expect("the run");
    check_edges(&reference.edges, &expected, "read once");
    assert_eq!((reference.frame_ns, reference.frames), (None, 1));
    // After twenty edges Q is high again and the LED carries (5 − 2) V / 300 Ω, lit.
    close(compiled.volts(&at("Q")).unwrap(), RAIL, 1e-9, "Q after twenty edges");
    let lit_amps = (RAIL - compiled.volts(&at("ANODE")).unwrap()) / 300.;
    close(lit_amps, 0.010, 1e-5, "the LED after twenty edges");
    assert!(lince_mixed_signal::trigger::lit(lit_amps));
    // The battery delivers the LED's current and R1's, once; the trigger is not a source.
    assert_eq!(
        reference.sources.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(),
        ["V1"]
    );

    // A different display rate: 60 Hz and 1 kHz frames end requests, never solver steps, so the
    // edges are the same instants and the same levels.
    for frame_ns in [16_666_667_u64, 1_000_000] {
        let framed = compiled
            .run_framed(&sheet, SPAN_NS, None, Some(frame_ns))
            .expect("the framed run");
        check_edges(&framed.edges, &expected, &format!("{frame_ns} ns frames"));
        assert_eq!(framed.frames, SPAN_NS.div_ceil(frame_ns), "read at every frame");
        let instants = |edges: &[(String, Edge)]| -> Vec<(u64, Option<Level>)> {
            edges.iter().map(|(_, e)| (e.at_ns, e.output)).collect()
        };
        assert_eq!(
            instants(&framed.edges),
            instants(&reference.edges),
            "{frame_ns} ns frames moved an edge"
        );
    }

    // Halfway through the first low interval the LED is dark: Q at RET, nothing through R2.
    let low = compiled
        .run_framed(&sheet, 750_000_000, Some((&at("SENSE"), Some(UPPER))), None)
        .expect("the run to 750 ms");
    assert_eq!(low.edges.len(), 1);
    close(compiled.volts(&at("Q")).unwrap(), 0., 1e-9, "Q low");
    close(compiled.volts(&at("ANODE")).unwrap(), 0., 1e-6, "the dark LED");
    // The watched crossing of SENSE through 10/3 V is the first edge's instant.
    assert_eq!(
        low.crossing,
        Some((UPPER, Some((reference.edges[0].1.at_ns, Crossing::Rising))))
    );

    // Whatever solves one fixed revision refuses the trigger by name rather than hold Q stuck.
    let fixed = Checked::of(&sheet, &ret).expect("it checks");
    assert!(
        fixed
            .unsupported
            .iter()
            .any(|u| u.part == "U1" && u.kind.contains("switches at each crossing")),
        "{:?}",
        fixed.unsupported
    );
    match operating_point(&compiled, &sheet) {
        Err(why) => assert!(why.contains("U1"), "{why}"),
        Ok(_) => panic!("an operating point of a switching trigger is refused"),
    }
}

/// Blink, "While high, expect about 2 V across the LED, 10 mA through it and 30 mW in R2. While
/// low expect zero LED current. Use 1 mV, 1 µA and 0.1 mW absolute tolerances. Include R1's
/// current when inspecting the supply. This model omits driver losses and battery aging."
///
/// `Run compiled circuit` to 250 ms (a quarter period in, Q high) and to 750 ms (halfway through
/// the first low interval). By hand:
///
/// - High: the LED stands where 5 V − 300 Ω × I meets its own `Is (exp(V / 0.1 V) − 1)`, which
///   the model fixes at 10 mA for 2 V, so 2 V and 10 mA; R2 takes 3 V × 10 mA = 30 mW. C1 has
///   charged to 5 − (10/3) e^(−0.25 s/τ) ≈ 2.642977 V (Blink's own table), so R1 carries
///   (5 − v)/R1 from Q into SENSE, and the battery delivers R1's current and the LED's, once.
/// - Low: Q at RET, nothing through R2 and the LED, nothing from the battery; C1 has fallen to
///   (10/3) e^(−(0.75 s − τ ln 2)/τ) ≈ 2.357023 V and R1 carries v/R1 back into Q.
#[test]
fn blink_high_and_low_readings() {
    let tau = R1_OHMS * C1_FARADS;
    let half = tau * std::f64::consts::LN_2;
    let (sheet, mut compiled) = compiled_lamp();

    let high = compiled.run(&sheet, 250_000_000, None).expect("the run to 250 ms");
    assert!(high.edges.is_empty(), "no edge before 500 ms: {:?}", high.edges);
    let led = reading(&high, "D1");
    close(led.volts, 2., 1e-3, "the LED while high");
    close(led.amps, 0.010, 1e-6, "the LED's current while high");
    assert!(lince_mixed_signal::trigger::lit(led.amps), "lit above 5 mA");
    close(reading(&high, "R2").watts, 0.030, 1e-4, "R2 while high");
    let v = RAIL - (RAIL - LOWER) * (-0.25 / tau).exp();
    close(v, 2.642977, 1e-6, "C1 at 250 ms by hand");
    close(reading(&high, "C1").volts, v, 1e-3, "C1 at 250 ms");
    let r1 = (RAIL - v) / R1_OHMS;
    close(reading(&high, "R1").amps, r1, 1e-6, "R1 from Q into SENSE");
    let (delivered, drawn) = supply(&high);
    close(delivered, 0.010 + r1, 1e-6, "the battery delivers the LED's and R1's current");
    close(drawn, delivered, 1e-9, "the trigger's draw is the battery's current, counted once");
    let (_, left_out) = high
        .assumed
        .iter()
        .find(|(p, _)| p == "U1")
        .expect("U1's model says what it leaves out");
    assert!(
        left_out.contains("driver losses unmodeled") && left_out.contains("aging unmodeled"),
        "{left_out}"
    );
    let lines = high.lines().join(" · ");
    assert!(lines.contains("drawn by U1") && lines.contains("leaves out"), "{lines}");

    let low = compiled.run(&sheet, 750_000_000, None).expect("the run to 750 ms");
    assert_eq!(low.edges.len(), 1, "the first edge turned Q low");
    let led = reading(&low, "D1");
    close(led.amps, 0., 1e-6, "the LED's current while low");
    assert!(!lince_mixed_signal::trigger::lit(led.amps), "dark");
    close(reading(&low, "R2").watts, 0., 1e-4, "R2 while low");
    let v = UPPER * (-(0.75 - half) / tau).exp();
    close(v, 2.357023, 1e-6, "C1 at 750 ms by hand");
    close(reading(&low, "C1").volts, v, 1e-3, "C1 at 750 ms");
    close(reading(&low, "R1").amps, -v / R1_OHMS, 1e-6, "R1 from SENSE back into Q");
    let (delivered, drawn) = supply(&low);
    close(delivered, 0., 1e-6, "the battery while low");
    close(drawn, 0., 1e-9, "the trigger draws nothing while low");
}

/// Blink, "Apply a synthetic continuous limit of 25 mW for 10 ms to R2. Require a breach at 10
/// ms. Change only the test rating to 50 mW and repeat from reset. Keep both results. A rating
/// check alone cannot predict the temperature or failure of a real LED."
///
/// `Run compiled circuit` with `Limit part` R2, `Limit watts` 25 mW and `Limit for` 10 ms, then
/// again with 50 mW; each run starts from the drawn initial state and is kept with the project.
/// By hand: Q is high from the drawn initial state, so R2 takes (5 − 2) V × 10 mA = 30 mW from
/// t = 0 until the first edge at τ ln 2 ≈ 500 ms (`blink_high_and_low_readings`). Above 25 mW
/// without a break from 0, the breach is at 0 + 10 ms; 30 mW never exceeds 50 mW, so no breach.
/// A 600 ms limit, longer than a high interval, places the locator: above from 0 back within at
/// the first edge, τ ln 2, and above again from the second, 2 τ ln 2, without a breach.
#[test]
fn blink_power_limit() {
    const SPAN_NS: u64 = 1_250_000_000;
    let half = R1_OHMS * C1_FARADS * std::f64::consts::LN_2;
    let mut session = lamp();
    let (sheet, mut compiled) = compiled_of(&session);
    let limit = |part: &str, watts: f64, for_ns: u64| Limit {
        part: part.to_owned(),
        watts,
        for_ns,
    };

    // 25 mW for 10 ms: a breach at 10 ms.
    let first = compiled
        .run_limited(&sheet, SPAN_NS, None, None, &[limit("R2", 0.025, 10_000_000)])
        .expect("the run with a 25 mW limit");
    assert_eq!(first.limits.len(), 1);
    let check = &first.limits[0];
    let breach = check.breach.as_ref().expect("25 mW for 10 ms is breached");
    assert_eq!(breach.started_ns, 0, "above from the drawn initial state");
    close(breach.breached_ns as f64, 10e6, 1e3, "the breach at 10 ms");
    close(breach.peak_watts, 0.030, 1e-4, "30 mW in R2 while above");
    assert_eq!(check.watched_to_ns, breach.breached_ns);
    let lines = first.lines().join(" · ");
    assert!(
        lines.contains("breach at 10.000 ms") && lines.contains(RATING_CAVEAT),
        "{lines}"
    );
    // A limit changes nothing the solver solves: the same edges as the run without one.
    let plain = compiled.run(&sheet, SPAN_NS, None).expect("the run without a limit");
    let instants = |ran: &Ran| -> Vec<(u64, Option<Level>)> {
        ran.edges.iter().map(|(_, e)| (e.at_ns, e.output)).collect()
    };
    assert_eq!(plain.edges.len(), 2, "two edges in 1.25 s: {:?}", plain.edges);
    assert_eq!(instants(&first), instants(&plain));
    assert_eq!(keep_limits(&mut session, &sheet, &compiled, &first), Ok(1));

    // Only the rating changed, to 50 mW, from reset: no breach.
    let second = compiled
        .run_limited(&sheet, SPAN_NS, None, None, &[limit("R2", 0.050, 10_000_000)])
        .expect("the run with a 50 mW limit");
    let check = &second.limits[0];
    assert_eq!(check.breach, None, "30 mW never exceeds 50 mW");
    assert!(check.excursions.is_empty(), "{:?}", check.excursions);
    close(check.peak_watts, 0.030, 1e-4, "the largest power in R2");
    assert_eq!(check.watched_to_ns, SPAN_NS);
    assert!(check.line().contains("no breach") && check.line().contains(RATING_CAVEAT));
    assert_eq!(instants(&second), instants(&plain), "repeated from reset");
    assert_eq!(keep_limits(&mut session, &sheet, &compiled, &second), Ok(2));

    // The locator: back within at the first edge, above again from the second, no breach.
    let located = compiled
        .run_limited(&sheet, SPAN_NS, None, None, &[limit("R2", 0.025, 600_000_000)])
        .expect("the run with a 600 ms limit");
    let check = &located.limits[0];
    assert_eq!(check.breach, None, "no high interval lasts 600 ms");
    assert_eq!(check.excursions.len(), 1, "{:?}", check.excursions);
    let (from, to) = check.excursions[0];
    assert_eq!(from, 0);
    close(to as f64 * 1e-9, half, 1e-3, "back within at τ ln 2");
    close(to as f64, plain.edges[0].1.at_ns as f64, 1e3, "back within at the first edge");

    // Refused by name: a part the design does not have, a limit that is no power.
    match compiled.run_limited(&sheet, SPAN_NS, None, None, &[limit("R9", 0.025, 1)]) {
        Err(why) => assert!(why.contains("R9"), "{why}"),
        Ok(_) => panic!("a limit on R9 is refused"),
    }
    match compiled.run_limited(&sheet, SPAN_NS, None, None, &[limit("R2", 0., 1)]) {
        Err(why) => assert!(why.contains("positive"), "{why}"),
        Ok(_) => panic!("a 0 W limit is refused"),
    }

    // Saved, closed and reopened: both results, differing only in the rating.
    let scratch = tempfile::tempdir().expect("a scratch directory");
    let to = scratch.path().join("Blink.ailuros");
    let outcome = session
        .save_revision(&to, Expectation::absent())
        .expect("the save runs");
    assert!(outcome.receipt().is_some(), "{outcome:?}");
    assert!(!matches!(outcome, SaveOutcome::Conflicted(_)), "{outcome:?}");
    let mut archive =
        lince_ailuros_package::read::Archive::open_path(&to).expect("the archive opens");
    let (reopened, _) = Session::open(&mut archive, lince_ailuros_package::Limits::DEFAULT)
        .expect("the saved lamp opens");
    let kept = kept_limits(&reopened).expect("the kept checks read");
    assert_eq!(kept.len(), 2, "{kept:?}");
    // Still derived from the sheets after the reopen, never taken for a source.
    let staged = &reopened.sources()[LIMITS_PATH];
    assert_eq!(staged.role, lince_ailuros_package::Role::Derived);
    assert!(staged.inputs.contains(&sheet.path), "{:?}", staged.inputs);
    assert_eq!(
        reopened.registry().role_of(LIMITS_PATH),
        lince_ailuros_package::Role::Derived
    );
    let digest = Sheet::of(&reopened).expect("the reopened lamp reads").digest;
    for (k, ran) in kept.iter().zip([&first, &second]) {
        assert_eq!((k.digest.as_str(), k.span_ns), (digest.as_str(), SPAN_NS));
        assert_eq!(k.caveat, RATING_CAVEAT);
        assert_eq!(k.check.breach.is_some(), ran.limits[0].breach.is_some());
        assert_eq!(k.check.watched_to_ns, ran.limits[0].watched_to_ns);
        assert!(k.line().contains(RATING_CAVEAT));
    }
    assert_eq!(
        kept[0].check.breach.as_ref().map(|b| (b.started_ns, b.breached_ns)),
        Some((0, breach.breached_ns))
    );
    let (a, b) = (&kept[0].check.limit, &kept[1].check.limit);
    assert_eq!((a.part.as_str(), a.for_ns), (b.part.as_str(), b.for_ns), "only the rating");
    close(a.watts, 0.025, 1e-12, "the first rating");
    close(b.watts, 0.050, 1e-12, "the second rating");
}

/// R1's value as the builder changes it: `Part` R1, `Part value` typed with its unit, `Change
/// part value` (shown, then committed), the written `Value` read back as the typed quantity.
fn set_r1(session: &mut Session, typed: &str, ohms: f64) {
    let (quantity, unit, written) =
        typed_part_value(session, "R1", typed).unwrap_or_else(|e| panic!("{typed}: {e}"));
    assert_eq!(unit, "Ω");
    close(quantity, ohms, 1e-6, "the typed R1");
    let edit = part_value_edit(session, "R1", &written).expect("R1's value edit");
    let preview = session.preview(&edit).expect("the value previews");
    session.apply(preview).expect("the value is written");
    let root = Sheet::of(session).expect("the changed lamp reads").path;
    let drawn = SheetFile::parse(&root, session.bytes_of(&root).expect("the root"))
        .expect("the root reads");
    let value = &drawn.symbol_by_reference("R1").expect("R1 is drawn").value;
    assert_eq!(value, &written, "the sheet states what was shown");
    let read = crate::driver::experiment::circuit::value(value).expect("the experiment reads it");
    close(read, ohms, 1e-6, "R1 as the sheet states it");
}

/// Blink, "Double R1. Recompute the expected period of 2 s and repeat the edge checks. A
/// hard-coded animation would still blink at the old rate. Restore R1 before the remaining
/// tests."
///
/// The builder changes R1 on the sheet (`Part` R1, `Part value` 144269.504 Ω, `Change part
/// value` twice), presses `Compile circuit` and `Run compiled circuit` again. By hand: τ doubles
/// to 2 × 72,134.752 Ω × 10 µF ≈ 1.442695 s, so each half-cycle is τ ln 2 ≈ 1 s and the period 2
/// s; twenty edges take about 20 s. The design compiled before the change refuses to run, so no
/// earlier compilation (or anything else fixed in advance) can keep blinking at 500 ms. R1 is
/// then restored and the original twenty edges come back.
#[test]
fn blink_doubled_r1() {
    const DOUBLED_SPAN_NS: u64 = 20_500_000_000;
    let doubled = 2. * R1_OHMS;
    let mut session = lamp();
    let (sheet, mut compiled) = compiled_of(&session);
    let before = compiled.run(&sheet, SPAN_NS, None).expect("the run at R1");
    check_edges(&before.edges, &analytic(20), "R1 as drawn");

    // Double R1 through the sheet.
    set_r1(&mut session, "144269.504 Ω", doubled);
    let changed = Sheet::of(&session).expect("the changed lamp reads");
    assert_ne!(changed.digest, sheet.digest, "the design changed");
    match compiled.run(&changed, SPAN_NS, None) {
        Err(why) => assert!(why.contains("Compile circuit again"), "{why}"),
        Ok(_) => panic!("the design compiled at the old R1 does not run the changed one"),
    }

    // The expected period recomputed from the doubled τ: 2 s, every half-cycle 1 s.
    let expected = analytic_with(doubled, 20);
    let half = doubled * C1_FARADS * std::f64::consts::LN_2;
    close(2. * half, 2., 2e-3, "the period at 2 × R1");
    close(expected[19].0, 20. * half, 1e-9, "twenty analytic half-cycles at 2 × R1");
    let (changed, mut recompiled) = compiled_of(&session);
    let slower = recompiled
        .run(&changed, DOUBLED_SPAN_NS, None)
        .expect("the run at 2 × R1");
    check_edges(&slower.edges, &expected, "2 × R1");
    // Not the old rate: the first edge is a whole second in, where the old one was at 500 ms.
    let first = slower.edges[0].1.at_ns as f64 * 1e-9;
    let old = before.edges[0].1.at_ns as f64 * 1e-9;
    assert!(first - old > 0.4, "first edge at {first} s, at the old R1 {old} s");
    for frame_ns in [16_666_667_u64, 1_000_000] {
        let framed = recompiled
            .run_framed(&changed, DOUBLED_SPAN_NS, None, Some(frame_ns))
            .expect("the framed run at 2 × R1");
        check_edges(&framed.edges, &expected, &format!("2 × R1, {frame_ns} ns frames"));
    }

    // Restore R1 before the remaining tests: the drawn rate again.
    set_r1(&mut session, "72134.752 Ω", R1_OHMS);
    let (restored, mut again) = compiled_of(&session);
    let back = again.run(&restored, SPAN_NS, None).expect("the run at R1 again");
    check_edges(&back.edges, &analytic(20), "R1 restored");
}

#[test]
fn the_room_binds_the_five_nodes_and_the_source_revision() {
    use crate::driver::ailuros_project::lamps::sheet::Source;
    use lince_ailuros_project::bench::Which;
    let mut session = lamp();
    let source = Source::read(&session, "RET", Which::AsDrawn).unwrap();
    assert_eq!(source.components, ["V1", "R1", "C1", "R2", "D1", "U1"].map(String::from));
    assert!(Source::read(&session, "Q", Which::AsDrawn).is_err());
    let before = source.circuit.half_ns();
    set_r1(&mut session, "144269.504 Ω", 2. * R1_OHMS);
    let changed = Source::read(&session, "V1.2", Which::AsDrawn).unwrap();
    assert_ne!(changed.digest, source.digest);
    close(changed.circuit.half_ns(), 2. * before, 1., "the sheet controls timing");
}

