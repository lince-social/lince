use super::model::{Condition, Dimension, MAX_CONDITIONS, MAX_VALUE, Preferences, Rule};
use crate::model::{Draft, Setting, of_tri, tri};

pub const NAME: usize = 0;
pub const WIDTH: usize = 1;
pub const HEIGHT: usize = 2;
pub const WORKSPACE: usize = 3;
pub const OUTPUT: usize = 4;
pub const VALUES: usize = 5;

pub const ENABLED: usize = 0;
pub const MATCH_ALL: usize = 1;
pub const FLOATING: usize = 2;
pub const MAXIMIZED: usize = 3;
pub const FOCUS: usize = 4;
pub const COUNT: usize = 5;
pub const PROPERTIES: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleEdit {
    pub name: String,
    pub rule: Rule,
}

impl Default for RuleEdit {
    fn default() -> Self {
        RuleEdit {
            name: String::new(),
            rule: Rule::starting(0, ""),
        }
    }
}

pub fn count(d: &Draft) -> usize {
    usize::from(d.flag(COUNT)).min(MAX_CONDITIONS)
}

pub fn remove_condition(d: &mut Draft, i: usize) -> bool {
    let n = count(d);
    if n <= 1
        || i >= n
        || d.texts.len() != VALUES + MAX_CONDITIONS
        || d.flags.len() != PROPERTIES + MAX_CONDITIONS
    {
        return false;
    }
    d.texts.remove(VALUES + i);
    d.texts.push(String::new());
    d.flags.remove(PROPERTIES + i);
    d.flags.push(0);
    if let Some(c) = d.flags.get_mut(COUNT) {
        *c = u8::try_from(n - 1).unwrap_or(0);
    }
    true
}

impl Setting for RuleEdit {
    fn draft(&self) -> Draft {
        let p = &self.rule.preferences;
        let size = |d: Option<Dimension>| d.map(Dimension::text).unwrap_or_default();
        let mut texts = vec![
            self.name.clone(),
            size(p.width),
            size(p.height),
            p.workspace.map(|n| n.to_string()).unwrap_or_default(),
            p.output.clone().unwrap_or_default(),
        ];
        let used = self.rule.conditions.len().min(MAX_CONDITIONS);
        let mut flags = vec![
            u8::from(self.rule.enabled),
            u8::from(self.rule.match_all),
            tri(p.floating),
            tri(p.maximized),
            tri(p.focus),
            u8::try_from(used).unwrap_or(0),
        ];
        for i in 0..MAX_CONDITIONS {
            let condition = self.rule.conditions.get(i);
            texts.push(condition.map(|c| c.value.clone()).unwrap_or_default());
            flags.push(condition.map_or(0, |c| c.property));
        }
        Draft { texts, flags }
    }

    fn of(d: &Draft) -> Result<Self, String> {
        let n = count(d);
        if n == 0 {
            return Err("Keep at least one matching condition.".into());
        }
        let mut conditions = Vec::with_capacity(n);
        for i in 0..n {
            let value = d.texts.get(VALUES + i).cloned().unwrap_or_default();
            if value.trim().is_empty() || value.len() > MAX_VALUE {
                return Err(format!(
                    "Condition {} needs a value to match, of at most {MAX_VALUE} bytes.",
                    i + 1
                ));
            }
            conditions.push(Condition {
                property: d.flag(PROPERTIES + i),
                value,
            });
        }
        let workspace = match d.text(WORKSPACE) {
            "" => None,
            text => Some(
                text.parse::<u64>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or("Choose an existing workspace, or Inherit workspace.")?,
            ),
        };
        let preferences = Preferences {
            workspace,
            output: Some(d.text(OUTPUT).to_string()).filter(|o| !o.is_empty()),
            width: Dimension::parse(d.text(WIDTH))?,
            height: Dimension::parse(d.text(HEIGHT))?,
            floating: of_tri(d.flag(FLOATING)),
            maximized: of_tri(d.flag(MAXIMIZED)),
            focus: of_tri(d.flag(FOCUS)),
        };
        preferences.check()?;
        Ok(RuleEdit {
            name: d.text(NAME).to_string(),
            rule: Rule {
                enabled: d.flag(ENABLED) == 1,
                match_all: d.flag(MATCH_ALL) == 1,
                conditions,
                preferences,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit() -> RuleEdit {
        let preferences = Preferences {
            workspace: Some(3),
            output: Some("DP-1".into()),
            width: Some(Dimension::Pixels(1200)),
            height: Some(Dimension::Fraction([1, 2])),
            floating: Some(false),
            maximized: None,
            focus: Some(true),
        };
        RuleEdit {
            name: "Terminals".into(),
            rule: Rule {
                enabled: true,
                match_all: false,
                conditions: vec![
                    Condition {
                        property: 5,
                        value: "org.term".into(),
                    },
                    Condition {
                        property: 0,
                        value: " Notes ".into(),
                    },
                ],
                preferences,
            },
        }
    }

    #[test]
    fn a_rule_reads_back_from_its_own_draft() {
        let e = edit();
        assert_eq!(RuleEdit::of(&e.draft()), Ok(e));
        let d = RuleEdit::default().draft();
        assert_eq!(
            (d.texts.len(), d.flags.len()),
            (VALUES + MAX_CONDITIONS, PROPERTIES + MAX_CONDITIONS)
        );
        assert!(RuleEdit::of(&d).is_err(), "a condition needs a value");
    }

    #[test]
    fn a_condition_taken_out_moves_the_later_ones_up() {
        let mut d = edit().draft();
        assert!(remove_condition(&mut d, 0));
        let e = RuleEdit::of(&d).expect("a rule");
        assert_eq!(
            e.rule.conditions,
            vec![Condition {
                property: 0,
                value: " Notes ".into()
            }]
        );
        assert_eq!(d, e.draft(), "an unused slot holds nothing");
        assert!(!remove_condition(&mut d, 0), "the only condition stays");
    }

    #[test]
    fn a_field_that_does_not_read_names_its_rule() {
        let mut d = edit().draft();
        d.texts[WIDTH] = "wide".into();
        assert!(RuleEdit::of(&d).is_err());
        let mut d = edit().draft();
        d.texts[WORKSPACE] = "0".into();
        assert!(RuleEdit::of(&d).is_err());
        let mut d = edit().draft();
        d.flags[COUNT] = 0;
        assert!(RuleEdit::of(&d).is_err());
    }
}
