use std::sync::Arc;

pub const MAX_RULES: usize = 256;
pub const MAX_CONDITIONS: usize = 32;
pub const MAX_VALUE: usize = 4096;
pub const MAX_NAME: usize = 160;
const MAX_PIXELS: u32 = 100_000;
const MAX_OUTPUT: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dimension {
    Fraction([u16; 2]),
    Pixels(u32),
}

const DIMENSION_RULE: &str = "A size is whole logical pixels up to 100000 (800px) or a fraction no greater than one (1/2, 50%); blank inherits.";

impl Dimension {
    pub fn valid(self) -> bool {
        match self {
            Dimension::Fraction([numerator, denominator]) => {
                numerator > 0 && numerator <= denominator
            }
            Dimension::Pixels(size) => (1..=MAX_PIXELS).contains(&size),
        }
    }

    pub fn text(self) -> String {
        match self {
            Dimension::Fraction([numerator, denominator]) => format!("{numerator}/{denominator}"),
            Dimension::Pixels(size) => format!("{size}px"),
        }
    }

    pub fn parse(text: &str) -> Result<Option<Dimension>, String> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(None);
        }
        let whole = |s: &str| s.trim().parse::<u16>().ok();
        let dimension = if let Some(pixels) = text.strip_suffix("px") {
            pixels.trim().parse::<u32>().ok().map(Dimension::Pixels)
        } else if let Some(percent) = text.strip_suffix('%') {
            whole(percent).map(|p| Dimension::Fraction([p, 100]))
        } else {
            text.split_once('/')
                .and_then(|(n, d)| Some(Dimension::Fraction([whole(n)?, whole(d)?])))
        };
        dimension
            .filter(|d| d.valid())
            .map(Some)
            .ok_or_else(|| DIMENSION_RULE.to_string())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    pub workspace: Option<u64>,
    pub output: Option<String>,
    pub width: Option<Dimension>,
    pub height: Option<Dimension>,
    pub floating: Option<bool>,
    pub maximized: Option<bool>,
    pub focus: Option<bool>,
}

impl Preferences {
    pub fn summary(&self) -> String {
        let mut values = Vec::new();
        if let Some(workspace) = self.workspace {
            values.push(format!("workspace {workspace}"));
        }
        if let Some(output) = &self.output {
            values.push(format!("output {output}"));
        }
        if let Some(width) = self.width {
            values.push(format!("width {}", width.text()));
        }
        if let Some(height) = self.height {
            values.push(format!("height {}", height.text()));
        }
        for (name, flag) in [
            ("floating", self.floating),
            ("maximized", self.maximized),
            ("initial focus", self.focus),
        ] {
            if let Some(flag) = flag {
                values.push(format!("{name} {}", if flag { "yes" } else { "no" }));
            }
        }
        if values.is_empty() {
            "inherit normal or retained preferences".into()
        } else {
            values.join(" · ")
        }
    }

    pub fn check(&self) -> Result<(), String> {
        if self.workspace == Some(0) {
            return Err("Choose an existing workspace, or Inherit workspace.".into());
        }
        if self.output.as_deref().is_some_and(|o| {
            o.is_empty() || o.len() > MAX_OUTPUT || o.chars().any(char::is_control)
        }) {
            return Err("Choose an existing output, or Inherit output.".into());
        }
        if self.width.is_some_and(|d| !d.valid()) || self.height.is_some_and(|d| !d.valid()) {
            return Err(DIMENSION_RULE.into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Condition {
    pub property: u8,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub enabled: bool,
    pub match_all: bool,
    pub conditions: Vec<Condition>,
    pub preferences: Preferences,
}

impl Rule {
    pub fn starting(property: u8, value: &str) -> Rule {
        Rule {
            enabled: true,
            match_all: true,
            conditions: vec![Condition {
                property,
                value: value.to_string(),
            }],
            preferences: Preferences::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuleState {
    Rule {
        revision: u64,
        rule: Rule,
    },
    Invalid(Arc<str>),
    Loading,
}

impl RuleState {
    pub fn enabled(&self) -> bool {
        matches!(self, RuleState::Rule { rule, .. } if rule.enabled)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleRow {
    pub uid: Arc<str>,
    pub title: Arc<str>,
    pub state: RuleState,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    pub listed: Vec<RuleRow>,
    pub unlisted: Vec<RuleRow>,
}

impl Rules {
    pub fn order(&self) -> Vec<Arc<str>> {
        self.listed.iter().map(|r| r.uid.clone()).collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choices {
    pub properties: Vec<Arc<str>>,
    pub application: u8,
    pub workspaces: Vec<(u64, Arc<str>)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Matched {
    pub name: Arc<str>,
    pub app_id: Arc<str>,
    pub rule: Option<(Arc<str>, Arc<str>, u64)>,
    pub requested: Preferences,
    pub warning: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    SaveOrder(Vec<Arc<str>>),
    ReloadOrder,
    Refresh,
    Enable { uid: Arc<str>, enabled: bool },
    OpenRecord(Arc<str>),
    Save {
        uid: Option<Arc<str>>,
        name: String,
        base: u64,
        rule: Rule,
    },
    Probe,
    Reapply,
    Choices,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_pixels_a_fraction_a_percentage_or_nothing() {
        assert_eq!(Dimension::parse(""), Ok(None));
        assert_eq!(
            Dimension::parse(" 800px "),
            Ok(Some(Dimension::Pixels(800)))
        );
        assert_eq!(
            Dimension::parse("1/2"),
            Ok(Some(Dimension::Fraction([1, 2])))
        );
        assert_eq!(
            Dimension::parse("50%"),
            Ok(Some(Dimension::Fraction([50, 100])))
        );
        for wrong in ["0px", "100001px", "3/2", "0/2", "101%", "wide", "1/0"] {
            assert!(Dimension::parse(wrong).is_err(), "{wrong}");
        }
        assert_eq!(
            Dimension::parse(&Dimension::Fraction([2, 3]).text()),
            Ok(Some(Dimension::Fraction([2, 3])))
        );
        assert_eq!(
            Dimension::parse(&Dimension::Pixels(1200).text()),
            Ok(Some(Dimension::Pixels(1200)))
        );
    }

    #[test]
    fn what_a_rule_asks_reads_as_one_line() {
        assert_eq!(
            Preferences::default().summary(),
            "inherit normal or retained preferences"
        );
        let p = Preferences {
            workspace: Some(2),
            output: Some("DP-1".into()),
            width: Some(Dimension::Fraction([1, 2])),
            height: None,
            floating: Some(true),
            maximized: None,
            focus: Some(false),
        };
        assert_eq!(
            p.summary(),
            "workspace 2 · output DP-1 · width 1/2 · floating yes · initial focus no"
        );
        assert!(
            Preferences {
                workspace: Some(0),
                ..Preferences::default()
            }
            .check()
            .is_err()
        );
        assert!(p.check().is_ok());
    }
}
