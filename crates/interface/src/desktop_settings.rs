//! The desktop settings editors (`lince-desktop-settings`) in the program: installed once in
//! Content, offered to the edit panel's Customization page through
//! `lince_component_hosts::DesktopSettings`, and each change an editor makes saved and applied here.
//!
//! **Which file holds what.** Two files in lince-interface's data directory, never the owner's
//! `~/.config/lince`:
//!
//! | Setting | File | Key | Applied |
//! | --- | --- | --- | --- |
//! | window focus | `interface.lingua` | `focus` | at once (`Stage::set_focus_policy`) |
//! | keyboard | `interface.lingua` | `keyboard` | at once (`Stage::set_keyboard_settings`) |
//! | Overview's hover delay | `interface.lingua` | `overview.hover_delay_ms` | at once |
//! | Overview's edge scroll speed | `interface.lingua` | `overview.edge_scroll` | at once (`overview::set_edge_speed`, Content's) |
//! | desktop gestures | `interface.lingua` | `gestures` | at once (`Stage::set_gesture_settings`) |
//! | touch and tablets | `interface.lingua` | `absolute` (a list) | at once (`Stage::set_absolute_preferences`) |
//! | pointer and touchpad | `park.json` | `pointer` | at the next start (the host's input configuration) |
//! | external commands | `park.json` | `external` | at once (`desktop::replace`) |
//! | session programs | `park.json` | `terminal`, `launcher`, `lock`, `ready` | at once |
//! | displays | `park.json` | `outputs.<name>.{scale, position, adaptive_sync}` | at once on the displays themselves ([`StageSide::place`]) and at start ([`apply_displays`]) |
//! | display magnification | `park.json` | `outputs.<name>.magnification` | at once and at start ([`StageSide::magnify`]) |
//!
//! A file is read and written on a thread of its own, never on the Content thread; what the
//! Stage keeps is given to it on its own thread ([`StageSide`], `adding::Adder::desktop`), which
//! also says which outputs there are. Then Content shows what the files hold now and the
//! section's status line says what happened. Nothing is applied that was not saved first, and a
//! value that breaks a rule of the wire or of `desktop` is refused before anything is written.
//!
//! **What is never saved.** A display's mode, a display turned off and a picture turned are
//! only tried: the Stage shows them with a deadline that puts everything back unless the user
//! keeps it (stage DS-126, DS-133), nothing of them is written to a file, and none is given to
//! a host at start. "Identify displays" and an arrangement tested, previewed, kept or put back
//! are in [`arrangement`].

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use lince_content::world::World;
use lince_desktop_settings::Desktop as Component;
use lince_desktop_settings::model::{self, Change, Section};
use lince_desktop_settings::state::Notes;
use lince_stage::host::Host;
use lince_stage::stage::Stage;
use lince_wire::input::{
    AbsolutePreference, AbsolutePreferences, KeyboardSettings, validate_absolute,
};
use serde_json::{Map, Value, json};

use crate::adding::Adder;
use crate::desktop::{Action, Program};
use crate::input_settings::InputSettings;

pub(crate) mod arrangement;
mod rules;

/// The scale of a display for which none is chosen ("the display's own"): what the displays'
/// host takes when its configuration names none.
const OWN_SCALE: f32 = 1.0;

/// A settings file's keys.
type Doc = Map<String, Value>;
/// A change to a settings file's keys.
type Edit = Box<dyn FnOnce(&mut Doc) + Send>;

/// An output as the Stage describes it now.
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub name: String,
    /// Device pixels.
    pub width: u32,
    pub height: u32,
    pub refresh_mhz: u32,
    pub scale: f32,
}

/// What the settings do on the Stage thread.
pub trait StageSide {
    fn watch_kanban_column(
        &mut self,
        owner: lince_wire::ItemId,
        board: lince_scene::Pid,
        observer: Option<lince_stage::stage::KanbanObserver>,
    );
    /// Gives the Stage what it keeps of the settings (the focus policy, the size step, the hover
    /// delay, the keyboard and, through it, the host's touch and tablet preferences); what was
    /// refused, in words.
    fn apply(&mut self, s: &InputSettings) -> Vec<String>;
    /// Gives the Stage an item's layout rules (`containers`; stage DS-123).
    fn layout_rules(
        &mut self,
        item: lince_wire::ItemId,
        rules: Option<lince_wire::container::LayoutRules>,
    );
    /// Puts an item inside another (`None`: takes it out); why not, when the Stage refuses.
    fn layout_parent(
        &mut self,
        item: lince_wire::ItemId,
        container: Option<lince_wire::ItemId>,
    ) -> Result<(), &'static str>;
    /// The element under `item`'s centre that it could be put inside.
    fn item_under(&self, item: lince_wire::ItemId) -> Option<lince_wire::ItemId>;
    /// An item's persistent id, when its placement is saved.
    fn saved_id(&self, item: lince_wire::ItemId) -> Option<lince_scene::Pid>;
    /// The outputs now.
    fn outputs(&self) -> Vec<Output>;
    /// Shows the display named `output` magnified by `factor` (1: not magnified; stage DS-125);
    /// why not, when the Stage or its host refuses.
    fn magnify(&mut self, output: &str, factor: f32) -> Result<(), String>;
    /// One step of the desktop's magnification commands on the display the pointer is on: its
    /// name and the factor it shows now.
    fn adjust_magnification(
        &mut self,
        adjustment: lince_wire::magnify::Adjustment,
    ) -> Result<(String, f32), String>;
    /// The modes the display named `output` offers, with the one it shows (stage DS-126); none
    /// from a host that sets no mode.
    fn modes(&self, output: &str) -> Result<Vec<lince_stage::host::OutputMode>, String>;
    /// Shows a mode of `output` for the Stage's trial time (the size, at the nearest rate or
    /// the fastest): the mode shown. The Stage puts the mode before back unless it is kept.
    fn try_mode(
        &mut self,
        output: &str,
        width: u32,
        height: u32,
        refresh_mhz: Option<u32>,
    ) -> Result<lince_stage::host::OutputMode, String>;
    /// Keeps the mode being tried; whether one was.
    fn keep_mode(&mut self) -> bool;
    fn confirmable_mode(&self) -> Option<(usize,u64,u64)>;
    /// Puts the mode before the trial back now; whether one was being tried.
    fn revert_mode(&mut self) -> Result<bool, String>;
    /// The displays that are on, as "Identify displays" labels them: each one's number, name,
    /// mode, scale and the workspace it shows.
    fn identified(&self) -> Vec<lince_desktop_settings::identify::Identified>;
    /// Gives the display named `output` its saved scale, place and adaptive sync while the host
    /// runs (stage DS-133); what the host refused, in words. Nothing for a display that is not
    /// connected or a host that changes no display (a window): the saved choice waits for the
    /// desktop session's start.
    fn place(&mut self, output: &str, choice: &model::DisplayChoice) -> Vec<String>;
    /// "Test arrangement" (`preview` false: whether it could be shown, nothing changes) or
    /// "Preview arrangement" (shown on every display at once, with the Stage's one deadline
    /// that puts all of them back unless it is kept): how many changes it makes.
    fn arrangement(&mut self, heads: &[model::Head], preview: bool) -> Result<usize, String>;
    /// Keeps the arrangement being previewed; whether one was.
    fn keep_arrangement(&mut self) -> bool;
    /// Present only during the exact preview that can still be kept.
    fn confirmable_arrangement(&self) -> Option<(u64,u64)>;
    fn display_state(&self, output: usize) -> Option<lince_stage::host::OutputState>;
    /// Puts every display back as it was before the preview, now; whether one was previewed.
    fn revert_arrangement(&mut self) -> Result<bool, String>;
    /// The touch screens and tablets the host reads now; `None` where the host reads none of its
    /// own (a window host: they are its parent desktop's).
    fn devices(&self) -> Option<Vec<model::Device>>;
    /// Gives the Stage the user's one tiling window gap, logical px (`theme`, the Customization
    /// page's; stage DS-120).
    fn take_tiling_gap(&mut self, px: u16);
    /// Gives the Stage the user's window and canvas appearance (`appearance`, the edit panel's
    /// shadow radius, blur radius and appearance fade; stage DR-91). Values come inside the
    /// Stage's ranges, so a refusal is not expected and changes nothing.
    fn take_appearance(&mut self, appearance: lince_stage::stage::appearance::AppearanceSettings);
}

