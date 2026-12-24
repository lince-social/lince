use std::fmt;

use lince_kernel::form::{Checked, Effect};
use lince_kernel::{Port, Refusal, Ty, Value, expression};
use lince_world::field::stencil::{Row, Rows, Rule};

pub const MAX_STATES: usize = 4;
const BASE: usize = 9;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Neighbourhood {
    VonNeumann,
    Moore,
}

impl Neighbourhood {
    pub const fn size(self) -> usize {
        match self {
            Neighbourhood::VonNeumann => 4,
            Neighbourhood::Moore => 8,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Neighbourhood::VonNeumann => "four neighbours",
            Neighbourhood::Moore => "eight neighbours",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleDef {
    pub name: String,
    pub neighbourhood: Neighbourhood,
    pub states: Vec<String>,
    pub expression: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuleError {
    Refused(Refusal),
    States { count: usize },
    Name(String),
    OutOfStates {
        state: usize,
        counts: Vec<u8>,
        gave: i64,
    },
}

impl fmt::Display for RuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RuleError::Refused(r) => write!(f, "{r}"),
            RuleError::States { count } => {
                write!(f, "A rule has from 2 to {MAX_STATES} states, not {count}")
            }
            RuleError::Name(name) => write!(f, "The name “{name}” is taken"),
            RuleError::OutOfStates {
                state,
                counts,
                gave,
            } => write!(
                f,
                "From state {state} with neighbours {counts:?} the rule gives {gave}, which is not one of its states"
            ),
        }
    }
}

impl std::error::Error for RuleError {}

impl From<Refusal> for RuleError {
    fn from(r: Refusal) -> RuleError {
        RuleError::Refused(r)
    }
}

pub fn life() -> RuleDef {
    RuleDef {
        name: "Life-like".into(),
        neighbourhood: Neighbourhood::Moore,
        states: vec!["empty".into(), "live".into()],
        expression: "if n == 3 or (state == 1 and n == 2) then 1 else 0".into(),
    }
}

pub fn two_species() -> RuleDef {
    RuleDef {
        name: "Two species".into(),
        neighbourhood: Neighbourhood::Moore,
        states: vec!["empty".into(), "red".into(), "blue".into()],
        expression: "if state == 0 then (if n == 3 then (if red > blue then 1 else 2) else 0) \
                     else (if n == 2 or n == 3 then state else 0)"
            .into(),
    }
}

pub fn mismatched() -> RuleDef {
    RuleDef {
        name: "Mismatched".into(),
        neighbourhood: Neighbourhood::Moore,
        states: vec!["empty".into(), "live".into()],
        expression: "if n == 3 then true else state".into(),
    }
}

pub const PRESETS: [fn() -> RuleDef; 2] = [life, two_species];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellRule {
    def: RuleDef,
    weights: [usize; MAX_STATES],
    stride: usize,
    table: Vec<u8>,
}

fn emitted(checked: &Checked) -> Option<usize> {
    checked
        .form()
        .reactions
        .iter()
        .flat_map(|r| r.effects.iter())
        .find_map(|e| match *e {
            Effect::Emit { value, .. } => Some(value as usize),
            _ => None,
        })
}

pub fn compile(def: &RuleDef) -> Result<CellRule, RuleError> {
    let states = def.states.len();
    if !(2..=MAX_STATES).contains(&states) {
        return Err(RuleError::States { count: states });
    }
    let mut names: Vec<&str> = vec!["state", "n"];
    for name in &def.states[1..] {
        if names.contains(&name.as_str()) {
            return Err(RuleError::Name(name.clone()));
        }
        names.push(name);
    }
    let inputs: Vec<Port> = names.iter().map(|n| Port::input(n, Ty::Int)).collect();
    let checked = expression(
        &def.name,
        &def.expression,
        &inputs,
        Port::output("next", Ty::Int),
    )?;
    let root = emitted(&checked);

    let counted = states - 1;
    let stride = BASE.pow(counted as u32);
    let mut weights = [0usize; MAX_STATES];
    for (s, w) in weights.iter_mut().enumerate().take(states).skip(1) {
        *w = BASE.pow(s as u32 - 1);
    }
    let most = def.neighbourhood.size();
    let digits = most + 1;
    let mut table = vec![0u8; states * stride];
    let mut ports = vec![Value::Int(0); inputs.len() + 1];
    let mut out = Vec::new();
    let mut counts = vec![0u8; counted];
    for state in 0..states {
        for code in 0..digits.pow(counted as u32) {
            let mut rest = code;
            for c in counts.iter_mut() {
                *c = (rest % digits) as u8;
                rest /= digits;
            }
            let n: usize = counts.iter().map(|&c| usize::from(c)).sum();
            if n > most {
                continue;
            }
            ports[0] = Value::Int(state as i64);
            ports[1] = Value::Int(n as i64);
            for (p, &c) in ports[2..].iter_mut().zip(counts.iter()) {
                *p = Value::Int(i64::from(c));
            }
            checked.evaluate(&ports, &[], &mut out);
            let gave = root.and_then(|r| out.get(r).copied());
            let next = match gave {
                Some(Value::Int(v)) if (0..states as i64).contains(&v) => v as u8,
                other => {
                    return Err(RuleError::OutOfStates {
                        state,
                        counts: counts.clone(),
                        gave: other.and_then(Value::as_int).unwrap_or(-1),
                    });
                }
            };
            let at = state * stride
                + counts
                    .iter()
                    .enumerate()
                    .map(|(i, &c)| usize::from(c) * weights[i + 1])
                    .sum::<usize>();
            table[at] = next;
        }
    }
    Ok(CellRule {
        def: def.clone(),
        weights,
        stride,
        table,
    })
}

impl CellRule {
    pub fn def(&self) -> &RuleDef {
        &self.def
    }

