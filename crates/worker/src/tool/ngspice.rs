//! The reviewed `ngspice` invocation (Ailuros 13 Circuits), and the deck this crate generates.
//!
//! One capability: `ngspice.batch`, exactly `ngspice -b <deck>`.
//!
//! **Control commands are generated locally. An imported control section is never executed.**
//! That is the whole point of [`deck`] and [`refuses_imported_control`]. A `.cir` file a builder
//! received, or one a Record publishes as a worked example, carries its own `.control … .endc`
//! block; running it as written would run commands this crate never reviewed, including `shell`,
//! `source` and `write`. So:
//!
//! - [`refuses_imported_control`] is the gate. It answers *why* a deck may not be run as
//!   imported, and `None` only when the deck carries no control section at all.
//! - [`deck`] is the replacement. It takes the element and model cards and a list of typed
//!   [`Command`]s, and writes the title, the cards, a locally generated `.control` block and
//!   `.end`. Any `.control`, `.endc`, `.end`, `.include`, `.inc`, `.lib` or `.option` line in the
//!   supplied cards is dropped, and so is everything inside an imported control block: the only
//!   commands in the generated deck are the ones this file wrote.
//! - A [`Command::Print`] vector name that is not one bounded identifier is dropped. No caller
//!   string becomes a control command, in the deck for the same reason none reaches `argv`.
//! - The analyses a circuit study compares are typed commands too: a transient from rest
//!   ([`Command::TranFromRest`]), one small-signal frequency ([`Command::AcAt`]), a noise band
//!   ([`Command::Noise`]), a value of the last transient at one instant ([`Command::FindAt`]), a
//!   copy of one vector under a name of its own ([`Command::Let`], so each analysis's answer can
//!   be printed apart) and the solver's tolerances ([`Command::Accuracy`]). Each writes numbers it
//!   formats itself and names that pass [`vector_name`]; anything else writes nothing.
//!
//! **Its output is standard output, and it now arrives.** The Record's invocation writes the
//! `print` block to standard output; the confining shim captures that stream to a file in the
//! tool's own working directory, and the launcher reads it back bounded by
//! [`MAX_CAPTURE`](crate::launcher::MAX_CAPTURE). [`ngspice.batch`](BATCH) therefore declares
//! `print.txt` as a capture-backed output
//! ([`Adapter::from_stdout`](crate::tool::Adapter::from_stdout)): the text is written under that
//! name, [`read_print`] must parse it before anything is adopted, and the values travel as
//! diagnostics. **A capture past the cap is reported as truncated and never silently cut**, and a
//! truncated capture is refused as a report rather than parsed — half a `print` block would read
//! as a complete set of values with the rest missing.
//!
//! **No initialisation file is readable, by construction.** `ngspice`'s own share tree is
//! deliberately absent from [`Adapter::runtime`](crate::tool::Adapter::runtime): that is where
//! `spinit` lives, and granting it would run commands this crate never reviewed before the deck —
//! exactly what this adapter refuses. The tool therefore reads its loader, its libraries and the
//! deck, and nothing else.

use std::collections::BTreeMap;

use crate::limits::{Limits, Requirement};
use crate::tool::{Adapter, Arg, Redistribute, Rights, STDERR, STDOUT, supported};

