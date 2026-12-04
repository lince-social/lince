//! The canvas background (P-89; the old `canvas_background.rs`): the theme's background and grid
//! colours, the grid's spacing and thickness, and each workspace's own, saved as settings of the
//! scene and shown by the Stage (`Stage::set_background`).
//!
//! **The one function an editor calls is [`set`]**: `set(w, None, canvas)` gives the theme's
//! values, `set(w, Some(workspace), canvas)` a workspace's own (`None` in a field: the theme's
//! there; the Stage's default where the theme has none). It keeps them in Content, saves what
//! changed and hands it to the Stage thread, which redraws the outputs that show the workspaces
//! it changes. [`saved`] reads them back for an editor's fields.
//!
//! The values are settings of the scene: the theme's under `Pid::NIL`, a workspace's under its
//! id ([`key`]). The Stage thread gets them at start with the saved workspaces
//! (`adding::Ext::set_canvas`), so the first frame shows them.
//!
//! The grid's pattern (the old `CanvasPattern` token, 0 to 100 %) is [`Canvas::pattern`]: how much
//! of each cell's edge the Stage draws around every crossing, 100 the full lines, Comfy Pink's 25
//! and Moss's 40 small crosses, 0 no grid (`shell::Background::strength`). The spacing is the old
//! `GridSpacing` in world units (doubled by the Stage while a cell is under 16 px on the screen),
//! the thickness the old `GridThickness` in logical px.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use lince_content::world::World;
use lince_scene::{Pid, Scene, SceneOp, Text, Value};
use lince_stage::shell::Background;

use crate::adding::Adder;

/// The settings' keys, under `Pid::NIL` for the theme and under a workspace's id for its own.
pub mod key {
    /// The background colour, `0xRRGGBB`.
    pub const BACKGROUND: &str = "canvas.background";
    /// The grid's colour, `0xRRGGBB`.
    pub const GRID: &str = "canvas.grid";
    /// The grid's spacing in world units.
    pub const SPACING: &str = "canvas.grid-spacing";
    /// The grid's line thickness in world units.
    pub const THICKNESS: &str = "canvas.grid-thickness";
    /// How much of the grid shows, 0 to 100 %.
    pub const PATTERN: &str = "canvas.grid-pattern";
}

/// The bounds of the grid's spacing, thickness and pattern strength (the old theme's tokens).
pub const SPACING: (f32, f32) = (8.0, 128.0);
pub const THICKNESS: (f32, f32) = (0.5, 4.0);
pub const PATTERN: (f32, f32) = (0.0, 100.0);

/// What is chosen of a canvas's look; `None` leaves a value to what stands behind it (the theme
/// behind a workspace, the Stage's default behind the theme).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Canvas {
    pub background: Option<[u8; 3]>,
    pub grid: Option<[u8; 3]>,
    pub spacing: Option<f32>,
    pub thickness: Option<f32>,
    /// How much of the grid shows, 0 to 100 %.
    pub pattern: Option<f32>,
}

fn colour(v: Option<&Value>) -> Option<[u8; 3]> {
    match v {
        Some(Value::Int(i)) if (0..=0xFF_FFFF).contains(i) => {
            Some([(*i >> 16) as u8, (*i >> 8) as u8, *i as u8])
        }
        _ => None,
    }
}

fn number(v: Option<&Value>, (min, max): (f32, f32)) -> Option<f32> {
    match v {
        Some(Value::Float(f)) if f.is_finite() => Some((*f as f32).clamp(min, max)),
        Some(Value::Int(i)) => Some((*i as f32).clamp(min, max)),
        _ => None,
    }
}

fn colour_value(c: [u8; 3]) -> Value {
    Value::Int(i64::from(c[0]) << 16 | i64::from(c[1]) << 8 | i64::from(c[2]))
}

impl Canvas {
    /// What `scene` holds for `owner` (`Pid::NIL`: the theme). What does not read is not chosen.
    pub fn of(scene: &Scene, owner: Pid) -> Canvas {
        let get = |k: &str| scene.settings.get(&(owner, Text::from(k)));
        Canvas {
            background: colour(get(key::BACKGROUND)),
            grid: colour(get(key::GRID)),
            spacing: number(get(key::SPACING), SPACING),
            thickness: number(get(key::THICKNESS), THICKNESS),
            pattern: number(get(key::PATTERN), PATTERN),
        }
    }