/// What runs on the Stage thread for the settings (`adding::Adder::desktop`).
pub type StageJob = Box<dyn FnOnce(&mut dyn StageSide) + Send>;

impl<H: Host> StageSide for Stage<H> {
    fn watch_kanban_column(
        &mut self,
        owner: lince_wire::ItemId,
        board: lince_scene::Pid,
        observer: Option<lince_stage::stage::KanbanObserver>,
    ) {
        Stage::watch_kanban_column(self, owner, board, observer);
    }
    fn apply(&mut self, s: &InputSettings) -> Vec<String> {
        let mut refused = Vec::new();
        self.set_focus_policy(s.focus);
        if let Some(step) = s.resize_step {
            self.set_resize_step(step);
        }
        if let Some(ms) = s.hover_delay_ms {
            self.set_preview_hover_delay(ms);
        }
        if let Some(k) = &s.keyboard
            && let Err(why) = self.set_keyboard_settings(k)
        {
            refused.push(why);
        }
        if let Err(why) = self.set_absolute_preferences(&s.absolute) {
            refused.push(why);
        }
        self.set_gesture_settings(s.gestures.unwrap_or_default());
        refused
    }

    fn layout_rules(
        &mut self,
        item: lince_wire::ItemId,
        rules: Option<lince_wire::container::LayoutRules>,
    ) {
        self.set_layout_rules(item, rules);
    }

    fn layout_parent(
        &mut self,
        item: lince_wire::ItemId,
        container: Option<lince_wire::ItemId>,
    ) -> Result<(), &'static str> {
        self.set_layout_parent(item, container)
    }

    fn item_under(&self, item: lince_wire::ItemId) -> Option<lince_wire::ItemId> {
        self.layout_under(item)
    }

    fn saved_id(&self, item: lince_wire::ItemId) -> Option<lince_scene::Pid> {
        self.item_pid(item)
    }

    fn take_tiling_gap(&mut self, px: u16) {
        self.set_tiling_gap(f32::from(px));
    }

    fn take_appearance(&mut self, appearance: lince_stage::stage::appearance::AppearanceSettings) {
        let _ = self.set_appearance(appearance);
    }

    fn outputs(&self) -> Vec<Output> {
        self.output_descs()
            .into_iter()
            .map(|d| Output {
                refresh_mhz: 1_000_000_000_000u64
                    .checked_div(d.period_ns)
                    .and_then(|mhz| u32::try_from(mhz).ok())
                    .unwrap_or(0),
                name: d.name,
                width: d.width,
                height: d.height,
                scale: d.scale,
            })
            .collect()
    }

    fn magnify(&mut self, output: &str, factor: f32) -> Result<(), String> {
        let o = self.output_descs().iter().position(|d| d.name == output);
        if factor <= lince_wire::magnify::MINIMUM
            && o.is_none_or(|o| self.output_magnification(o) <= lince_wire::magnify::MINIMUM)
        {
            return Ok(());
        }
        let Some(o) = o else {
            return Err(format!("{output} is not connected."));
        };
        self.set_output_magnification(o, factor)
    }

    fn adjust_magnification(
        &mut self,
        adjustment: lince_wire::magnify::Adjustment,
    ) -> Result<(String, f32), String> {
        let o = self.pointer_output();
        let Some(name) = self.output_descs().get(o).map(|d| d.name.clone()) else {
            return Err("No display has the pointer.".into());
        };
        let factor = adjustment.factor(self.output_magnification(o));
        self.set_output_magnification(o, factor)?;
        Ok((name, factor))
    }

    fn modes(&self, output: &str) -> Result<Vec<lince_stage::host::OutputMode>, String> {
        let Some(o) = self.output_descs().iter().position(|d| d.name == output) else {
            return Err(format!("{output} is not connected."));
        };
        Ok(self.output_modes(o))
    }

    fn try_mode(
        &mut self,
        output: &str,
        width: u32,
        height: u32,
        refresh_mhz: Option<u32>,
    ) -> Result<lince_stage::host::OutputMode, String> {
        let Some(o) = self.output_descs().iter().position(|d| d.name == output) else {
            return Err(format!("{output} is not connected."));
        };
        self.try_output_mode(o, width, height, refresh_mhz)
    }

    fn keep_mode(&mut self) -> bool {
        self.keep_output_mode().is_some()
    }

    fn confirmable_mode(&self) -> Option<(usize,u64,u64)> {
        self.confirmable_mode_trial()
    }

    fn revert_mode(&mut self) -> Result<bool, String> {
        self.revert_output_mode().map(|output| output.is_some())
    }

    fn identified(&self) -> Vec<lince_desktop_settings::identify::Identified> {
        self.output_descs()
            .into_iter()
            .enumerate()
            .filter(|(o, _)| self.output_state(*o).is_none_or(|state| state.enabled))
            .filter_map(|(o, d)| {
                let refresh_mhz = 1_000_000_000_000u64
                    .checked_div(d.period_ns)
                    .and_then(|mhz| u32::try_from(mhz).ok())
                    .unwrap_or(0);
                Some(lince_desktop_settings::identify::Identified {
                    number: o + 1,
                    name: Arc::from(d.name.as_str()),
                    width: d.width,
                    height: d.height,
                    refresh_mhz,
                    scale: d.scale,
                    workspace: self.shown_workspace(o)?,
                })
            })
            .collect()
    }

    fn place(&mut self, output: &str, choice: &model::DisplayChoice) -> Vec<String> {
        use lince_stage::host::OutputChange;
        let Some(o) = self.output_descs().iter().position(|d| d.name == output) else {
            return Vec::new();
        };
        let Some(state) = self.output_state(o) else {
            return Vec::new();
        };
        let scale = choice.scale.unwrap_or(OWN_SCALE);
        let sync = choice.adaptive_sync.unwrap_or(true) && state.adaptive_sync_capable;
        let changes = [
            (scale != state.scale).then_some(OutputChange::Scale(scale)),
            (choice.position != state.position).then_some(OutputChange::Position(choice.position)),
            (state.enabled && sync != state.adaptive_sync)
                .then_some(OutputChange::AdaptiveSync(sync)),
        ];
        let mut refused: Vec<String> = Vec::new();
        for change in changes.into_iter().flatten() {
            if let Err(why) = self.set_output_saved(o, change)
                && !refused.contains(&why)
            {
                refused.push(why);
            }
        }
        refused
    }

    fn arrangement(&mut self, heads: &[model::Head], preview: bool) -> Result<usize, String> {
        use lince_stage::host::magnify::QuarterTurn;
        let descs = self.output_descs();
        let mut asks = Vec::with_capacity(heads.len());
        for head in heads {
            let Some(output) = descs.iter().position(|d| d.name == *head.name) else {
                return Err(format!("{} is not connected.", head.name));
            };
            let mode = match head.trial.mode.trim() {
                "" => None,
                text => Some(model::parse_mode(text)?),
            };
            asks.push(lince_stage::stage::displays::OutputAsk {
                output,
                enabled: !head.trial.off,
                mode,
                scale: head.choice.scale.unwrap_or(OWN_SCALE),
                position: head.choice.position,
                adaptive_sync: head.choice.adaptive_sync,
                rotation: match head.trial.turn {
                    model::Turn::Upright => QuarterTurn::Normal,
                    model::Turn::Quarter => QuarterTurn::Clockwise90,
                    model::Turn::Half => QuarterTurn::UpsideDown,
                    model::Turn::ThreeQuarters => QuarterTurn::Clockwise270,
                },
            });
        }
        if preview {
            self.try_arrangement(&asks)
        } else {
            self.test_arrangement(&asks)
        }
    }

    fn confirmable_arrangement(&self) -> Option<(u64,u64)> {
        Stage::confirmable_arrangement(self)
    }

    fn display_state(&self, output: usize) -> Option<lince_stage::host::OutputState> {
        Stage::output_state(self,output)
    }

    fn keep_arrangement(&mut self) -> bool {
        Stage::keep_arrangement(self)
    }

    fn revert_arrangement(&mut self) -> Result<bool, String> {
        Stage::revert_arrangement(self)
    }

    fn devices(&self) -> Option<Vec<model::Device>> {
        let devices = self.absolute_devices()?;
        Some(
            devices
                .into_iter()
                .map(|d| model::Device {
                    identity: Arc::from(d.identity),
                    touch: d.touch,
                    tablet: d.tablet,
                })
                .collect(),
        )
    }
}

