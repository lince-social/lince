use std::collections::BTreeMap;

use crate::limits::{Limits, Requirement};
use crate::tool::{Adapter, Arg, Redistribute, Rights, STDERR, STDOUT, supported};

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
    runtime: &[],
    stdout: STDOUT,
    stderr: STDERR,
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

fn validate_print(name: &str, bytes: &[u8]) -> Result<(), String> {
    crate::tool::text(name, bytes)?;
    let body = std::str::from_utf8(bytes).map_err(|e| format!("{name} is not UTF-8: {e}"))?;
    read_print(body).map(|_| ())
}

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

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Op,
    Tran { step_s: f64, stop_s: f64 },
    Print(Vec<String>),
    Quit,
    TranFromRest { step_s: f64, stop_s: f64 },
    AcAt { hz: f64 },
    Noise {
        output: String,
        source: String,
        per_decade: u32,
        linear: bool,
        from_hz: f64,
        to_hz: f64,
    },
    FindAt {
        name: String,
        vector: String,
        at_s: f64,
    },
    Let { name: String, vector: String },
    Accuracy {
        reltol: f64,
        vntol: f64,
        abstol: f64,
    },
}

fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric())
}

fn positive(numbers: &[f64]) -> bool {
    numbers.iter().all(|n| n.is_finite() && *n > 0.0)
}

impl Command {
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

pub fn vector_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.#+-()".contains(c))
}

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
        assert_eq!(BATCH.outputs, ["print.txt"]);
        assert_eq!(BATCH.from_stdout, Some("print.txt"));
        assert!(validate_print("print.txt", b"v(sense) = 2.5\n").is_ok());
        assert!(validate_print("print.txt", b"No. of Data Rows : 1\n").is_err());
        assert!(
            !crate::tool::declared_readable(&BATCH)
                .iter()
                .any(|path| path.contains("ngspice")),
            "granting its share tree would hand it an initialisation file"
        );
    }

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
        assert!(refuses_imported_control(&built).is_some());
        let hostile = deck("R1 1 0 1k\n", &[Command::Print(vec!["v(a); shell rm".into()])]);
        assert!(!hostile.contains("shell"));
    }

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