    /// The same choices with the numbers inside their bounds; a number that is not finite is not
    /// chosen.
    pub fn bounded(self) -> Canvas {
        let within = |v: Option<f32>, (min, max): (f32, f32)| {
            v.filter(|v| v.is_finite()).map(|v| v.clamp(min, max))
        };
        Canvas {
            spacing: within(self.spacing, SPACING),
            thickness: within(self.thickness, THICKNESS),
            pattern: within(self.pattern, PATTERN),
            ..self
        }
    }

    /// Whether nothing is chosen.
    pub fn is_empty(&self) -> bool {
        *self == Canvas::default()
    }

    /// These choices over `under`'s.
    pub fn over(self, under: Canvas) -> Canvas {
        Canvas {
            background: self.background.or(under.background),
            grid: self.grid.or(under.grid),
            spacing: self.spacing.or(under.spacing),
            thickness: self.thickness.or(under.thickness),
            pattern: self.pattern.or(under.pattern),
        }
    }

    /// What the Stage draws: the choices over the Stage's default. Colours are the screen's
    /// encoded values, as every literal colour of the Stage; the grid's line is opaque.
    pub fn background(self) -> Background {
        let rgba = |c: [u8; 3]| {
            [
                f32::from(c[0]) / 255.0,
                f32::from(c[1]) / 255.0,
                f32::from(c[2]) / 255.0,
                1.0,
            ]
        };
        let d = Background::default();
        Background {
            spacing: self.spacing.map_or(d.spacing, f64::from),
            thickness: self.thickness.unwrap_or(d.thickness),
            bg: self.background.map_or(d.bg, rgba),
            line: self.grid.map_or(d.line, rgba),
            strength: self
                .pattern
                .map_or(d.strength, |p| (p / 100.0).clamp(0.0, 1.0)),
        }
    }

    /// The scene operations that turn the saved choices `old` of `owner` into these.
    fn ops(self, old: Canvas, owner: Pid) -> Vec<SceneOp> {
        let mut ops = Vec::new();
        let mut put = |k: &str, changed: bool, value: Option<Value>| {
            if changed {
                ops.push(SceneOp::Setting {
                    pid: owner,
                    key: Text::from(k),
                    value,
                });
            }
        };
        put(
            key::BACKGROUND,
            self.background != old.background,
            self.background.map(colour_value),
        );
        put(
            key::GRID,
            self.grid != old.grid,
            self.grid.map(colour_value),
        );
        put(
            key::SPACING,
            self.spacing != old.spacing,
            self.spacing.map(|v| Value::Float(f64::from(v))),
        );
        put(
            key::THICKNESS,
            self.thickness != old.thickness,
            self.thickness.map(|v| Value::Float(f64::from(v))),
        );
        put(
            key::PATTERN,
            self.pattern != old.pattern,
            self.pattern.map(|v| Value::Float(f64::from(v))),
        );
        ops
    }
}

/// The theme's canvas and every workspace's own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Looks {
    pub theme: Canvas,
    /// Only the workspaces that chose something.
    pub own: BTreeMap<Pid, Canvas>,
}

impl Looks {
    /// What `scene` holds: the theme's, and each saved workspace's own.
    pub fn of(scene: &Scene) -> Looks {
        let own = scene
            .workspaces
            .keys()
            .map(|&pid| (pid, Canvas::of(scene, pid)))
            .filter(|(_, c)| !c.is_empty())
            .collect();
        Looks {
            theme: Canvas::of(scene, Pid::NIL),
            own,
        }
    }

    /// What `workspace` chose itself.
    pub fn own_of(&self, workspace: Pid) -> Canvas {
        self.own.get(&workspace).copied().unwrap_or_default()
    }

    /// What the Stage draws behind `workspace`.
    pub fn background(&self, workspace: Pid) -> Background {
        self.own_of(workspace).over(self.theme).background()
    }

    /// Sets the theme's choices (`owner` `None`) or a workspace's own; the choices before.
    pub fn put(&mut self, owner: Option<Pid>, canvas: Canvas) -> Canvas {
        match owner {
            None => std::mem::replace(&mut self.theme, canvas),
            Some(pid) if canvas.is_empty() => self.own.remove(&pid).unwrap_or_default(),
            Some(pid) => self.own.insert(pid, canvas).unwrap_or_default(),
        }
    }
}