/// `ngspice -b <deck>`.
pub const BATCH: Adapter = Adapter {
    id: "ngspice.batch",
    program: "ngspice",
    reviewed: &["44", "44.2", "45", "45.2"],
    arguments: &[Arg::Word("-b"), Arg::Input("deck")],
    inputs: &["deck"],
    needs: &[
        "no initialisation file: `spinit` and `.spiceinit` are deliberately not supplied, so no \
         command runs before the deck",
        "the device models the deck's cards name, as declared members of the same closure",
    ],
    // Its loader and libraries only. `/usr/share/ngspice` is left out on purpose: `spinit` lives
    // there, and this adapter exists to make sure no command runs before the deck.
    runtime: &[],
    stdout: STDOUT,
    stderr: STDERR,
    // The `print` block is the captured standard output, not a file the tool wrote.
    from_stdout: Some("print.txt"),
    unsupported: supported,
    outputs: &["print.txt"],
    max_output_bytes: 1024 * 1024,
    validate: validate_print,
    diagnose: diagnose_print,
    exit_code_violations: false,
    limits: Limits::LABORATORY,
    requirement: Requirement::Confined,
    rights: Rights {
        licence: "BSD-3-Clause with exceptions",
        redistribute: Redistribute::NotBundled,
        notes: "most ngspice code is under modified BSD terms, with exceptions that need their \
                own review; a SPICE model, an FMU and the software that produced it can each \
                carry different terms, so a model file's own licence metadata is a separate item",
    },
    note: "its `print` block is the captured standard output; a truncated capture is refused as a \
           result rather than parsed, and its share tree stays unreadable so no `spinit` runs",
};

/// The `print` block must be readable as values before anything is adopted: a run whose output
/// holds no printed value produced no result, whatever it exited with.
fn validate_print(name: &str, bytes: &[u8]) -> Result<(), String> {
    crate::tool::text(name, bytes)?;
    let body = std::str::from_utf8(bytes).map_err(|e| format!("{name} is not UTF-8: {e}"))?;
    read_print(body).map(|_| ())
}

/// One line per printed value, in name order.
fn diagnose_print(name: &str, bytes: &[u8]) -> Vec<String> {
    let Ok(body) = std::str::from_utf8(bytes) else {
        return vec![format!("{name} is not readable text")];
    };
    match read_print(body) {
        Ok(values) => values
            .iter()
            .map(|(vector, value)| format!("{vector} = {value:e}"))
            .collect(),
        Err(why) => vec![format!("the print block could not be read: {why}")],
    }
}

/// One control command this crate generates. There is no variant for arbitrary text.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// The operating point.
    Op,
    /// A transient run, in seconds.
    Tran { step_s: f64, stop_s: f64 },
    /// Print these vectors. A name that is not one bounded identifier is dropped.
    Print(Vec<String>),
    /// Leave, so batch mode does not wait.
    Quit,
    /// A transient run from the stated initial conditions (`uic`): no operating point first.
    TranFromRest { step_s: f64, stop_s: f64 },
    /// A small-signal analysis at one frequency, hertz.
    AcAt { hz: f64 },
    /// Output noise at `output` (a `v(node)` vector), referred to the independent source
    /// `source`, over `from_hz` to `to_hz` with `per_decade` points a decade (`linear`: that many
    /// points in all, evenly spaced).
    Noise {
        output: String,
        source: String,
        per_decade: u32,
        linear: bool,
        from_hz: f64,
        to_hz: f64,
    },
    /// `name` set to the value of `vector` at `at_s` seconds of the last transient.
    FindAt {
        name: String,
        vector: String,
        at_s: f64,
    },
    /// `name` set to a copy of `vector` in the current plot.
    Let { name: String, vector: String },
    /// The relative, voltage and current tolerances the solver converges to.
    Accuracy {
        reltol: f64,
        vntol: f64,
        abstol: f64,
    },
}

/// Whether `name` is a plain name a command may define: 1 to 32 letters and digits, starting
/// with a letter.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Whether every number is finite and above zero.
fn positive(numbers: &[f64]) -> bool {
    numbers.iter().all(|n| n.is_finite() && *n > 0.0)
}