/// What the program keeps of the desktop settings in Content (`World::ext`).
pub struct Installed {
    component: Component,
    /// None in a run with no Stage thread to ask.
    adder: Option<Adder>,
    data: PathBuf,
    /// Lince is the desktop on the displays themselves.
    physical: bool,
    /// The interface document's settings as last read: a touch or tablet preference is saved
    /// with the others.
    input: RefCell<InputSettings>,
    /// The arrangement being previewed, as the editor asked for it: "Keep arrangement" saves
    /// each display's choice from it (`arrangement`).
    previewed: RefCell<Vec<model::Head>>,
}

impl std::fmt::Debug for Installed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("desktop_settings::Installed")
            .finish_non_exhaustive()
    }
}

/// Both files as the editors show them.
struct Read {
    input: InputSettings,
    edge_scroll: u32,
    gestures: model::Gestures,
    park: crate::desktop::Settings,
    displays: Vec<(String, model::DisplayChoice)>,
    /// Why a file, or a field of one, was not read.
    problems: Vec<String>,
}

/// What a file is asked before it is read again.
enum Write {
    Nothing,
    /// `interface.lingua`; what the Stage keeps of it is applied once it is written.
    Interface(Edit),
    /// `park.json`; the session programs and external commands it names are Content's at once.
    Park(Edit),
    /// `park.json`'s choices for one display: once written, the display of this name takes
    /// them while it runs — its magnification, its scale, its place and adaptive sync.
    Display(Edit, String, model::DisplayChoice),
}

