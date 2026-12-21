//! Only generated commands cross the worker boundary. SDC is editable
//! numeric data in the project. This reader never evaluates Tcl.
use super::*;
#[derive(Copy, Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Clock {
    pub period_ns: f64,
    pub uncertainty_ns: f64,
    pub input_ns: f64,
    pub output_ns: f64,
    /// External receiver load bound. Minimum load for hold is zero.
    pub output_load_ff: f64,
}
impl Default for Clock {
    fn default() -> Self {
        Self {
            period_ns: 10.,
            uncertainty_ns: 0.1,
            input_ns: 1.,
            output_ns: 1.,
            output_load_ff: 6.,
        }
    }
}
const ROWS: [(&str, &str); 6] = [
    ("create_clock -name core -period ", " [get_ports clk]"),
    ("set_clock_uncertainty ", " [get_clocks core]"),
    // Expand every data pin after defining the clock, including routed
    // Verilog that has flattened one or both of the eight-bit buses.
    ("set_input_delay ", " -clock core [all_inputs -no_clocks]"),
    ("set_output_delay ", " -clock core [get_ports result*]"),
    ("set_load -min -pin_load ", " [get_ports result*]"),
    ("set_load -max -pin_load ", " [get_ports result*]"),
];
impl Clock {
    pub fn check(&self) -> Result<(), String> {
        if !(0.001..=1e6).contains(&self.period_ns)
            || !(0.0..=1e7).contains(&self.output_load_ff)
            || ![self.uncertainty_ns, self.input_ns, self.output_ns]
                .iter()
                .all(|v| v.is_finite() && *v >= 0. && *v < self.period_ns)
        {
            return Err("Use a 0.001–1000000 ns period with nonnegative uncertainties and delays below one period and a 0–10000000 fF result load.".into());
        }
        Ok(())
    }
    pub fn sdc(&self) -> Result<String, String> {
        self.render(1., "fF")
    }
    pub(super) fn for_library(&self, library: &str) -> Result<String, String> {
        let scale = technology::load_unit_ff(library)?;
        self.render(scale, &format!("{scale} fF per library unit"))
    }
    fn render(&self, scale: f64, unit: &str) -> Result<String, String> {
        self.check()?;
        let mut result =
            format!("# lince_top · nanoseconds · {unit} · all data ports constrained\n");
        for ((prefix, suffix), v) in ROWS.iter().zip([
            self.period_ns,
            self.uncertainty_ns,
            self.input_ns,
            self.output_ns,
            0.,
            self.output_load_ff / scale,
        ]) {
            result.push_str(&format!("{prefix}{v}{suffix}\n"))
        }
        Ok(result)
    }
    pub fn parse(src: &str) -> Result<Self, String> {
        if src.len() > 16384 {
            return Err("Use the clock and IO constraint subset.".into());
        }
        let mut values = [None; 6];
        for (n, line) in src.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (i,arg)=ROWS.iter().enumerate().find_map(|(i,&(start,end))|Some((i,line.strip_prefix(start)?.strip_suffix(end)?))).ok_or_else(||format!("SDC line {} · unsupported command. Use the generated clock, uncertainty, IO delays and port loads.",n+1))?;
            let arg = arg
                .trim()
                .parse::<f64>()
                .map_err(|_| format!("SDC line {} · use one numeric value.", n + 1))?;
            if values[i].replace(arg).is_some() {
                return Err(format!("SDC line {} · repeated constraint.", n + 1));
            }
        }
        let [
            Some(period_ns),
            Some(uncertainty_ns),
            Some(input_ns),
            Some(output_ns),
            Some(min_load_ff),
            Some(output_load_ff),
        ] = values
        else {
            return Err("Define the clock, uncertainty, both IO delays and minimum and maximum output loads in fF.".into());
        };
        if min_load_ff != 0. {
            return Err("Use zero minimum external load for the hold bound.".into());
        }
        let c = Self {
            period_ns,
            uncertainty_ns,
            input_ns,
            output_ns,
            output_load_ff,
        };
        c.check()?;
        Ok(c)
    }
}