/// What Content keeps of the canvas's looks (`World::ext`).
#[derive(Debug)]
struct Kept {
    looks: RefCell<Looks>,
    /// The way to the Stage thread; `None` where nothing is shown (tests).
    adder: Option<Adder>,
}

/// Keeps the looks the scene held at start in Content, for [`set`] and [`saved`]. The Stage
/// thread was given the same at its start.
pub fn install(w: &mut World, looks: Looks, adder: Option<Adder>) {
    w.set_ext(Rc::new(Kept {
        looks: RefCell::new(looks),
        adder,
    }));
}

/// **The function an editor calls.** Sets the theme's canvas (`workspace` `None`) or a
/// workspace's own to `canvas`, whole: a field left `None` is no longer chosen. Numbers are
/// brought inside their bounds. What changed is saved (not an undoable action: the editor's own
/// Reset is the way back) and shown at once. False before [`install`].
#[allow(
    dead_code,
    reason = "called by the canvas colours editor (the theme's components) once it is installed"
)]
pub fn set(w: &mut World, workspace: Option<Pid>, canvas: Canvas) -> bool {
    let Some(kept) = w.ext::<Kept>() else {
        return false;
    };
    let canvas = canvas.bounded();
    let old = kept.looks.borrow_mut().put(workspace, canvas);
    if old == canvas {
        return true;
    }
    if let Some(adder) = &kept.adder {
        adder.record(canvas.ops(old, workspace.unwrap_or(Pid::NIL)));
        adder.canvas(workspace, canvas);
    }
    true
}

/// What is chosen now: the theme's (`workspace` `None`) or a workspace's own, for an editor's
/// fields.
#[allow(
    dead_code,
    reason = "called by the canvas colours editor (the theme's components) once it is installed"
)]
pub fn saved(w: &World, workspace: Option<Pid>) -> Canvas {
    w.ext::<Kept>().map_or_else(Canvas::default, |kept| {
        let looks = kept.looks.borrow();
        workspace.map_or(looks.theme, |pid| looks.own_of(pid))
    })
}

/// What shows behind `workspace` now: its own choices over the theme's (an editor's swatches).
#[allow(
    dead_code,
    reason = "called by the canvas colours editor (the theme's components) once it is installed"
)]
pub fn shown(w: &World, workspace: Pid) -> Canvas {
    w.ext::<Kept>().map_or_else(Canvas::default, |kept| {
        let looks = kept.looks.borrow();
        looks.own_of(workspace).over(looks.theme)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workspaces_own_choices_show_over_the_themes_and_the_stages_default_behind_both() {
        let mut looks = Looks::default();
        let ws = Pid(7);
        assert_eq!(looks.background(ws), Background::default());
        looks.put(
            None,
            Canvas {
                background: Some([255, 0, 0]),
                spacing: Some(32.0),
                ..Canvas::default()
            },
        );
        looks.put(
            Some(ws),
            Canvas {
                grid: Some([0, 0, 255]),
                ..Canvas::default()
            },
        );
        let b = looks.background(ws);
        assert_eq!(b.bg, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(b.line, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(b.spacing, 32.0);
        assert_eq!(b.thickness, Background::default().thickness);
        looks.put(Some(ws), Canvas::default());
        assert!(looks.own.is_empty());
        assert_eq!(looks.background(ws).line, Background::default().line);
    }

    #[test]
    fn the_saved_settings_read_back_and_only_what_changed_is_written() {
        let mut scene = Scene::default();
        let ws = Pid(9);
        let new = Canvas {
            background: Some([0x12, 0x34, 0x56]),
            grid: None,
            spacing: Some(500.0),
            thickness: Some(f32::NAN),
            pattern: None,
        }
        .bounded();
        assert_eq!(new.spacing, Some(SPACING.1));
        assert_eq!(new.thickness, None);
        let ops = new.ops(Canvas::default(), ws);
        assert_eq!(ops.len(), 2);
        for op in &ops {
            scene.apply(op).expect("a setting");
        }
        assert_eq!(Canvas::of(&scene, ws), new);
        assert!(Canvas::of(&scene, Pid::NIL).is_empty());
        let ops = Canvas {
            background: None,
            ..new
        }
        .ops(new, ws);
        assert_eq!(
            ops,
            vec![SceneOp::Setting {
                pid: ws,
                key: Text::from(key::BACKGROUND),
                value: None
            }]
        );
    }
}
