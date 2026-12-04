//! The rules of a container of authored placements (the product's `layout/engine.rs`: a Sand that
//! lays out the canvas items inside it; stage DS-123).
//!
//! Every item that takes part in such a layout has one [`LayoutRules`]: how it is sized on each
//! axis, and — when items are put inside it — how it lays them out. Which item is inside which
//! is told apart from the rules (`Stage::set_layout_parent`). The Stage solves the layout and
//! places the members (`lince_stage::shell::containers`); Content never sends a position.
//!
//! The rules are saved as text ([`LayoutRules::to_text`], read back by
//! [`LayoutRules::from_text`]): this crate has no serialiser, and one short line per item is all
//! there is to keep.

/// The largest size, padding or gap a rule may name, logical px.
pub const LIMIT: f32 = 100_000.0;
/// How deep containers may nest.
pub const MAX_DEPTH: usize = 8;
/// The most columns a grid may have.
pub const MAX_COLUMNS: u16 = 128;

/// How an item is sized along one axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Sizing {
    /// Its own size, as the user gave it.
    #[default]
    Fixed,
    /// The size of what it holds: its members' extent for a container, its content's for any
    /// other item (an element whose content sets its height).
    Fit,
    /// The room its container leaves it.
    Fill,
}

/// One axis of an item's rules.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisRule {
    pub sizing: Sizing,
    /// The least and the most it may be, px (1 to [`LIMIT`], `min ≤ max`).
    pub min: f32,
    pub max: f32,
}

impl Default for AxisRule {
    fn default() -> Self {
        AxisRule {
            sizing: Sizing::Fixed,
            min: 1.0,
            max: LIMIT,
        }
    }
}

impl AxisRule {
    pub fn valid(&self) -> bool {
        self.min >= 1.0 && self.max <= LIMIT && self.min <= self.max
    }

    /// The size the rule gives: `own` for Fixed, `content` for Fit, `available` for Fill, each
    /// inside the bounds.
    pub fn resolve(&self, own: f32, content: f32, available: f32) -> f32 {
        let size = match self.sizing {
            Sizing::Fixed => own,
            Sizing::Fit => content,
            Sizing::Fill => available,
        };
        if size.is_finite() {
            size.clamp(self.min, self.max.max(self.min))
        } else {
            self.min
        }
    }
}

/// How a container places its members.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Flow {
    /// Each member stays where the user put it inside the container, and goes with it.
    #[default]
    Free,
    /// Side by side, left to right.
    Row,
    /// One under the other.
    Column,
    /// Row by row in `columns` columns; a column is as wide as its widest member, a row as tall
    /// as its tallest.
    Grid,
}

/// What happens to members that do not fit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Overflow {
    /// They show past the container's box.
    #[default]
    Visible,
    /// Cut by the container's box.
    Clip,
    /// Cut, and the container scrolls.
    Scroll,
}

impl Overflow {
    fn word(self) -> &'static str {
        match self {
            Self::Visible => "visible",
            Self::Clip => "clip",
            Self::Scroll => "scroll",
        }
    }

    fn parse(word: &str) -> Option<Self> {
        match word {
            "visible" => Some(Self::Visible),
            "clip" => Some(Self::Clip),
            "scroll" => Some(Self::Scroll),
            _ => None,
        }
    }
}

fn combined(axes: [Overflow; 2]) -> Overflow {
    if axes.contains(&Overflow::Scroll) {
        Overflow::Scroll
    } else if axes.contains(&Overflow::Clip) {
        Overflow::Clip
    } else {
        Overflow::Visible
    }
}

/// The layout rules of one item.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutRules {
    /// Width, height.
    pub axes: [AxisRule; 2],
    pub flow: Flow,
    /// Columns of a grid (1 to [`MAX_COLUMNS`]).
    pub columns: u16,
    /// Between the container's box and its members, px (0 to [`LIMIT`]).
    pub padding: f32,
    /// Between two members, px (0 to [`LIMIT`]).
    pub gap: f32,
    /// Horizontal and vertical overflow. Older settings held one combined value.
    pub overflow: [Overflow; 2],
}

impl Default for LayoutRules {
    /// A fixed box that keeps its members where they are.
    fn default() -> Self {
        LayoutRules {
            axes: [AxisRule::default(); 2],
            flow: Flow::Free,
            columns: 1,
            padding: 0.0,
            gap: 0.0,
            overflow: [Overflow::Visible; 2],
        }
    }
}

impl LayoutRules {
    pub fn valid(&self) -> bool {
        let within = |v: f32| v.is_finite() && (0.0..=LIMIT).contains(&v);
        self.axes.iter().all(AxisRule::valid)
            && (1..=MAX_COLUMNS).contains(&self.columns)
            && within(self.padding)
            && within(self.gap)
    }