/// What is said once the files were read again.
#[derive(Clone, Copy)]
enum Answer {
    /// The first read: nothing.
    Quiet,
    /// A section's reload: what did not read, as notices.
    Reloaded,
    /// A save: the section's status line.
    Saved(Section, &'static str),
}

/// Installs the editors in Content and reads the settings; `adder` reaches the Stage thread,
/// `data` is lince-interface's data directory, `physical`: Lince is the desktop on the displays.
pub fn install(w: &mut World, adder: Option<Adder>, data: &Path, physical: bool) {
    let component = Component::install(w, Rc::new(carry_out));
    crate::geist::preferences::install(w,&component);
    component.set_notes(w, Notes { physical });
    let page = component.clone();
    w.set_ext(Rc::new(lince_component_hosts::DesktopSettings(Rc::new(
        move |w: &mut World, parent| page.page(w, parent),
    ))));
    let installed = Rc::new(Installed {
        component,
        adder,
        data: data.to_path_buf(),
        physical,
        input: RefCell::default(),
        previewed: RefCell::default(),
    });
    w.set_ext(installed.clone());
    work(w, &installed, Write::Nothing, Answer::Quiet);
    rules::refresh(w);
}

pub(crate) fn validate_rule(rule:&lince_desktop_settings::opening::model::Rule,base:u64)->Result<(),String> {
    let revision=base.checked_add(1).ok_or("The rule revision is exhausted")?;
    rules::stored(rule,revision)?.validate()
}

/// The opening-rule Records changed, or their order did (`crate::opening`): the list shows them.
pub fn opening_changed(w: &mut World) {
    rules::refresh(w);
}

/// The Stage thread's answer to "which rule matches the selected application" (`Adder::opening_probe`);
/// `None` with no compositor.
pub fn opening_probed(w: &mut World, found: Option<Vec<crate::opening::Probe>>) {
    rules::probed(w, found);
}

fn interface(edit: impl FnOnce(&mut Doc) + Send + 'static) -> Write {
    Write::Interface(Box::new(edit))
}

fn park(edit: impl FnOnce(&mut Doc) + Send + 'static) -> Write {
    Write::Park(Box::new(edit))
}

const NEXT_START: &str = "Saved. Applies at the next start of the desktop session.";
const DISPLAY_SAID: &str = "Saved. Applies now on the displays themselves; in a window, from the next start of the desktop session.";

/// A change to one display's choices in `park.json`, with the choices it then takes.
fn display(
    name: String,
    choice: model::DisplayChoice,
    edit: impl FnOnce(&mut Doc) + Send + 'static,
) -> Write {
    Write::Display(Box::new(edit), name, choice)
}

/// Saves and applies what an editor changed; a value that breaks a rule is refused in the
/// section's status line and nothing is written.
fn carry_out(w: &mut World, change: Change) {
    let Some(me) = w.ext::<Installed>() else {
        return;
    };
    let section = change.section();
    let (write, said) = match change {
        Change::Reload => return work(w, &me, Write::Nothing, Answer::Reloaded),
        Change::Opening(ask) => return rules::carry_out(w, &me, ask),
        Change::Mode { name, ask } => return mode_asked(w, &me, &name, ask),
        Change::Arrangement(action) => return arrangement::carry_out(w, &me, action),
        Change::Focus(f) => {
            let said = if f.warp && !me.physical {
                "Saved. Click and pointer focus apply now; cursor warping needs a physical Park session."
            } else {
                "Saved. Applies now."
            };
            (
                interface(move |doc: &mut Doc| {
                    drop(doc.insert("focus".into(), json!({ "click": f.click, "pointer_follow": f.pointer_follow, "warp": f.warp })))
                }),
                said,
            )
        }
        Change::Keyboard(k) => {
            let wire = KeyboardSettings {
                layout: k.layout,
                variant: k.variant,
                options: k.options,
                repeat_rate: k.repeat_rate,
                repeat_delay_ms: k.repeat_delay_ms,
            };
            if let Err(why) = wire.validate() {
                return me.component.say(w, Section::Keyboard, &why);
            }
            (
                interface(move |doc: &mut Doc| {
                    drop(doc.insert("keyboard".into(), keyboard_json(&wire)))
                }),
                "Saved. The layout and the key repeat apply now.",
            )
        }
        Change::Overview(o) => (
            interface(move |doc: &mut Doc| {
                let mut overview = doc
                    .get("overview")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                overview.insert("hover_delay_ms".into(), json!(o.hover_delay_ms));
                overview.insert("edge_scroll".into(), json!(o.edge_scroll));
                doc.insert("overview".into(), Value::Object(overview));
            }),
            "Saved. Applies now.",
        ),
        Change::Gestures(g) => (
            interface(move |doc: &mut Doc| {
                drop(doc.insert("gestures".into(), json!({ "enabled": g.enabled, "sensitivity": g.sensitivity, "threshold": g.threshold })))
            }),
            "Saved. Applies from the next swipe.",
        ),
        Change::Tablet(t) => {
            let mut all = me.input.borrow().absolute.clone();
            all.insert(
                t.device.clone(),
                AbsolutePreference {
                    output: t.output.clone(),
                    calibration: t.calibration,
                    buttons: t.buttons.iter().copied().collect(),
                },
            );
            if let Err(why) = validate_absolute(&all) {
                return me.component.say(w, Section::Tablets, &why);
            }
            (
                interface(move |doc: &mut Doc| put_absolute(doc, &all)),
                tablets_said(me.physical),
            )
        }
        Change::ForgetTablet(device) => {
            let mut all = me.input.borrow().absolute.clone();
            all.remove(&device);
            (
                interface(move |doc: &mut Doc| put_absolute(doc, &all)),
                tablets_said(me.physical),
            )
        }
        Change::Pointer(p) => (
            park(move |doc: &mut Doc| {
                let mut pointer = Doc::new();
                for (key, choice) in [
                    ("tap", p.tap),
                    ("natural_scroll", p.natural_scroll),
                    ("left_handed", p.left_handed),
                ] {
                    if let Some(on) = choice {
                        pointer.insert(key.into(), Value::Bool(on));
                    }
                }
                if let Some(speed) = p.acceleration {
                    pointer.insert("acceleration".into(), json!(speed));
                }
                put(doc, "pointer", pointer);
            }),
            NEXT_START,
        ),
        Change::External { id, command } => {
            let Some(action) = Action::ALL.into_iter().find(|a| action_key(*a) == *id) else {
                return me.component.say(
                    w,
                    Section::External,
                    "This command is not one of the desktop's.",
                );
            };
            let capability = action
                .capability()
                .and_then(|c| serde_json::to_value(c).ok());
            let key = id.to_string();
            (
                park(move |doc: &mut Doc| {
                    let mut all = doc
                        .get("external")
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    if command.chosen() {
                        let mut entry = all
                            .get(&key)
                            .and_then(Value::as_object)
                            .cloned()
                            .unwrap_or_default();
                        let mut inner = entry
                            .get("command")
                            .and_then(Value::as_object)
                            .cloned()
                            .unwrap_or_default();
                        match capability {
                            Some(capability) => drop(
                                inner.insert("capabilities".into(), Value::Array(vec![capability])),
                            ),
                            None => drop(inner.remove("capabilities")),
                        }
                        put_command(&mut inner, &command);
                        entry.insert("command".into(), Value::Object(inner));
                        entry.insert(
                            "allow_when_locked".into(),
                            Value::Bool(command.allow_when_locked),
                        );
                        all.insert(key, Value::Object(entry));
                    } else {
                        all.remove(&key);
                    }
                    put(doc, "external", all);
                }),
                "Saved. Applies now.",
            )
        }
        Change::Program { id, command } => {
            let Some(program) = Program::ALL.into_iter().find(|p| program_key(*p) == &*id) else {
                return me.component.say(
                    w,
                    Section::Programs,
                    "This program is not one of the session's.",
                );
            };
            let key = program_key(program);
            (
                park(move |doc: &mut Doc| {
                    if command.chosen() {
                        let mut entry = doc
                            .get(key)
                            .and_then(Value::as_object)
                            .cloned()
                            .unwrap_or_default();
                        put_command(&mut entry, &command);
                        doc.insert(key.into(), Value::Object(entry));
                    } else {
                        doc.remove(key);
                    }
                }),
                if program == Program::Startup {
                    "Saved. It runs when the desktop session next starts."
                } else {
                    "Saved. Applies now."
                },
            )
        }
        Change::Display { name, choice } => {
            if name.is_empty() || name.len() > 256 || name.chars().any(char::is_control) {
                return me.component.say(
                    w,
                    Section::Displays,
                    "This display has no name to save a choice under.",
                );
            }
            let name = name.to_string();
            let (shown, taken) = (name.clone(), choice.clone());
            (
                display(shown, taken, move |doc: &mut Doc| {
                    let mut outputs = doc
                        .get("outputs")
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    let mut output = outputs
                        .get(&name)
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    set(
                        &mut output,
                        "scale",
                        choice.scale.map(|s| json!(f64::from(s))),
                    );
                    set(
                        &mut output,
                        "position",
                        choice.position.map(|[x, y]| json!([x, y])),
                    );
                    set(
                        &mut output,
                        "adaptive_sync",
                        choice.adaptive_sync.map(Value::Bool),
                    );
                    set(
                        &mut output,
                        "magnification",
                        choice.magnification.map(|m| json!(f64::from(m))),
                    );
                    if output.is_empty() {
                        outputs.remove(&name);
                    } else {
                        outputs.insert(name, Value::Object(output));
                    }
                    put(doc, "outputs", outputs);
                }),
                DISPLAY_SAID,
            )
        }
    };
    let answer = section.map_or(Answer::Reloaded, |section| Answer::Saved(section, said));
    work(w, &me, write, answer);
}

fn tablets_said(physical: bool) -> &'static str {
    if physical {
        "Saved. Applied to the devices of this session."
    } else {
        "Saved. Applies in a physical Park session: this window host reads no touch screen or tablet."
    }
}