    pub fn name(&self) -> &str {
        &self.def.name
    }

    pub fn states(&self) -> usize {
        self.def.states.len()
    }

    pub fn next(&self, state: u8, around: &[u8]) -> u8 {
        let state = usize::from(state).min(self.states() - 1);
        let at = state * self.stride
            + around
                .iter()
                .map(|&s| self.weights[usize::from(s).min(MAX_STATES - 1)])
                .sum::<usize>();
        self.table.get(at).copied().unwrap_or(0)
    }

    pub fn table(&self) -> &[u8] {
        &self.table
    }

    #[inline]
    fn weight(&self, v: f32) -> usize {
        self.weights[(v as usize).min(MAX_STATES - 1)]
    }
}

impl Rule for CellRule {
    const DIAGONALS: bool = true;
    const PLANAR: bool = true;

    fn row(&self, rows: Rows<'_>, out: &mut Row) {
        let [xm, xp, ym, yp, _, _] = rows.around;
        let [dl, dr, ul, ur] = rows.diagonals;
        let moore = self.def.neighbourhood == Neighbourhood::Moore;
        let top = self.states() - 1;
        for (l, o) in out.iter_mut().enumerate() {
            let mut at =
                self.weight(xm[l]) + self.weight(xp[l]) + self.weight(ym[l]) + self.weight(yp[l]);
            if moore {
                at += self.weight(dl[l])
                    + self.weight(dr[l])
                    + self.weight(ul[l])
                    + self.weight(ur[l]);
            }
            at += (rows.centre[l] as usize).min(top) * self.stride;
            *o = f32::from(self.table.get(at).copied().unwrap_or(0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn life_is_born_with_three_and_survives_with_two_or_three() {
        let rule = compile(&life()).expect("the Life-like rule checks");
        assert_eq!(rule.states(), 2);
        assert_eq!(rule.next(0, &[1, 1, 1, 0, 0, 0, 0, 0]), 1);
        assert_eq!(rule.next(0, &[1, 1, 0, 0, 0, 0, 0, 0]), 0);
        assert_eq!(rule.next(1, &[1, 1, 0, 0, 0, 0, 0, 0]), 1);
        assert_eq!(rule.next(1, &[1, 1, 1, 0, 0, 0, 0, 0]), 1);
        assert_eq!(rule.next(1, &[1, 1, 1, 1, 0, 0, 0, 0]), 0);
        assert_eq!(rule.next(1, &[1, 0, 0, 0, 0, 0, 0, 0]), 0);
    }

    #[test]
    fn two_species_are_born_as_most_of_their_parents() {
        let rule = compile(&two_species()).expect("the Two species rule checks");
        assert_eq!(rule.states(), 3);
        assert_eq!(rule.next(0, &[1, 1, 2]), 1);
        assert_eq!(rule.next(0, &[2, 1, 2]), 2);
        assert_eq!(rule.next(2, &[1, 1]), 2, "survives as itself");
        assert_eq!(rule.next(1, &[2, 2, 2, 2]), 0, "crowded out");
    }

    #[test]
    fn a_rule_with_mismatched_types_is_refused_by_the_kernels_checker() {
        let refused = compile(&mismatched());
        assert_eq!(
            refused,
            Err(RuleError::Refused(Refusal::TypeMismatch {
                op: "if",
                left: Ty::Bool,
                right: Ty::Int,
            }))
        );
        assert_eq!(
            refused.expect_err("refused").to_string(),
            "Mismatched values: a truth value if a whole number"
        );
    }

    #[test]
    fn states_and_names_are_bounded() {
        let mut def = life();
        def.states = vec!["empty".into()];
        assert_eq!(compile(&def), Err(RuleError::States { count: 1 }));
        let mut def = life();
        def.states = vec!["empty".into(), "n".into()];
        assert_eq!(compile(&def), Err(RuleError::Name("n".into())));
        let mut def = life();
        def.expression = "if n == 3 then 2 else 0".into();
        assert!(matches!(
            compile(&def),
            Err(RuleError::OutOfStates { gave: 2, .. })
        ));
    }
}