impl Command {
    /// The line this command becomes, or `None` when nothing safe can be written for it.
    pub fn line(&self) -> Option<String> {
        match self {
            Command::Op => Some("op".into()),
            Command::Tran { step_s, stop_s } => {
                if !step_s.is_finite() || !stop_s.is_finite() || *step_s <= 0.0 || stop_s <= step_s
                {
                    return None;
                }
                Some(format!("tran {step_s:e} {stop_s:e}"))
            }
            Command::Print(vectors) => {
                let safe: Vec<&str> = vectors
                    .iter()
                    .map(String::as_str)
                    .filter(|name| vector_name(name))
                    .collect();
                if safe.is_empty() {
                    None
                } else {
                    Some(format!("print {}", safe.join(" ")))
                }
            }
            Command::Quit => Some("quit".into()),
            Command::TranFromRest { step_s, stop_s } => {
                if !positive(&[*step_s, *stop_s]) || stop_s <= step_s {
                    return None;
                }
                Some(format!("tran {step_s:e} {stop_s:e} uic"))
            }
            Command::AcAt { hz } => {
                positive(&[*hz]).then(|| format!("ac lin 1 {hz:e} {hz:e}"))
            }
            Command::Noise {
                output,
                source,
                per_decade,
                linear,
                from_hz,
                to_hz,
            } => {
                let node = output
                    .strip_prefix("v(")
                    .and_then(|rest| rest.strip_suffix(')'))?;
                if !plain_name(node)
                    || !plain_name(source)
                    || *per_decade == 0
                    || *per_decade > 1000
                    || !positive(&[*from_hz, *to_hz])
                    || to_hz <= from_hz
                {
                    return None;
                }
                let sweep = if *linear { "lin" } else { "dec" };
                Some(format!(
                    "noise v({node}) {source} {sweep} {per_decade} {from_hz:e} {to_hz:e}"
                ))
            }
            Command::FindAt { name, vector, at_s } => {
                if !plain_name(name) || !vector_name(vector) || !positive(&[*at_s]) {
                    return None;
                }
                Some(format!("meas tran {name} find {vector} at={at_s:e}"))
            }
            Command::Let { name, vector } => {
                (plain_name(name) && vector_name(vector)).then(|| format!("let {name} = {vector}"))
            }
            Command::Accuracy {
                reltol,
                vntol,
                abstol,
            } => positive(&[*reltol, *vntol, *abstol]).then(|| {
                format!("option reltol={reltol:e} vntol={vntol:e} abstol={abstol:e}")
            }),
        }
    }
}

/// Whether `name` is one bounded vector name: 1 to 64 characters of letters, digits and
/// `_ . # + - ( )`, nothing else. Everything a control command can be made to do goes through a
/// space, a semicolon or a newline, none of which can appear here.
pub fn vector_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.#+-()".contains(c))
}

/// The deck this crate runs: a fixed title, the supplied element and model cards with every
/// directive and imported control command stripped, then a locally generated control block.
///
/// `circuit` is the element and model cards **without** a title line; the title is written here,
/// because a SPICE deck's first line is its title and a borrowed one would be read as a card.
pub fn deck(circuit: &str, commands: &[Command]) -> String {
    let mut out = String::from("Lince generated deck\n");
    let mut inside_imported_control = false;
    for line in circuit.lines() {
        let trimmed = line.trim();
        let lowered = trimmed.to_ascii_lowercase();
        if lowered.starts_with(".control") {
            inside_imported_control = true;
            continue;
        }
        if lowered.starts_with(".endc") {
            inside_imported_control = false;
            continue;
        }
        if inside_imported_control {
            continue;
        }
        if lowered.starts_with(".end")
            || lowered.starts_with(".include")
            || lowered.starts_with(".inc ")
            || lowered.starts_with(".lib")
            || lowered.starts_with(".option")
        {
            continue;
        }
        out.push_str(trimmed);
        out.push('\n');
    }
    out.push_str(".control\n");
    for command in commands {
        if let Some(line) = command.line() {
            out.push_str(&line);
            out.push('\n');
        }
    }
    out.push_str(".endc\n.end\n");
    out
}