/// Sets `key` of `doc` to `value`, or takes it away.
fn set(doc: &mut Doc, key: &str, value: Option<Value>) {
    match value {
        Some(value) => drop(doc.insert(key.into(), value)),
        None => drop(doc.remove(key)),
    }
}

/// Sets `key` of `doc` to the keys of `value`, or takes it away when there are none.
fn put(doc: &mut Doc, key: &str, value: Doc) {
    set(
        doc,
        key,
        (!value.is_empty()).then_some(Value::Object(value)),
    );
}

/// The keyboard as the interface document holds it: names that are empty are left out.
fn keyboard_json(k: &KeyboardSettings) -> Value {
    let mut keyboard = Doc::new();
    for (key, name) in [
        ("layout", &k.layout),
        ("variant", &k.variant),
        ("options", &k.options),
    ] {
        if !name.is_empty() {
            keyboard.insert(key.into(), Value::String(name.clone()));
        }
    }
    keyboard.insert("repeat_rate".into(), json!(k.repeat_rate));
    keyboard.insert("repeat_delay_ms".into(), json!(k.repeat_delay_ms));
    Value::Object(keyboard)
}

/// The touch and tablet preferences as the interface document holds them: a list, because a
/// device's identity is no Lingua key — `[{ device, output, calibration, buttons: [{ from, to }] }]`,
/// the calibration as its six numbers in one text (`input_settings::decode` reads this form).
fn put_absolute(doc: &mut Doc, all: &AbsolutePreferences) {
    let list: Vec<Value> = all
        .iter()
        .map(|(device, p)| {
            let mut entry = Doc::new();
            entry.insert("device".into(), Value::String(device.clone()));
            if let Some(output) = &p.output {
                entry.insert("output".into(), Value::String(output.clone()));
            }
            if let Some(c) = p.calibration {
                entry.insert(
                    "calibration".into(),
                    Value::String(c.iter().map(f32::to_string).collect::<Vec<_>>().join(" ")),
                );
            }
            if !p.buttons.is_empty() {
                entry.insert(
                    "buttons".into(),
                    Value::Array(
                        p.buttons
                            .iter()
                            .map(|(from, to)| json!({ "from": from, "to": to }))
                            .collect(),
                    ),
                );
            }
            Value::Object(entry)
        })
        .collect();
    set(
        doc,
        "absolute",
        (!list.is_empty()).then_some(Value::Array(list)),
    );
}

/// A command's program, literal arguments and working directory in a `desktop::Description`'s
/// keys; its other keys stay.
fn put_command(entry: &mut Doc, c: &model::Command) {
    entry.insert("program".into(), Value::String(c.program.clone()));
    entry.insert(
        "arguments".into(),
        Value::Array(c.arguments.iter().cloned().map(Value::String).collect()),
    );
    set(
        entry,
        "directory",
        (!c.directory.is_empty()).then(|| Value::String(c.directory.clone())),
    );
}

/// An action's key in the settings file ("volume-up").
fn action_key(action: Action) -> String {
    match serde_json::to_value(action) {
        Ok(Value::String(key)) => key,
        _ => String::new(),
    }
}

/// A session program's key in the settings file.
fn program_key(program: Program) -> &'static str {
    match program {
        Program::Terminal => "terminal",
        Program::Launcher => "launcher",
        Program::Lock => "lock",
        Program::Startup => "ready",
    }
}

fn command_of(d: &crate::desktop::Description, allow_when_locked: bool) -> model::Command {
    model::Command {
        program: d.program.clone(),
        arguments: d.arguments.clone(),
        directory: d
            .directory
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        allow_when_locked,
    }
}

/// The displays' saved choices in a data directory's `park.json` (`outputs`, in Park's shape:
/// `scale`, `position`, `adaptive_sync`, `magnification`; its other keys are not read). None with no file, or
/// with one that does not read.
pub fn display_choices(data: &Path) -> Vec<(String, model::DisplayChoice)> {
    let Ok(doc) = crate::desktop::document(data) else {
        return Vec::new();
    };
    let Some(outputs) = doc.get("outputs").and_then(Value::as_object) else {
        return Vec::new();
    };
    outputs
        .iter()
        .filter_map(|(name, o)| {
            let o = o.as_object()?;
            let scale = o
                .get("scale")
                .and_then(Value::as_f64)
                .map(|s| s as f32)
                .filter(|s| (0.5..=4.0).contains(s));
            let position =
                o.get("position")
                    .and_then(Value::as_array)
                    .and_then(|p| match p.as_slice() {
                        [x, y] => Some([
                            i32::try_from(x.as_i64()?).ok()?,
                            i32::try_from(y.as_i64()?).ok()?,
                        ]),
                        _ => None,
                    });
            let magnification = o
                .get("magnification")
                .and_then(Value::as_f64)
                .map(|m| m as f32)
                .filter(|m| (1.0..=4.0).contains(m));
            let choice = model::DisplayChoice {
                scale,
                position,
                adaptive_sync: o.get("adaptive_sync").and_then(Value::as_bool),
                magnification,
            };
            (choice != model::DisplayChoice::default() && !name.is_empty() && name.len() <= 256)
                .then(|| (name.clone(), choice))
        })
        .collect()
}

/// A mode in words: "1920×1080 at 59.940 Hz".
fn mode_words(m: &lince_stage::host::OutputMode) -> String {
    format!(
        "{}×{} at {}.{:03} Hz",
        m.width,
        m.height,
        m.refresh_mhz / 1000,
        m.refresh_mhz % 1000
    )
}

