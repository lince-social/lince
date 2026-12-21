//! Independent one-buffer fixtures for the two optional local programs.
//! No customer kit, project data or foundry licence is needed.
use super::*;

const LIB: &str = r#"library (probe) {
  delay_model : table_lookup;
  time_unit : "1ns";
  voltage_unit : "1V";
  current_unit : "1mA";
  pulling_resistance_unit : "1kohm";
  capacitive_load_unit (1, pf);
  nom_process : 1;
  nom_voltage : 1;
  nom_temperature : 25;
  input_threshold_pct_rise : 50;
  input_threshold_pct_fall : 50;
  output_threshold_pct_rise : 50;
  output_threshold_pct_fall : 50;
  slew_lower_threshold_pct_rise : 20;
  slew_lower_threshold_pct_fall : 20;
  slew_upper_threshold_pct_rise : 80;
  slew_upper_threshold_pct_fall : 80;
  cell (B1) {
    area : 1;
    pin (A) { direction : input; capacitance : 0.02; }
    pin (Y) {
      direction : output;
      function : "A";
      timing () {
        related_pin : "A";
        timing_sense : positive_unate;
        cell_rise (scalar) { values ("1.0"); }
        cell_fall (scalar) { values ("1.0"); }
        rise_transition (scalar) { values ("0.1"); }
        fall_transition (scalar) { values ("0.1"); }
      }
    }
  }
}
"#;
const NET: &str = "module tiny(input a, output y); B1 u (.A(a), .Y(y)); endmodule\n";
const SDC: &str = "create_clock -period 10 -name core\nset_input_delay 2 -clock core [get_ports a]\nset_output_delay 3 -clock core [get_ports y]\n";
const TECH: &str = r#"VERSION 5.8 ;
UNITS
  DATABASE MICRONS 1000 ;
END UNITS
MANUFACTURINGGRID 0.001 ;
LAYER M1
  TYPE ROUTING ;
  DIRECTION HORIZONTAL ;
  PITCH 0.1 ;
  WIDTH 0.04 ;
  SPACING 0.04 ;
END M1
SITE unit
  CLASS CORE ;
  SIZE 1 BY 1 ;
END unit
END LIBRARY
"#;
const CELL: &str = r#"VERSION 5.8 ;
MACRO B1
  CLASS CORE ;
  ORIGIN 0 0 ;
  SIZE 1 BY 1 ;
  SITE unit ;
  PIN A
    DIRECTION INPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
      RECT 0.1 0.45 0.2 0.55 ;
    END
  END A
  PIN Y
    DIRECTION OUTPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
      RECT 0.8 0.45 0.9 0.55 ;
    END
  END Y
END B1
END LIBRARY
"#;
const DEF: &str = r#"VERSION 5.8 ;
DESIGN tiny ;
UNITS DISTANCE MICRONS 1000 ;
DIEAREA ( 0 0 ) ( 10000 10000 ) ;
COMPONENTS 1 ;
- u B1 + PLACED ( 4000 4000 ) N ;
END COMPONENTS
PINS 2 ;
- a + NET a + DIRECTION INPUT + USE SIGNAL + LAYER M1 ( -50 -50 ) ( 50 50 ) + FIXED ( 50 4500 ) N ;
- y + NET y + DIRECTION OUTPUT + USE SIGNAL + LAYER M1 ( -50 -50 ) ( 50 50 ) + FIXED ( 9950 4500 ) N ;
END PINS
NETS 2 ;
- a ( PIN a ) ( u A ) ;
- y ( u Y ) ( PIN y ) ;
END NETS
END DESIGN
"#;
fn common(script: &str) -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("script", script.as_bytes().to_vec()),
        ("netlist", NET.as_bytes().to_vec()),
        ("constraints", SDC.as_bytes().to_vec()),
        ("liberty", LIB.as_bytes().to_vec()),
        ("corners", b"probe 1 V 25 C".to_vec()),
    ]
}
pub(super) fn layout(program: &Program, shim: &Path) -> Result<String, String> {
    let mut inputs = common(
        r#"set dir [file dirname [info script]]
read_lef -tech -library [file join $dir tech_lef]
read_lef -library [file join $dir cell_lef]
read_liberty [file join $dir liberty]
read_def [file join $dir rules]
read_sdc [file join $dir constraints]
set_wire_rc -resistance 0.001 -capacitance 0.001
estimate_parasitics -placement -spef_file parasitics.spef
write_def route.def
write_verilog layout.v
set f [open flow.rpt w]
puts $f "[llength [get_cells *]] [llength [get_ports *]]"
close $f
"#,
    );
    inputs.extend([
        ("tech_lef", TECH.as_bytes().to_vec()),
        ("cell_lef", CELL.as_bytes().to_vec()),
        ("rules", DEF.as_bytes().to_vec()),
    ]);
    let output = confined("openroad.flow", inputs, BTreeMap::new(), program, shim)?;
    let def = String::from_utf8_lossy(output.get("route.def").ok_or("No layout.")?);
    let cells = String::from_utf8_lossy(output.get("flow.rpt").ok_or("No cell count.")?);
    if cells.trim() != "1 2" || !def.contains("u B1") || !def.contains("4000 4000") {
        return Err("Expected one placed B1 instance with two external ports.".into());
    }
    Ok("One placed buffer with two ports and an estimated interconnect.".into())
}
pub(super) fn timing(program: &Program, shim: &Path) -> Result<String, String> {
    let mut inputs = common(
        r#"set dir [file dirname [info script]]
read_liberty [file join $dir liberty]
read_verilog [file join $dir netlist]
link_design tiny
read_sdc [file join $dir constraints]
set f [open timing.rpt w]
puts $f "corner probe"
close $f
report_checks -path_delay max -digits 6 >> timing.rpt
"#,
    );
    inputs.push((
        "spef",
        b"*COMMENT no wires in the intrinsic arc probe\n".to_vec(),
    ));
    let output = confined("opensta.timing", inputs, BTreeMap::new(), program, shim)?;
    let report = String::from_utf8_lossy(output.get("timing.rpt").ok_or("No timing.")?);
    if !report.lines().any(|s| {
        s.contains("slack (MET)")
            && s.split_whitespace()
                .next()
                .and_then(|v| v.parse::<f64>().ok())
                == Some(4.)
    }) {
        return Err("Expected 4 ns of setup slack for the intrinsic 1 ns buffer.".into());
    }
    Ok("Input to output setup slack is 4 ns.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(name: &str, version: &str, probe: fn(&Program, &Path) -> Result<String, String>) {
        let path = PathBuf::from(std::env::var_os("LINCE_SILICON_BIN").unwrap()).join(name);
        let shim = PathBuf::from(std::env::var_os("LINCE_BOUNDED_WORKER").unwrap());
        let digest = || blake3::hash(&std::fs::read(&path).unwrap());
        let before = digest();
        let program = Program {
            path: path.clone(),
            version: version.into(),
        };
        let answer = probe(&program, &shim).unwrap();
        assert_eq!(digest(), before);
        println!("{name} {version} {before} {answer}");
    }

    #[test]
    #[ignore = "runs in Actions with the pinned OpenROAD and delegated worker cgroup"]
    fn placed_buffer_with_openroad() {
        check("openroad", "26Q3", layout);
    }

    #[test]
    #[ignore = "runs in Actions with the pinned OpenSTA and delegated worker cgroup"]
    fn intrinsic_buffer_slack_with_opensta() {
        check("sta", "3.1.0", timing);
    }
}