/// Why a deck a builder supplied may not be run as imported, or `None` when it carries no control
/// section and no inclusion of its own.
///
/// This is not a sanitiser: a deck that fails here is replaced by [`deck`], never patched. The
/// commands named below are the ones that reach outside the simulation.
pub fn refuses_imported_control(deck: &str) -> Option<String> {
    const REACHING_OUT: [&str; 10] = [
        "shell", "system", "source", "exec", "write", "edit", "cd", "unix", "rusage", "load",
    ];
    let mut reasons: Vec<String> = Vec::new();
    let mut inside = false;
    for (number, line) in deck.lines().enumerate() {
        let number = number + 1;
        let trimmed = line.trim();
        let lowered = trimmed.to_ascii_lowercase();
        if lowered.starts_with(".control") {
            inside = true;
            reasons.push(format!("line {number} opens a `.control` section"));
            continue;
        }
        if lowered.starts_with(".endc") {
            inside = false;
            continue;
        }
        if lowered.starts_with(".include") || lowered.starts_with(".inc ") {
            reasons.push(format!("line {number} includes another file"));
            continue;
        }
        if lowered.starts_with(".lib") {
            reasons.push(format!("line {number} opens a library"));
            continue;
        }
        if inside {
            let first = lowered.split_ascii_whitespace().next().unwrap_or_default();
            if REACHING_OUT.contains(&first) {
                reasons.push(format!(
                    "line {number} runs `{first}`, which reaches outside the simulation"
                ));
            }
        }
    }
    if reasons.is_empty() {
        return None;
    }
    Some(format!(
        "an imported deck's control section is never executed; generate the control commands \
         locally instead: {}",
        reasons.join("; ")
    ))
}

/// Reads an ngspice `print` block: one `name = value` per line, in whatever order the tool wrote
/// them. A line whose value is not one number is skipped, which is how the banner, the
/// temperature line and the rule lines fall away.
///
/// **Names are case-insensitive, as they are to ngspice.** ngspice prints every vector in lower
/// case whatever case the deck wrote, so each name is kept in lower case: look a vector up with
/// [`printed`], or lower-case it first. Two lines naming one vector in different cases are one
/// vector, and the later line wins, as a later `print` would.
pub fn read_print(stdout: &str) -> Result<BTreeMap<String, f64>, String> {
    if stdout.len() > 1 << 20 {
        return Err(format!("the output is {} bytes, past 1 MiB", stdout.len()));
    }
    let mut values = BTreeMap::new();
    for line in stdout.lines() {
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        let name = name.trim();
        let value = value.trim();
        if !vector_name(name) {
            continue;
        }
        let Ok(number) = value.parse::<f64>() else {
            continue;
        };
        if !number.is_finite() {
            return Err(format!("{name} is {value:?}, which is not a finite number"));
        }
        values.insert(name.to_ascii_lowercase(), number);
    }
    if values.is_empty() {
        return Err("the output holds no printed value".into());
    }
    Ok(values)
}