/// What the display editor asks about the mode of the display named `name` (stage DS-126):
/// its modes listed, one tried, the tried one kept or put back. The Stage owns the deadline
/// that puts the mode before back; nothing is written, and no mode is saved for the next start.
/// The answer is the Displays section's status line.
fn mode_asked(w: &mut World, me: &Rc<Installed>, name: &str, ask: model::ModeAsk) {
    const NO_HOST: &str = "A display's mode needs a running display host.";
    let Some(adder) = me.adder.clone() else {
        return me.component.say(w, Section::Displays, NO_HOST);
    };
    let wanted = match &ask {
        model::ModeAsk::Try(text) => match model::parse_mode(text) {
            Ok(mode) => Some(mode),
            Err(why) => return me.component.say(w, Section::Displays, &why),
        },
        _ => None,
    };
    let (poster, name) = (w.poster(), name.to_string());
    let job: StageJob = Box::new(move |stage: &mut dyn StageSide| {
        let said = match (ask, wanted) {
            (model::ModeAsk::List, _) => match stage.modes(&name) {
                Ok(modes) if modes.is_empty() => format!(
                    "{name}: this display host sets no mode. The display's size is its parent desktop's."
                ),
                Ok(modes) => {
                    let listed: Vec<String> = modes
                        .iter()
                        .map(|m| {
                            format!(
                                "{}{}",
                                mode_words(m),
                                if m.current {
                                    " (shown)"
                                } else if m.preferred {
                                    " (preferred)"
                                } else {
                                    ""
                                }
                            )
                        })
                        .collect();
                    format!("{name} offers: {}.", listed.join("; "))
                }
                Err(why) => why,
            },
            (model::ModeAsk::Try(_), Some((width, height, rate))) => {
                match stage.try_mode(&name, width, height, rate) {
                    Ok(mode) => format!(
                        "{name} shows {} for {} seconds. Choose Keep to keep it; otherwise the mode before comes back by itself.",
                        mode_words(&mode),
                        lince_stage::stage::input::MODE_TRIAL_NS / 1_000_000_000
                    ),
                    Err(why) => format!("Not changed: {why}"),
                }
            }
            (model::ModeAsk::Try(_), None) => String::new(),
            (model::ModeAsk::Keep, _) => String::from(if stage.keep_mode() {
                "Kept until the session ends. A mode is not saved for the next start."
            } else {
                "No mode is being tried."
            }),
            (model::ModeAsk::Revert, _) => match stage.revert_mode() {
                Ok(true) => "The mode before is coming back.".into(),
                Ok(false) => "No mode is being tried.".into(),
                Err(why) => format!("Not reverted yet; it is tried again every second: {why}"),
            },
        };
        poster.post(move |w: &mut World| {
            if let Some(me) = w.ext::<Installed>() {
                me.component.say(w, Section::Displays, &said);
            }
        });
    });
    if !adder.desktop(job) {
        me.component.say(w, Section::Displays, NO_HOST);
    }
}

/// The displays with a saved magnification above 1, and the factor of each.
pub fn magnifications(choices: &[(String, model::DisplayChoice)]) -> Vec<(String, f32)> {
    choices
        .iter()
        .filter_map(|(name, choice)| {
            choice
                .magnification
                .filter(|m| *m > lince_wire::magnify::MINIMUM)
                .map(|m| (name.clone(), m))
        })
        .collect()
}

/// At start, once the Stage runs: each display is shown at its saved magnification. A display
/// that is not connected, or a host that cannot magnify, is a line on standard error; the saved
/// value stays.
pub fn magnify_at_start(adder: &Adder, saved: Vec<(String, f32)>) {
    if saved.is_empty() {
        return;
    }
    let job: StageJob = Box::new(move |stage: &mut dyn StageSide| {
        for (name, factor) in saved {
            if let Err(why) = stage.magnify(&name, factor) {
                eprintln!("lince-interface: {name} is not magnified {factor} times: {why}");
            }
        }
    });
    let _ = adder.desktop(job);
}

/// The step a magnification command of the table asks for.
fn magnification_step(id: &str) -> Option<lince_wire::magnify::Adjustment> {
    use lince_wire::magnify::Adjustment;
    match id {
        "accessibility.magnification-increase" => Some(Adjustment::Increase),
        "accessibility.magnification-decrease" => Some(Adjustment::Decrease),
        "accessibility.magnification-reset" => Some(Adjustment::Reset),
        _ => None,
    }
}

/// Whether `id` is one of the table's magnification commands.
pub fn is_magnification(id: &str) -> bool {
    magnification_step(id).is_some()
}

/// Sets a display's magnification among its saved choices (`outputs.<name>.magnification`); 1
/// takes the key away, and the display's entry with it when nothing else is chosen.
fn put_magnification(doc: &mut Doc, name: &str, factor: f32) {
    let mut outputs = doc
        .get("outputs")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut output = outputs
        .get(name)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    set(
        &mut output,
        "magnification",
        (factor > lince_wire::magnify::MINIMUM).then(|| json!(f64::from(factor))),
    );
    if output.is_empty() {
        outputs.remove(name);
    } else {
        outputs.insert(name.to_string(), Value::Object(output));
    }
    put(doc, "outputs", outputs);
}

/// Runs a magnification command of the table (increase, decrease, reset): the display the
/// pointer is on changes by one step at once, then the factor is saved among that display's
/// choices, off the Stage thread, and the editors show it. What stops it is said in a notice.
/// False for any other command.
pub fn magnification_command(w: &mut World, id: &str) -> bool {
    let Some(step) = magnification_step(id) else {
        return false;
    };
    let Some(me) = w.ext::<Installed>() else {
        return true;
    };
    let Some(adder) = me.adder.clone() else {
        w.notices.push(Arc::from(
            "Display magnification needs a running display host.",
        ));
        return true;
    };
    let (poster, data) = (w.poster(), me.data.clone());
    let job: StageJob = Box::new(move |stage: &mut dyn StageSide| {
        match stage.adjust_magnification(step) {
            Ok((name, factor)) => {
                let spawned = std::thread::Builder::new().name("desktop-settings".into()).stack_size(512 << 10).spawn(move || {
                let saved = crate::desktop::update(&data, |doc: &mut Doc| put_magnification(doc, &name, factor)).map(drop);
                poster.post(move |w: &mut World| {
                    match saved {
                        Ok(()) => w.notices.push(Arc::from(format!("{name}: magnified {factor} times"))),
                        Err(why) => w.notices.push(Arc::from(format!("{name} is magnified {factor} times, but that was not saved: {why}"))),
                    }
                    if let Some(me) = w.ext::<Installed>() {
                        work(w, &me, Write::Nothing, Answer::Quiet);
                    }
                });
            });
                if spawned.is_err() {
                    eprintln!(
                        "lince-interface: the magnification was not saved: no thread for the settings file"
                    );
                }
            }
            Err(why) => poster.post(move |w: &mut World| w.notices.push(Arc::from(why))),
        }
    });
    if !adder.desktop(job) {
        w.notices.push(Arc::from(
            "Display magnification needs a running display host.",
        ));
    }
    true
}

/// Sets what the user chose for each display in the displays' configuration, at start: its
/// scale, its place and adaptive sync. What is not chosen stays as it was (the environment's,
/// else the host's default). Never a mode, a rotation, or a display turned off.
pub fn apply_displays(
    choices: &[(String, model::DisplayChoice)],
    cfg: &mut lince_host_drm::DrmConfig,
) {
    for (name, choice) in choices {
        let at = match cfg.outputs.iter().position(|o| o.name == *name) {
            Some(at) => at,
            None => {
                cfg.outputs
                    .push(lince_host_drm::config::OutputConfig::named(name));
                cfg.outputs.len() - 1
            }
        };
        let output = &mut cfg.outputs[at];
        if let Some(scale) = choice.scale {
            output.scale = Some(scale);
        }
        if let Some(position) = choice.position {
            output.position = Some(position);
        }
        if let Some(sync) = choice.adaptive_sync {
            output.vrr = Some(sync);
        }
    }
}

/// A whole number of a document's object, inside `low..=high`; else `default`.
fn whole(o: Option<&Doc>, key: &str, low: u32, high: u32, default: u32) -> u32 {
    o.and_then(|o| o.get(key))
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| (low..=high).contains(n))
        .unwrap_or(default)
}