    /// The rules as one line of text, for a saved setting.
    pub fn to_text(&self) -> String {
        let flow = match self.flow {
            Flow::Free => "free",
            Flow::Row => "row",
            Flow::Column => "column",
            Flow::Grid => "grid",
        };
        let overflow = combined(self.overflow).word();
        let [x, y] = self.overflow.map(Overflow::word);
        let axis = |a: &AxisRule| {
            let sizing = match a.sizing {
                Sizing::Fixed => "fixed",
                Sizing::Fit => "fit",
                Sizing::Fill => "fill",
            };
            format!("{sizing},{},{}", a.min, a.max)
        };
        format!(
            "v1 flow={flow} columns={} padding={} gap={} overflow={overflow} overflow_axes={x},{y} width={} height={}",
            self.columns,
            self.padding,
            self.gap,
            axis(&self.axes[0]),
            axis(&self.axes[1])
        )
    }

    /// The rules a saved line holds, if it reads and they are valid. Words it does not know are
    /// skipped; what a line leaves out is the default.
    pub fn from_text(text: &str) -> Option<LayoutRules> {
        Self::from_text_with_overflow(text, None)
    }

    /// Earlier Kanban placements stored their authored axis rules in the blueprint
    /// and only their combined overflow in the scene. Recover the two original
    /// axes when the saved combined value still agrees with them.
    pub fn from_text_with_overflow(
        text: &str,
        authored: Option<[Overflow; 2]>,
    ) -> Option<LayoutRules> {
        let mut words = text.split_whitespace();
        if words.next()? != "v1" {
            return None;
        }
        let mut rules = LayoutRules::default();
        let mut legacy = None;
        let mut axes = None;
        let axis = |v: &str| -> Option<AxisRule> {
            let mut parts = v.split(',');
            let sizing = match parts.next()? {
                "fixed" => Sizing::Fixed,
                "fit" => Sizing::Fit,
                "fill" => Sizing::Fill,
                _ => return None,
            };
            Some(AxisRule {
                sizing,
                min: parts.next()?.parse().ok()?,
                max: parts.next()?.parse().ok()?,
            })
        };
        for word in words {
            let Some((key, value)) = word.split_once('=') else {
                continue;
            };
            match key {
                "flow" => {
                    rules.flow = match value {
                        "free" => Flow::Free,
                        "row" => Flow::Row,
                        "column" => Flow::Column,
                        "grid" => Flow::Grid,
                        _ => return None,
                    }
                }
                "overflow" => {
                    legacy = Some(Overflow::parse(value)?);
                }
                "overflow_axes" => {
                    let (x, y) = value.split_once(',')?;
                    axes = Some([Overflow::parse(x)?, Overflow::parse(y)?]);
                }
                "columns" => rules.columns = value.parse().ok()?,
                "padding" => rules.padding = value.parse().ok()?,
                "gap" => rules.gap = value.parse().ok()?,
                "width" => rules.axes[0] = axis(value)?,
                "height" => rules.axes[1] = axis(value)?,
                _ => {}
            }
        }
        rules.overflow = axes.unwrap_or_else(|| {
            let old = legacy.unwrap_or_default();
            authored
                .filter(|pair| combined(*pair) == old)
                .unwrap_or([old; 2])
        });
        rules.valid().then_some(rules)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_read_back_from_their_text_and_what_is_wrong_is_refused() {
        let rules = LayoutRules {
            axes: [
                AxisRule {
                    sizing: Sizing::Fill,
                    min: 48.0,
                    max: 900.5,
                },
                AxisRule {
                    sizing: Sizing::Fit,
                    min: 1.0,
                    max: LIMIT,
                },
            ],
            flow: Flow::Grid,
            columns: 3,
            padding: 12.0,
            gap: 6.5,
            overflow: [Overflow::Clip, Overflow::Scroll],
        };
        assert_eq!(LayoutRules::from_text(&rules.to_text()), Some(rules));
        assert_eq!(
            LayoutRules::from_text(&LayoutRules::default().to_text()),
            Some(LayoutRules::default())
        );
        assert_eq!(
            LayoutRules::from_text("v1 flow=row later=1"),
            Some(LayoutRules {
                flow: Flow::Row,
                ..LayoutRules::default()
            })
        );
        for bad in [
            "",
            "v2 flow=row",
            "v1 flow=spiral",
            "v1 columns=0",
            "v1 columns=129",
            "v1 padding=-1",
            "v1 gap=NaN",
            "v1 width=fixed,10,5",
            "v1 height=fit,0,10",
            "v1 width=fill,1",
        ] {
            assert_eq!(LayoutRules::from_text(bad), None, "{bad}");
        }
    }

    #[test]
    fn an_axis_takes_its_own_size_its_contents_or_the_room_left_inside_its_bounds() {
        let a = AxisRule {
            sizing: Sizing::Fixed,
            min: 50.0,
            max: 200.0,
        };
        assert_eq!(a.resolve(120.0, 10.0, 999.0), 120.0);
        assert_eq!(a.resolve(20.0, 10.0, 999.0), 50.0);
        assert_eq!(
            AxisRule {
                sizing: Sizing::Fit,
                ..a
            }
            .resolve(120.0, 300.0, 999.0),
            200.0
        );
        assert_eq!(
            AxisRule {
                sizing: Sizing::Fill,
                ..a
            }
            .resolve(120.0, 300.0, 90.0),
            90.0
        );
        assert_eq!(
            AxisRule {
                sizing: Sizing::Fill,
                ..a
            }
            .resolve(120.0, 300.0, f32::NAN),
            50.0
        );
    }
}