/// One vector of a block [`read_print`] read, by its name in any case: `v(N2_J1_2)` and
/// `v(n2_j1_2)` are the same vector.
pub fn printed(values: &BTreeMap<String, f64>, vector: &str) -> Option<f64> {
    values.get(&vector.to_ascii_lowercase()).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_invocation_is_exactly_what_the_record_gives() {
        assert_eq!(BATCH.program, "ngspice");
        assert_eq!(
            BATCH.arguments,
            &[Arg::Word("-b"), Arg::Input("deck")] as &[Arg]
        );
        // The `print` block is the result, and it is the captured standard output: the shim writes
        // it to a file, so it is a declared output with a reader of its own.
        assert_eq!(BATCH.outputs, ["print.txt"]);
        assert_eq!(BATCH.from_stdout, Some("print.txt"));
        assert!(validate_print("print.txt", b"v(sense) = 2.5\n").is_ok());
        assert!(validate_print("print.txt", b"No. of Data Rows : 1\n").is_err());
        // Its own share tree is never readable: `spinit` lives there.
        assert!(
            !crate::tool::declared_readable(&BATCH)
                .iter()
                .any(|path| path.contains("ngspice")),
            "granting its share tree would hand it an initialisation file"
        );
    }

    /// ngspice prints `v(n2_j1_2)` for a deck that wrote `v(N2_J1_2)`: either spelling finds it.
    #[test]
    fn printed_names_are_case_insensitive() {
        let values = read_print("V(N2_J1_2) = 2.5\ni(v4) = -2.5e-3\n").expect("two values");
        assert_eq!(values.keys().collect::<Vec<_>>(), ["i(v4)", "v(n2_j1_2)"]);
        assert_eq!(printed(&values, "v(n2_J1_2)"), Some(2.5));
        assert_eq!(printed(&values, "I(V4)"), Some(-2.5e-3));
        assert_eq!(printed(&values, "v(n3_j1_1)"), None);
    }

    #[test]
    fn a_generated_deck_carries_only_locally_written_commands() {
        let built = deck(
            "Vtest VIN 0 DC 5\nR1 VIN SENSE 1k\nR2 SENSE 0 1k\n",
            &[
                Command::Op,
                Command::Print(vec!["v(sense)".into(), "i(vtest)".into()]),
                Command::Quit,
            ],
        );
        assert!(built.starts_with("Lince generated deck\n"));
        assert!(built.contains("\nop\n") && built.contains("print v(sense) i(vtest)"));
        assert!(built.ends_with(".endc\n.end\n"));
        // The gate is about *imported* decks: it names this generated one too, which is right —
        // a deck that already carries a control section is never run as somebody else's.
        assert!(refuses_imported_control(&built).is_some());
        // A name that is not a bounded identifier never becomes a command.
        let hostile = deck("R1 1 0 1k\n", &[Command::Print(vec!["v(a); shell rm".into()])]);
        assert!(!hostile.contains("shell"));
    }

    /// The study analyses are written from their own numbers and checked names, and a name or
    /// a number that is not one writes nothing.
    #[test]
    fn the_study_analyses_are_typed_commands() {
        let line = |c: Command| c.line();
        assert_eq!(
            line(Command::TranFromRest {
                step_s: 1e-6,
                stop_s: 1e-3
            }),
            Some("tran 1e-6 1e-3 uic".to_owned())
        );
        assert_eq!(
            line(Command::AcAt { hz: 159.0 }),
            Some("ac lin 1 1.59e2 1.59e2".to_owned())
        );
        let noise = |output: &str, source: &str| Command::Noise {
            output: output.into(),
            source: source.into(),
            per_decade: 100,
            linear: false,
            from_hz: 10.0,
            to_hz: 1e5,
        };
        assert_eq!(
            line(noise("v(n3)", "v2")),
            Some("noise v(n3) v2 dec 100 1e1 1e5".to_owned())
        );
        assert_eq!(line(noise("v(n3) v2 dec", "v2")), None);
        assert_eq!(line(noise("v(n3)", "v2;shell")), None);
        assert_eq!(
            line(Command::FindAt {
                name: "t0".into(),
                vector: "v(n3)".into(),
                at_s: 1e-3
            }),
            Some("meas tran t0 find v(n3) at=1e-3".to_owned())
        );
        assert_eq!(
            line(Command::Let {
                name: "a0r".into(),
                vector: "real(v(n3))".into()
            }),
            Some("let a0r = real(v(n3))".to_owned())
        );
        assert_eq!(
            line(Command::Let {
                name: "a b".into(),
                vector: "v(n3)".into()
            }),
            None
        );
        assert_eq!(
            line(Command::Accuracy {
                reltol: 1e-6,
                vntol: 1e-9,
                abstol: 1e-12
            }),
            Some("option reltol=1e-6 vntol=1e-9 abstol=1e-12".to_owned())
        );
        assert_eq!(line(Command::AcAt { hz: f64::NAN }), None);
    }
}