/// Both files of a data directory. A file that is missing is the defaults; one that does not
/// read is the defaults with the reason.
fn read(data: &Path) -> Read {
    let mut problems = Vec::new();
    let path = crate::commands::bindings_path(data);
    let doc = match std::fs::read(&path) {
        Ok(bytes) => match crate::commands::fields(&bytes) {
            Ok(doc) => doc,
            Err(why) => {
                problems.push(format!("{}: {why}", path.display()));
                Doc::new()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Doc::new(),
        Err(e) => {
            problems.push(format!("{}: {e}", path.display()));
            Doc::new()
        }
    };
    let mut input = crate::input_settings::decode(&doc);
    problems.append(&mut input.refused);
    let (park, problem) = crate::desktop::Settings::read(data);
    problems.extend(problem);
    let d = model::Gestures::default();
    let gestures = doc.get("gestures").and_then(Value::as_object);
    let gestures = model::Gestures {
        enabled: gestures
            .and_then(|g| g.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(d.enabled),
        sensitivity: whole(gestures, "sensitivity", 10, 800, d.sensitivity),
        threshold: whole(gestures, "threshold", 16, 400, d.threshold),
    };
    let edge_scroll = whole(
        doc.get("overview").and_then(Value::as_object),
        "edge_scroll",
        0,
        100,
        model::Overview::default().edge_scroll,
    );
    Read {
        input,
        edge_scroll,
        gestures,
        park,
        displays: display_choices(data),
        problems,
    }
}

/// Writes what `write` asks on a thread of its own, reads both files again, has the Stage
/// thread take what it keeps (after a write to the interface document) and name its outputs,
/// and shows it all in Content with `answer`.
fn work(w: &mut World, me: &Rc<Installed>, write: Write, answer: Answer) {
    let (data, adder, poster) = (me.data.clone(), me.adder.clone(), w.poster());
    let spawned = std::thread::Builder::new()
        .name("desktop-settings".into())
        .stack_size(512 << 10)
        .spawn(move || {
            let mut placed: Option<(String, model::DisplayChoice)> = None;
            let (written, replaced, apply) = match write {
                Write::Nothing => (Ok(()), None, false),
                Write::Interface(edit) => (
                    crate::commands::update_fields(&crate::commands::bindings_path(&data), edit),
                    None,
                    true,
                ),
                Write::Park(edit) => match crate::desktop::update(&data, edit) {
                    Ok(settings) => (Ok(()), Some(settings), false),
                    Err(why) => (Err(why), None, false),
                },
                Write::Display(edit, name, choice) => match crate::desktop::update(&data, edit) {
                    Ok(settings) => {
                        placed = Some((name, choice));
                        (Ok(()), Some(settings), false)
                    }
                    Err(why) => (Err(why), None, false),
                },
            };
            let read = read(&data);
            let apply = apply && written.is_ok();
            let input = read.input.clone();
            let show = move |outputs: Vec<Output>,
                             devices: Option<Vec<model::Device>>,
                             refused: Vec<String>| {
                poster.post(move |w: &mut World| {
                    shown(
                        w, read, &outputs, devices, replaced, written, &refused, answer,
                    )
                });
            };
            match adder {
                Some(adder) => {
                    let job: StageJob = Box::new(move |stage: &mut dyn StageSide| {
                        let mut refused = if apply {
                            stage.apply(&input)
                        } else {
                            Vec::new()
                        };
                        if let Some((name, choice)) = placed {
                            if let Err(why) = stage.magnify(
                                &name,
                                choice.magnification.unwrap_or(lince_wire::magnify::MINIMUM),
                            ) {
                                refused.push(format!("The magnification: {why}"));
                            }
                            refused.extend(stage.place(&name, &choice));
                        }
                        show(stage.outputs(), stage.devices(), refused);
                    });
                    let _ = adder.desktop(job);
                }
                None => show(Vec::new(), None, Vec::new()),
            }
        });
    if spawned.is_err()
        && let Answer::Saved(section, _) = answer
    {
        me.component.say(
            w,
            section,
            "Not saved: the settings could not be written now.",
        );
    }
}

/// On the Content thread: the editors show what the files hold, the session programs and
/// external commands just saved are Content's, and `answer` is said.
#[allow(
    clippy::too_many_arguments,
    reason = "what one read of the files and one turn of the Stage thread found, shown in one step"
)]
fn shown(
    w: &mut World,
    read: Read,
    outputs: &[Output],
    devices: Option<Vec<model::Device>>,
    replaced: Option<crate::desktop::Settings>,
    written: Result<(), String>,
    refused: &[String],
    answer: Answer,
) {
    let Some(me) = w.ext::<Installed>() else {
        return;
    };
    if let Some(settings) = replaced {
        crate::desktop::replace(w, settings);
    }
    me.show(w, &read, outputs);
    me.component.set_devices(w, devices);
    rules::choices(w, &me);
    lince_workspace::overview::set_edge_speed(w, read.edge_scroll);
    match (answer, written) {
        (Answer::Quiet, _) => {}
        (Answer::Reloaded, _) => {
            for problem in &read.problems {
                w.notices.push(Arc::from(format!(
                    "The desktop settings were not read: {problem}"
                )));
            }
        }
        (Answer::Saved(section, said), Ok(())) if refused.is_empty() => {
            me.component.say(w, section, said)
        }
        (Answer::Saved(section, _), Ok(())) => me.component.say(
            w,
            section,
            &format!("Saved, but not applied: {}", refused.join(" ")),
        ),
        (Answer::Saved(section, _), Err(why)) => {
            me.component.say(w, section, &format!("Not saved: {why}"))
        }
    }
    *me.input.borrow_mut() = read.input;
}

impl Installed {
    /// Gives the editors what the files hold and which outputs there are.
    fn show(&self, w: &mut World, read: &Read, outputs: &[Output]) {
        let sh = self.component.shared().clone();
        let focus = read.input.focus;
        sh.focus.load(
            w,
            model::Focus {
                click: focus.click,
                pointer_follow: focus.pointer_follow,
                warp: focus.warp,
            },
        );
        let k = read.input.keyboard.clone().unwrap_or_default();
        sh.keyboard.load(
            w,
            model::Keyboard {
                layout: k.layout,
                variant: k.variant,
                options: k.options,
                repeat_rate: k.repeat_rate,
                repeat_delay_ms: k.repeat_delay_ms,
            },
        );
        sh.overview.load(
            w,
            model::Overview {
                hover_delay_ms: read
                    .input
                    .hover_delay_ms
                    .unwrap_or(model::Overview::default().hover_delay_ms),
                edge_scroll: read.edge_scroll,
            },
        );
        sh.gestures.load(w, read.gestures);
        let p = &read.park.pointer;
        sh.pointer.load(
            w,
            model::Pointer {
                tap: p.tap,
                natural_scroll: p.natural_scroll,
                left_handed: p.left_handed,
                acceleration: p.acceleration,
            },
        );
        let tablets = read
            .input
            .absolute
            .iter()
            .map(|(device, p)| model::Tablet {
                device: device.clone(),
                output: p.output.clone(),
                calibration: p.calibration,
                buttons: p.buttons.iter().map(|(from, to)| (*from, *to)).collect(),
            })
            .collect();
        self.component.set_tablets(w, tablets);
        let external = Action::ALL
            .into_iter()
            .map(|action| model::ExternalRow {
                id: Arc::from(action_key(action)),
                label: Arc::from(action.label()),
                lockable: action.lockable(),
                built_in: crate::desktop::screenshot(action, "", false).is_some(),
                command: read
                    .park
                    .external
                    .0
                    .get(&action)
                    .map(|c| command_of(&c.command, c.allow_when_locked))
                    .unwrap_or_default(),
            })
            .collect();
        self.component.set_external(w, external);
        let programs = Program::ALL
            .into_iter()
            .map(|program| model::ProgramRow {
                id: Arc::from(program_key(program)),
                label: Arc::from(program.label()),
                fallback: Arc::from(if program == Program::Terminal {
                    "none chosen: the terminal TERM names, else Ghostty"
                } else {
                    "none chosen"
                }),
                command: read
                    .park
                    .program(program)
                    .map(|d| command_of(d, false))
                    .unwrap_or_default(),
            })
            .collect();
        self.component.set_programs(w, programs);
        let chosen = |name: &str| {
            read.displays
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, c)| c.clone())
                .unwrap_or_default()
        };
        let mut displays: Vec<model::DisplayRow> = outputs
            .iter()
            .map(|o| model::DisplayRow {
                name: Arc::from(o.name.as_str()),
                live: Some((o.width, o.height, o.refresh_mhz, o.scale)),
                choice: chosen(&o.name),
            })
            .collect();
        displays.extend(
            read.displays
                .iter()
                .filter(|(name, _)| !outputs.iter().any(|o| o.name == *name))
                .map(|(name, choice)| model::DisplayRow {
                    name: Arc::from(name.as_str()),
                    live: None,
                    choice: choice.clone(),
                }),
        );
        self.component.set_displays(w, displays);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_and_program_has_its_key_in_the_file() {
        assert_eq!(action_key(Action::VolumeUp), "volume-up");
        assert_eq!(action_key(Action::ScreenshotRegion), "screenshot-region");
        let keys: std::collections::BTreeSet<String> =
            Action::ALL.into_iter().map(action_key).collect();
        assert_eq!(keys.len(), Action::ALL.len());
        assert!(!keys.contains(""));
        assert_eq!(
            Program::ALL.map(program_key),
            ["terminal", "launcher", "lock", "ready"]
        );
    }

    #[test]
    fn a_change_to_park_json_reads_back_through_the_products_rules() {
        let dir = tempfile::tempdir().expect("a directory");
        std::fs::write(
            dir.path().join(crate::desktop::FILE),
            br#"{"keyboard":{"layout":"br"},"outputs":{"DP-1":{"mode":[1920,1080]}}}"#,
        )
        .expect("written");
        let command = model::Command {
            program: "wpctl".into(),
            arguments: vec![
                "set-volume".into(),
                "@DEFAULT_AUDIO_SINK@".into(),
                "5%+".into(),
            ],
            directory: String::new(),
            allow_when_locked: true,
        };
        let saved = crate::desktop::update(dir.path(), |doc| {
            let mut inner = Doc::new();
            put_command(&mut inner, &command);
            let mut entry = Doc::new();
            entry.insert("command".into(), Value::Object(inner));
            entry.insert("allow_when_locked".into(), Value::Bool(true));
            let mut all = Doc::new();
            all.insert(action_key(Action::VolumeUp), Value::Object(entry));
            put(doc, "external", all);
            let mut output = doc["outputs"]["DP-1"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            set(&mut output, "scale", Some(json!(1.5)));
            set(&mut output, "position", Some(json!([1920, 0])));
            let mut outputs = Doc::new();
            outputs.insert("DP-1".into(), Value::Object(output));
            put(doc, "outputs", outputs);
        })
        .expect("saved");
        assert_eq!(
            saved
                .command("hardware.volume-up", true)
                .expect("a program's command")
                .expect("allowed")
                .program,
            "wpctl"
        );
        assert_eq!(
            display_choices(dir.path()),
            vec![(
                "DP-1".to_string(),
                model::DisplayChoice {
                    scale: Some(1.5),
                    position: Some([1920, 0]),
                    adaptive_sync: None,
                    magnification: None
                }
            )]
        );
        let doc = crate::desktop::document(dir.path()).expect("read");
        assert_eq!(doc["keyboard"]["layout"], "br");
        assert_eq!(doc["outputs"]["DP-1"]["mode"], json!([1920, 1080]));
        let before = std::fs::read(dir.path().join(crate::desktop::FILE)).expect("read");
        assert!(
            crate::desktop::update(dir.path(), |doc| drop(
                doc.insert("lock".into(), json!({ "program": "" }))
            ))
            .is_err()
        );
        assert_eq!(
            std::fs::read(dir.path().join(crate::desktop::FILE)).expect("read"),
            before
        );
    }

    #[test]
    fn the_displays_choices_are_set_and_no_mode_is() {
        let mut cfg = lince_host_drm::DrmConfig::default();
        cfg.outputs
            .push(lince_host_drm::config::OutputConfig::named("eDP-1"));
        let choices = vec![
            (
                "eDP-1".to_string(),
                model::DisplayChoice {
                    scale: Some(2.0),
                    position: None,
                    adaptive_sync: Some(false),
                    magnification: Some(2.0),
                },
            ),
            (
                "DP-2".to_string(),
                model::DisplayChoice {
                    scale: None,
                    position: Some([2560, 0]),
                    adaptive_sync: None,
                    magnification: None,
                },
            ),
        ];
        apply_displays(&choices, &mut cfg);
        assert_eq!(
            (
                cfg.outputs[0].scale,
                cfg.outputs[0].vrr,
                cfg.outputs[0].position
            ),
            (Some(2.0), Some(false), None)
        );
        assert_eq!(
            (
                cfg.outputs[1].name.as_str(),
                cfg.outputs[1].position,
                cfg.outputs[1].scale
            ),
            ("DP-2", Some([2560, 0]), None)
        );
        assert!(cfg.outputs.iter().all(|o| o.mode.is_none() && o.enabled));
    }

    #[test]
    fn touch_and_tablet_preferences_are_written_as_a_list_the_reader_takes() {
        let mut all = AbsolutePreferences::new();
        all.insert(
            "Wacom One 056a:037a".into(),
            AbsolutePreference {
                output: Some("DP-1".into()),
                calibration: Some([1.0, 0.0, 0.0, 0.0, 1.0, 0.25]),
                buttons: [(331, 332)].into_iter().collect(),
            },
        );
        let mut doc = Doc::new();
        put_absolute(&mut doc, &all);
        assert!(doc["absolute"].is_array());
        assert_eq!(crate::input_settings::decode(&doc).absolute, all);
        put_absolute(&mut doc, &AbsolutePreferences::new());
        assert!(!doc.contains_key("absolute"));
    }
}
