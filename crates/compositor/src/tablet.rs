//! Tablet tools for programs (`zwp_tablet_manager_v2`, through Smithay): the Stage announces
//! tablets and tools and routes each tool like a pointer (`04c` C12: every source has its own
//! target, grab and cursor, R13). Positions are surface-local, as for the pointer (I-01).

use std::collections::HashMap;

use smithay::backend::input::{
    ButtonState, TabletToolCapabilities, TabletToolDescriptor, TabletToolType,
};
use smithay::input::pointer::CursorImageStatus;
use smithay::utils::{Point, SERIAL_COUNTER};
use smithay::wayland::tablet_manager::{
    TabletDescriptor, TabletHandle, TabletSeatHandler, TabletSeatTrait, TabletToolHandle,
};

use crate::event::Event;
use crate::state::State;
use crate::types::*;

#[derive(Default)]
pub(crate) struct Tablets {
    tablets: HashMap<TabletId, (TabletDescriptor, TabletHandle)>,
    tools: HashMap<TabletToolId, (TabletToolDescriptor, TabletToolHandle)>,
}

fn smithay_tool(desc: &ToolDesc) -> TabletToolDescriptor {
    let mut caps = TabletToolCapabilities::empty();
    for (on, cap) in [
        (desc.tilt, TabletToolCapabilities::TILT),
        (desc.pressure, TabletToolCapabilities::PRESSURE),
        (desc.distance, TabletToolCapabilities::DISTANCE),
        (desc.rotation, TabletToolCapabilities::ROTATION),
        (desc.slider, TabletToolCapabilities::SLIDER),
        (desc.wheel, TabletToolCapabilities::WHEEL),
    ] {
        if on {
            caps |= cap;
        }
    }
    TabletToolDescriptor {
        tool_type: match desc.kind {
            ToolKind::Pen => TabletToolType::Pen,
            ToolKind::Eraser => TabletToolType::Eraser,
            ToolKind::Brush => TabletToolType::Brush,
            ToolKind::Pencil => TabletToolType::Pencil,
            ToolKind::Airbrush => TabletToolType::Airbrush,
            ToolKind::Mouse => TabletToolType::Mouse,
            ToolKind::Lens => TabletToolType::Lens,
            ToolKind::Totem => TabletToolType::Totem,
        },
        hardware_serial: desc.hardware_serial,
        hardware_id_wacom: desc.hardware_id_wacom,
        capabilities: caps,
    }
}

impl State {
    pub(crate) fn add_tablet(&mut self, desc: &TabletDesc) -> TabletId {
        let id = TabletId(self.next_id());
        let d = TabletDescriptor {
            name: desc.name.clone(),
            usb_id: desc.usb_id,
            syspath: desc.syspath.clone(),
        };
        let handle = self
            .seat
            .tablet_seat()
            .add_tablet_with_id::<State>(&self.dh, id.0, &d);
        self.tablets.tablets.insert(id, (d, handle));
        id
    }

    pub(crate) fn remove_tablet(&mut self, id: TabletId) {
        if let Some((d, _)) = self.tablets.tablets.remove(&id) {
            self.seat.tablet_seat().remove_tablet_with_id(id.0, &d);
        }
    }

    pub(crate) fn add_tablet_tool(&mut self, desc: &ToolDesc) -> TabletToolId {
        let id = TabletToolId(self.next_id());
        let d = smithay_tool(desc);
        let dh = self.dh.clone();
        let handle = self
            .seat
            .tablet_seat()
            .add_tool_with_id::<State>(self, &dh, id.0, &d);
        self.tablets.tools.insert(id, (d, handle));
        id
    }

    pub(crate) fn remove_tablet_tool(&mut self, id: TabletToolId) {
        if let Some((d, _)) = self.tablets.tools.remove(&id) {
            self.seat.tablet_seat().remove_tool_with_id(id.0, &d);
        }
    }

    /// The tool moved, over a program surface (surface-local position) or over nothing; axes
    /// that changed go with it. Entering and leaving a surface's proximity follow from the target.
    pub(crate) fn tablet_tool_motion(
        &mut self,
        tool: TabletToolId,
        tablet: TabletId,
        target: Option<(SurfaceId, [f64; 2])>,
        axes: &ToolAxes,
        time_ms: u32,
    ) {
        let (Some((_, t)), Some((_, tab))) = (
            self.tablets.tools.get(&tool),
            self.tablets.tablets.get(&tablet),
        ) else {
            return;
        };
        let (t, tab) = (t.clone(), tab.clone());
        if let Some(p) = axes.pressure {
            t.pressure(p);
        }
        if let Some(d) = axes.distance {
            t.distance(d);
        }
        if let Some([x, y]) = axes.tilt {
            t.tilt((x, y));
        }
        if let Some(r) = axes.rotation {
            t.rotation(r);
        }
        if let Some(s) = axes.slider {
            t.slider_position(s);
        }
        if let Some((degrees, clicks)) = axes.wheel {
            t.wheel(degrees, clicks);
        }
        let target = target.filter(|(id, _)| self.input_allowed(*id));
        let focus = target
            .and_then(|(id, _)| self.wl(id))
            .map(|s| (s, Point::from((0.0, 0.0))));
        let pos = target
            .map(|(_, p)| Point::from((p[0], p[1])))
            .unwrap_or_default();
        let serial = SERIAL_COUNTER.next_serial();
        let client = target.and_then(|(id, _)| self.client_of_surface(id));
        self.remember_serial(serial, client);
        t.motion(pos, focus, &tab, serial, time_ms);
    }

    pub(crate) fn tablet_tool_tip(&mut self, tool: TabletToolId, down: bool, time_ms: u32) {
        let Some((_, t)) = self.tablets.tools.get(&tool) else {
            return;
        };
        let t = t.clone();
        if down {
            let serial = SERIAL_COUNTER.next_serial();
            self.remember_serial(serial, None);
            t.tip_down(serial, time_ms);
        } else {
            t.tip_up(time_ms);
        }
    }

    pub(crate) fn tablet_tool_button(
        &mut self,
        tool: TabletToolId,
        button: u32,
        pressed: bool,
        time_ms: u32,
    ) {
        let Some((_, t)) = self.tablets.tools.get(&tool) else {
            return;
        };
        let t = t.clone();
        let state = if pressed {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        };
        t.button(button, state, SERIAL_COUNTER.next_serial(), time_ms);
    }

    pub(crate) fn tablet_tool_proximity_out(&mut self, tool: TabletToolId, time_ms: u32) {
        if let Some((_, t)) = self.tablets.tools.get(&tool) {
            t.clone().proximity_out(time_ms);
        }
    }
}

impl TabletSeatHandler for State {
    fn tablet_tool_image(&mut self, tool: &TabletToolDescriptor, image: CursorImageStatus) {
        let Some(id) = self
            .tablets
            .tools
            .iter()
            .find(|(_, (d, _))| d == tool)
            .map(|(id, _)| *id)
        else {
            return;
        };
        let image = match image {
            CursorImageStatus::Hidden => CursorImage::Hidden,
            CursorImageStatus::Named(icon) => CursorImage::Named(icon.name()),
            CursorImageStatus::Surface(s) => match State::id_of(&s) {
                Some(sid) => {
                    if let Some(r) = self.surfaces.get_mut(&sid) {
                        r.role = Some(Role::Cursor);
                    }
                    CursorImage::Surface(sid)
                }
                None => CursorImage::Hidden,
            },
        };
        self.emit(Event::TabletToolCursorChanged { tool: id, image });
    }
}
