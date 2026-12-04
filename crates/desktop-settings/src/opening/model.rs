//! Opening rules as the list and the editor hold them: plain data the Program fills from the rule
//! Records and takes back as an [`Ask`]. A rule is the product's
//! (`nucleus::window_opening::Rule`); the Program checks every value by the product's own rules
//! before anything is stored, and what is checked here is what a field must be to be read.

use std::sync::Arc;

/// The most rules the order names (the product's limit).
pub const MAX_RULES: usize = 256;
/// The most conditions of one rule (the product's limit).
pub const MAX_CONDITIONS: usize = 32;
/// The most bytes of a condition's value.
pub const MAX_VALUE: usize = 4096;
/// The most characters of a new rule's name.
pub const MAX_NAME: usize = 160;
const MAX_PIXELS: u32 = 100_000;
const MAX_OUTPUT: usize = 512;

/// A width or a height a rule asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dimension {
    /// A fraction of the usable area: numerator and denominator.
    Fraction([u16; 2]),
    /// Logical pixels.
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

    /// As it is typed: `800px`, `1/2`.
    pub fn text(self) -> String {
        match self {
            Dimension::Fraction([numerator, denominator]) => format!("{numerator}/{denominator}"),
            Dimension::Pixels(size) => format!("{size}px"),
        }
    }

    /// What a size field holds: nothing (inherit), `800px`, `1/2` or `50%`.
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

/// What a rule asks for a new window; `None` inherits (the next preference source decides).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    /// The saved workspace, by its number.
    pub workspace: Option<u64>,
    /// The output, by its connector name.
    pub output: Option<String>,
    pub width: Option<Dimension>,
    pub height: Option<Dimension>,
    pub floating: Option<bool>,
    pub maximized: Option<bool>,
    pub focus: Option<bool>,
}

impl Preferences {
    /// What is asked, in words ("workspace 2 · width 1/2 · floating yes").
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

    /// What the product's check of the overrides refuses, said before anything is sent.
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

/// One condition on a window's metadata: the property, by its place in [`Choices::properties`],
/// and the exact value it must have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Condition {
    pub property: u8,
    pub value: String,
}

/// An opening rule without its revision (the Program's to count).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub enabled: bool,
    /// Every condition must hold; else any one.
    pub match_all: bool,
    pub conditions: Vec<Condition>,
    pub preferences: Preferences,
}

impl Rule {
    /// A new rule: enabled, one condition on property `property` with `value`.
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

/// What a rule Record holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuleState {
    Rule {
        revision: u64,
        rule: Rule,
    },
    /// Its extension does not read or breaks a bound: why.
    Invalid(Arc<str>),
    /// Named by the order and not among the rule Records read.
    Loading,
}

impl RuleState {
    pub fn enabled(&self) -> bool {
        matches!(self, RuleState::Rule { rule, .. } if rule.enabled)
    }
}

/// A rule Record as the list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleRow {
    pub uid: Arc<str>,
    /// The Record's title.
    pub title: Arc<str>,
    pub state: RuleState,
}

/// The rule Records the Program holds now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    /// The saved order: the first enabled rule that matches decides.
    pub listed: Vec<RuleRow>,
    /// Rule Records the saved order does not name: they decide nothing.
    pub unlisted: Vec<RuleRow>,
}

impl Rules {
    /// The saved order, as uids.
    pub fn order(&self) -> Vec<Arc<str>> {
        self.listed.iter().map(|r| r.uid.clone()).collect()
    }
}

/// What the editor chooses among.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choices {
    /// The properties a condition can name, in the product's order ("Title", "Application ID").
    pub properties: Vec<Arc<str>>,
    /// Which of them is the application ID: a new condition starts on it.
    pub application: u8,
    /// The saved workspaces a rule can name: number and name.
    pub workspaces: Vec<(u64, Arc<str>)>,
}

/// What the rules decide now for one selected program window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Matched {
    /// The window's title, or a stand-in.
    pub name: Arc<str>,
    pub app_id: Arc<str>,
    /// The rule that matches: uid, title, revision.
    pub rule: Option<(Arc<str>, Arc<str>, u64)>,
    pub requested: Preferences,
    /// Why the rules after a point were not asked, or why this window takes none.
    pub warning: Option<Arc<str>>,
}

/// What the list and the editor ask of the Program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Save this order as the interface document's `opening_rules`.
    SaveOrder(Vec<Arc<str>>),
    /// Read the saved order again.
    ReloadOrder,
    /// Ask for the rule Records again.
    Refresh,
    /// Store rule `uid` enabled or not, at its next revision.
    Enable { uid: Arc<str>, enabled: bool },
    /// Show the Record's full view.
    OpenRecord(Arc<str>),
    /// Store `rule` on Record `uid` at the revision after `base`; with no `uid`, on a new Record
    /// titled `name`, which then joins the end of the saved order.
    Save {
        uid: Option<Arc<str>>,
        name: String,
        base: u64,
        rule: Rule,
    },
    /// Say which rule matches each selected program window.
    Probe,
    /// Apply the rules again to the selected program windows.
    Reapply,
    /// Say the workspaces and properties the editor chooses among.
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
