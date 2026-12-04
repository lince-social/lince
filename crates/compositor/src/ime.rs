//! Text entry: `zwp_text_input_v3` for programs, `zwp_input_method_v2` for the input method, and
//! native fields as a third party — the Stage plays the text-input side for Content's fields
//! (`02e` §10.2), so one input method serves programs and native fields alike.
//!
//! Served here rather than by Smithay: Smithay routes every input-method request to a program's
//! text-input object and keeps the input-method object private, so a native field could neither
//! activate the input method nor receive its text.
//!
//! The input method's keyboard grab receives the keys typed while a text field is active; keys it
//! passes back through `zwp_virtual_keyboard_v1` go to the focused program, or to the native field
//! as [`Event::NativeImeKey`].

use std::collections::HashMap;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::Mutex;

use smithay::input::keyboard::{Keycode, xkb};
use smithay::reexports::wayland_protocols::wp::text_input::zv3::server::{
    zwp_text_input_manager_v3::{self, ZwpTextInputManagerV3},
    zwp_text_input_v3::{self, ZwpTextInputV3},
};
use smithay::reexports::wayland_protocols_misc::zwp_input_method_v2::server::{
    zwp_input_method_keyboard_grab_v2::{self, ZwpInputMethodKeyboardGrabV2},
    zwp_input_method_manager_v2::{self, ZwpInputMethodManagerV2},
    zwp_input_method_v2::{self, ZwpInputMethodV2},
    zwp_input_popup_surface_v2::{self, ZwpInputPopupSurfaceV2},
};
use smithay::reexports::wayland_protocols_misc::zwp_virtual_keyboard_v1::server::{
    zwp_virtual_keyboard_manager_v1::{self, ZwpVirtualKeyboardManagerV1},
    zwp_virtual_keyboard_v1::{self, ZwpVirtualKeyboardV1},
};
use smithay::reexports::wayland_server::backend::{ClientId as WlClientId, ObjectId};
use smithay::reexports::wayland_server::protocol::wl_keyboard::{
    KeyState as WlKeyState, KeymapFormat,
};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};
use smithay::utils::SERIAL_COUNTER;

use crate::event::Event;
use crate::state::{State, caps_of};
use crate::surface::lock;
use crate::types::*;

/// What a program's text input carries, double-buffered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Fields {
    enabled: bool,
    surrounding: Option<(String, u32, u32)>,
    cause: u32,
    content: (u32, u32),
    cursor_rect: Option<Rect>,
}

/// User data of a `zwp_text_input_v3`.
#[derive(Default)]
pub(crate) struct TextInputData {
    pending: Mutex<Fields>,
    current: Mutex<Fields>,
    commits: Mutex<u32>,
}

/// Global data of the privileged managers.
pub(crate) struct Privileged;

/// Which text field the input method serves.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    Program(ZwpTextInputV3),
    Native,
}

/// What the input method asked for since its last commit.
#[derive(Default)]
struct ImPending {
    commit: Option<String>,
    preedit: Option<(String, i32, i32)>,
    delete: Option<(u32, u32)>,
}

/// A virtual keyboard's keymap and state.
struct Virtual {
    keymap: Option<(xkb::Keymap, xkb::State)>,
}

#[derive(Default)]
pub(crate) struct Ime {
    text_inputs: Vec<ZwpTextInputV3>,
    /// The surface whose program's text inputs were told `enter`.
    entered: Option<WlSurface>,
    active: Option<Target>,
    im: Option<ZwpInputMethodV2>,
    /// `done` events sent to the input method.
    dones: u32,
    pending: ImPending,
    pub(crate) grab: Option<ZwpInputMethodKeyboardGrabV2>,
    popups: Vec<(ZwpInputPopupSurfaceV2, SurfaceId)>,
    native: Option<TextFieldState>,
    virtuals: HashMap<ObjectId, Virtual>,
}

fn same_client(a: &impl Resource, b: &impl Resource) -> bool {
    a.id().same_client_as(&b.id())
}

impl State {
    /// The input method holds the keyboard for an active text field: keys for it go through
    /// [`State::forward_key`].
    pub(crate) fn ime_grabs_keys(&self) -> bool {
        self.ime.grab.is_some() && self.ime.active.is_some()
    }

    /// Sends a key to the input method's grab when it holds the keyboard; `false` otherwise.
    pub(crate) fn ime_take_key(&mut self, ev: &KeyEvent, time_ms: u32) -> bool {
        if !self.ime_grabs_keys() {
            return false;
        }
        let Some(grab) = self.ime.grab.clone() else {
            return false;
        };
        let state = if ev.pressed {
            WlKeyState::Pressed
        } else {
            WlKeyState::Released
        };
        if ev.mods_changed {
            let m = self.current_serialized_mods();
            grab.modifiers(
                SERIAL_COUNTER.next_serial().into(),
                m.depressed,
                m.latched,
                m.locked,
                m.layout_effective,
            );
        }
        grab.key(SERIAL_COUNTER.next_serial().into(), time_ms, ev.code, state);
        true
    }

    /// The keyboard went to `focus` (a program surface, or nothing — a native item or no one).
    pub(crate) fn ime_focus_changed(&mut self, focus: Option<WlSurface>) {
        if self.ime.entered == focus {
            return;
        }
        if let Some(old) = self.ime.entered.take() {
            if old.is_alive() {
                for ti in self
                    .ime
                    .text_inputs
                    .iter()
                    .filter(|t| same_client(*t, &old))
                {
                    ti.leave(&old);
                }
            }
            if matches!(&self.ime.active, Some(Target::Program(t)) if same_client(t, &old)) {
                self.ime_deactivate();
            }
        }
        if let Some(new) = &focus {
            for ti in self.ime.text_inputs.iter().filter(|t| same_client(*t, new)) {
                ti.enter(new);
            }
        }
        self.ime.entered = focus;
    }

    /// A native field gained or lost the text focus, or changed (the Stage plays text-input).
    pub(crate) fn set_native_text_field(&mut self, field: Option<TextFieldState>) {
        match field {
            Some(f) => {
                let was_active = self.ime.active == Some(Target::Native);
                if !was_active {
                    if matches!(self.ime.active, Some(Target::Program(_))) {
                        self.ime_deactivate();
                    }
                    self.ime.active = Some(Target::Native);
                    if let Some(im) = &self.ime.im {
                        im.activate();
                    }
                }
                let old = if was_active {
                    self.ime.native.clone()
                } else {
                    None
                };
                self.ime_send_state(
                    old.as_ref()
                        .map(|o| o.surrounding.as_ref().map(|(t, c, a)| (t.as_str(), *c, *a))),
                    f.surrounding.as_ref().map(|(t, c, a)| (t.as_str(), *c, *a)),
                    if f.changed_by_input_method { 0 } else { 1 },
                    (f.hint, f.purpose),
                );
                self.ime_set_rect(f.cursor_rect);
                self.ime.native = Some(f);
            }
            None => {
                if self.ime.active == Some(Target::Native) {
                    self.ime_deactivate();
                }
                self.ime.native = None;
            }
        }
    }

    fn ime_deactivate(&mut self) {
        self.ime.active = None;
        self.ime.pending = ImPending::default();
        if let Some(im) = &self.ime.im {
            im.deactivate();
            im.done();
            self.ime.dones += 1;
        }
    }

    /// Tells the input method the field's state, then `done`. `old` is what it was told before
    /// (`None`: it was just activated); a secret field sends no surrounding text (R10).
    fn ime_send_state(
        &mut self,
        old: Option<Option<(&str, u32, u32)>>,
        surrounding: Option<(&str, u32, u32)>,
        cause: u32,
        content: (u32, u32),
    ) {
        let Some(im) = self.ime.im.clone() else {
            return;
        };
        if old != Some(surrounding)
            && let Some((text, cursor, anchor)) = surrounding
        {
            im.surrounding_text(text.to_string(), cursor, anchor);
        }
        im.text_change_cause(match cause {
            0 => zwp_text_input_v3::ChangeCause::InputMethod,
            _ => zwp_text_input_v3::ChangeCause::Other,
        });
        if let (Ok(hint), Ok(purpose)) = (
            zwp_text_input_v3::ContentHint::from_bits(content.0).ok_or(()),
            zwp_text_input_v3::ContentPurpose::try_from(content.1),
        ) {
            im.content_type(hint, purpose);
        }
        im.done();
        self.ime.dones += 1;
    }

    fn ime_set_rect(&mut self, rect: Option<Rect>) {
        let Some(r) = rect else { return };
        for (popup, _) in &self.ime.popups {
            popup.text_input_rectangle(r.x, r.y, r.w, r.h);
        }
    }

    /// A program's text input committed its state.
    fn text_input_committed(&mut self, ti: &ZwpTextInputV3) {
        let Some(data) = ti.data::<TextInputData>() else {
            return;
        };
        let focused = self
            .ime
            .entered
            .as_ref()
            .is_some_and(|s| same_client(ti, s));
        let cur = lock(&data.current).clone();
        if !focused {
            return;
        }
        let is_active = self.ime.active.as_ref() == Some(&Target::Program(ti.clone()));
        if cur.enabled {
            if !is_active {
                if self.ime.active.is_some() {
                    self.ime_deactivate();
                }
                self.ime.active = Some(Target::Program(ti.clone()));
                if let Some(im) = &self.ime.im {
                    im.activate();
                }
                self.ime_send_state(
                    None,
                    cur.surrounding
                        .as_ref()
                        .map(|(t, c, a)| (t.as_str(), *c, *a)),
                    cur.cause,
                    cur.content,
                );
            } else {
                self.ime_send_state(
                    Some(None),
                    cur.surrounding
                        .as_ref()
                        .map(|(t, c, a)| (t.as_str(), *c, *a)),
                    cur.cause,
                    cur.content,
                );
            }
            if let Some(r) = cur.cursor_rect {
                self.ime_set_rect(Some(r));
                if let Some(id) = self.ime.entered.as_ref().and_then(State::id_of) {
                    self.emit(Event::TextInputCaret {
                        surface: id,
                        rect: r,
                    });
                }
            }
        } else if is_active {
            self.ime_deactivate();
        }
    }

    /// The input method committed: its update goes to the active field.
    fn input_method_committed(&mut self, serial: u32) {
        let pending = std::mem::take(&mut self.ime.pending);
        if serial != self.ime.dones {
            return;
        }
        match self.ime.active.clone() {
            Some(Target::Program(ti)) => {
                if let Some((text, b, e)) = pending.preedit {
                    ti.preedit_string(Some(text), b, e);
                }
                if let Some((before, after)) = pending.delete {
                    ti.delete_surrounding_text(before, after);
                }
                if let Some(text) = pending.commit {
                    ti.commit_string(Some(text));
                }
                let commits = ti
                    .data::<TextInputData>()
                    .map(|d| *lock(&d.commits))
                    .unwrap_or(0);
                ti.done(commits);
            }
            Some(Target::Native) => {
                self.emit(Event::NativeIme(ImeUpdate {
                    preedit: pending.preedit,
                    commit: pending.commit,
                    delete_surrounding: pending.delete,
                }));
            }
            None => {}
        }
    }

    /// A key the input method passed back through its virtual keyboard.
    fn virtual_key(&mut self, vk: &ZwpVirtualKeyboardV1, time: u32, key: u32, pressed: bool) {
        let native = self.ime.active == Some(Target::Native);
        if native {
            let Some(v) = self.ime.virtuals.get_mut(&vk.id()) else {
                return;
            };
            let Some((_, state)) = v.keymap.as_mut() else {
                return;
            };
            let code = xkb::Keycode::new(key + 8);
            let changed = state.update_key(
                code,
                if pressed {
                    xkb::KeyDirection::Down
                } else {
                    xkb::KeyDirection::Up
                },
            );
            let sym = state.key_get_one_sym(code);
            let text = state.key_get_utf8(code);
            let mods = Mods {
                ctrl: state.mod_name_is_active(xkb::MOD_NAME_CTRL, xkb::STATE_MODS_EFFECTIVE),
                alt: state.mod_name_is_active(xkb::MOD_NAME_ALT, xkb::STATE_MODS_EFFECTIVE),
                shift: state.mod_name_is_active(xkb::MOD_NAME_SHIFT, xkb::STATE_MODS_EFFECTIVE),
                logo: state.mod_name_is_active(xkb::MOD_NAME_LOGO, xkb::STATE_MODS_EFFECTIVE),
                caps_lock: state.mod_name_is_active(xkb::MOD_NAME_CAPS, xkb::STATE_MODS_EFFECTIVE),
                num_lock: state.mod_name_is_active(xkb::MOD_NAME_NUM, xkb::STATE_MODS_EFFECTIVE),
                ..Mods::default()
            };
            let utf8 = (!text.is_empty() && !text.chars().any(|c| c.is_control())).then_some(text);
            self.emit(Event::NativeImeKey(KeyEvent {
                code: key,
                pressed,
                keysym: sym.raw(),
                raw_keysym: sym.raw(),
                utf8,
                mods,
                mods_changed: changed != 0,
            }));
            return;
        }
        let Some(kb) = self.seat.get_keyboard() else {
            return;
        };
        let state = if pressed {
            smithay::backend::input::KeyState::Pressed
        } else {
            smithay::backend::input::KeyState::Released
        };
        let serial = SERIAL_COUNTER.next_serial();
        let client = self
            .effective_keyboard_focus()
            .and_then(|id| self.client_of_surface(id));
        self.remember_serial(serial, client);
        kb.input_forward(self, Keycode::new(key + 8), state, serial, time, true);
    }

    /// The keymap the input method's grab receives: the seat's layout, compiled once more.
    pub(crate) fn send_grab_keymap(&self, grab: &ZwpInputMethodKeyboardGrabV2) {
        let kb = &self.config.keyboard;
        let text = match &self.keymap_string {
            Some(t) => t.clone(),
            None => {
                let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
                let Some(keymap) = xkb::Keymap::new_from_names(
                    &ctx,
                    &kb.rules,
                    &kb.model,
                    &kb.layout,
                    &kb.variant,
                    kb.options.clone(),
                    xkb::KEYMAP_COMPILE_NO_FLAGS,
                ) else {
                    return;
                };
                keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1)
            }
        };
        let Ok(fd) = rustix::fs::memfd_create("lince-keymap", rustix::fs::MemfdFlags::CLOEXEC)
        else {
            return;
        };
        let mut bytes = text.into_bytes();
        bytes.push(0);
        if rustix::io::pwrite(&fd, &bytes, 0).is_err() {
            return;
        }
        grab.keymap(KeymapFormat::XkbV1, fd.as_fd(), bytes.len() as u32);
        grab.repeat_info(kb.repeat_rate, kb.repeat_delay_ms);
    }
}

fn read_keymap(fd: &OwnedFd, size: u32) -> Option<String> {
    let mut buf = vec![0u8; size as usize];
    let mut off = 0usize;
    while off < buf.len() {
        match rustix::io::pread(fd.as_fd(), &mut buf[off..], off as u64) {
            Ok(0) => break,
            Ok(n) => off += n,
            Err(_) => return None,
        }
    }
    buf.truncate(off);
    while buf.last() == Some(&0) {
        buf.pop();
    }
    String::from_utf8(buf).ok()
}

impl GlobalDispatch<ZwpTextInputManagerV3, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwpTextInputManagerV3>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}

impl Dispatch<ZwpTextInputManagerV3, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpTextInputManagerV3,
        request: zwp_text_input_manager_v3::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_text_input_manager_v3::Request::GetTextInput { id, .. } = request {
            let ti = init.init(id, TextInputData::default());
            if let Some(focus) = &state.ime.entered
                && same_client(&ti, focus)
            {
                ti.enter(focus);
            }
            state.ime.text_inputs.push(ti);
        }
    }
}

impl Dispatch<ZwpTextInputV3, TextInputData> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        ti: &ZwpTextInputV3,
        request: zwp_text_input_v3::Request,
        data: &TextInputData,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use zwp_text_input_v3::Request as R;
        match request {
            R::Enable => {
                *lock(&data.pending) = Fields {
                    enabled: true,
                    ..Fields::default()
                };
            }
            R::Disable => lock(&data.pending).enabled = false,
            R::SetSurroundingText {
                text,
                cursor,
                anchor,
            } => {
                lock(&data.pending).surrounding =
                    Some((text, cursor.max(0) as u32, anchor.max(0) as u32));
            }
            R::SetTextChangeCause { cause } => {
                lock(&data.pending).cause = match cause {
                    WEnum::Value(zwp_text_input_v3::ChangeCause::InputMethod) => 0,
                    _ => 1,
                };
            }
            R::SetContentType { hint, purpose } => {
                let h = match hint {
                    WEnum::Value(h) => h.bits(),
                    WEnum::Unknown(h) => h,
                };
                let p = match purpose {
                    WEnum::Value(p) => p as u32,
                    WEnum::Unknown(p) => p,
                };
                lock(&data.pending).content = (h, p);
            }
            R::SetCursorRectangle {
                x,
                y,
                width,
                height,
            } => {
                lock(&data.pending).cursor_rect = Some(Rect::new(x, y, width, height));
            }
            R::Commit => {
                let pending = lock(&data.pending).clone();
                *lock(&data.current) = pending;
                *lock(&data.commits) += 1;
                state.text_input_committed(ti);
            }
            R::Destroy => {}
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: WlClientId, ti: &ZwpTextInputV3, _: &TextInputData) {
        state.ime.text_inputs.retain(|t| t != ti);
        if state.ime.active.as_ref() == Some(&Target::Program(ti.clone())) {
            state.ime_deactivate();
        }
    }
}

impl GlobalDispatch<ZwpInputMethodManagerV2, Privileged> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwpInputMethodManagerV2>,
        _: &Privileged,
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }

    fn can_view(client: Client, _: &Privileged) -> bool {
        caps_of(&client).input_method
    }
}

impl Dispatch<ZwpInputMethodManagerV2, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpInputMethodManagerV2,
        request: zwp_input_method_manager_v2::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_input_method_manager_v2::Request::GetInputMethod { input_method, .. } = request {
            let im = init.init(input_method, ());
            if state.ime.im.as_ref().is_some_and(|i| i.is_alive()) {
                im.unavailable();
                return;
            }
            state.ime.im = Some(im.clone());
            state.ime.dones = 0;
            match state.ime.active.clone() {
                Some(Target::Native) => {
                    im.activate();
                    let f = state.ime.native.clone().unwrap_or_default();
                    state.ime_send_state(
                        None,
                        f.surrounding.as_ref().map(|(t, c, a)| (t.as_str(), *c, *a)),
                        if f.changed_by_input_method { 0 } else { 1 },
                        (f.hint, f.purpose),
                    );
                }
                Some(Target::Program(ti)) => {
                    im.activate();
                    let cur = ti
                        .data::<TextInputData>()
                        .map(|d| lock(&d.current).clone())
                        .unwrap_or_default();
                    state.ime_send_state(
                        None,
                        cur.surrounding
                            .as_ref()
                            .map(|(t, c, a)| (t.as_str(), *c, *a)),
                        cur.cause,
                        cur.content,
                    );
                }
                None => {}
            }
        }
    }
}

impl Dispatch<ZwpInputMethodV2, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        im: &ZwpInputMethodV2,
        request: zwp_input_method_v2::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use zwp_input_method_v2::Request as R;
        let ours = state.ime.im.as_ref() == Some(im);
        match request {
            R::CommitString { text } if ours => state.ime.pending.commit = Some(text),
            R::SetPreeditString {
                text,
                cursor_begin,
                cursor_end,
            } if ours => {
                state.ime.pending.preedit = Some((text, cursor_begin, cursor_end));
            }
            R::DeleteSurroundingText {
                before_length,
                after_length,
            } if ours => {
                state.ime.pending.delete = Some((before_length, after_length));
            }
            R::Commit { serial } if ours => state.input_method_committed(serial),
            R::GetInputPopupSurface { id, surface } => {
                let popup = init.init(id, ());
                if smithay::wayland::compositor::give_role(
                    &surface,
                    smithay::wayland::input_method::INPUT_POPUP_SURFACE_ROLE,
                )
                .is_err()
                {
                    im.post_error(0u32, "the surface already has a role");
                    return;
                }
                let Some(sid) = State::id_of(&surface) else {
                    return;
                };
                if let Some(r) = state.surfaces.get_mut(&sid) {
                    r.role = Some(Role::InputMethodPopup);
                }
                let rect = match &state.ime.active {
                    Some(Target::Program(ti)) => ti
                        .data::<TextInputData>()
                        .and_then(|d| lock(&d.current).cursor_rect),
                    Some(Target::Native) => state.ime.native.as_ref().and_then(|n| n.cursor_rect),
                    None => None,
                };
                if let Some(r) = rect {
                    popup.text_input_rectangle(r.x, r.y, r.w, r.h);
                }
                let parent = match &state.ime.active {
                    Some(Target::Program(_)) => state.ime.entered.as_ref().and_then(State::id_of),
                    _ => None,
                };
                state.ime.popups.push((popup, sid));
                state.emit(Event::InputMethodPopupCreated {
                    surface: sid,
                    parent,
                });
            }
            R::GrabKeyboard { keyboard } => {
                let grab = init.init(keyboard, ());
                if ours {
                    state.send_grab_keymap(&grab);
                    state.ime.grab = Some(grab);
                }
            }
            R::Destroy => {}
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: WlClientId, im: &ZwpInputMethodV2, _: &()) {
        if state.ime.im.as_ref() == Some(im) {
            state.ime.im = None;
            state.ime.grab = None;
            state.ime.pending = ImPending::default();
        }
    }
}

impl Dispatch<ZwpInputPopupSurfaceV2, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpInputPopupSurfaceV2,
        _: zwp_input_popup_surface_v2::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: WlClientId, popup: &ZwpInputPopupSurfaceV2, _: &()) {
        if let Some(pos) = state.ime.popups.iter().position(|(p, _)| p == popup) {
            let (_, sid) = state.ime.popups.remove(pos);
            state.emit(Event::InputMethodPopupDestroyed { surface: sid });
        }
    }
}

impl Dispatch<ZwpInputMethodKeyboardGrabV2, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpInputMethodKeyboardGrabV2,
        _: zwp_input_method_keyboard_grab_v2::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: WlClientId, grab: &ZwpInputMethodKeyboardGrabV2, _: &()) {
        if state.ime.grab.as_ref() == Some(grab) {
            state.ime.grab = None;
        }
    }
}

impl GlobalDispatch<ZwpVirtualKeyboardManagerV1, Privileged> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwpVirtualKeyboardManagerV1>,
        _: &Privileged,
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }

    fn can_view(client: Client, _: &Privileged) -> bool {
        caps_of(&client).input_method
    }
}

impl Dispatch<ZwpVirtualKeyboardManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpVirtualKeyboardManagerV1,
        request: zwp_virtual_keyboard_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_virtual_keyboard_manager_v1::Request::CreateVirtualKeyboard { id, .. } = request
        {
            let vk = init.init(id, ());
            state.ime.virtuals.insert(vk.id(), Virtual { keymap: None });
        }
    }
}

impl Dispatch<ZwpVirtualKeyboardV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        vk: &ZwpVirtualKeyboardV1,
        request: zwp_virtual_keyboard_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use zwp_virtual_keyboard_v1::Request as R;
        match request {
            R::Keymap { fd, size, .. } => {
                let compiled = read_keymap(&fd, size).and_then(|text| {
                    let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
                    xkb::Keymap::new_from_string(
                        &ctx,
                        text,
                        xkb::KEYMAP_FORMAT_TEXT_V1,
                        xkb::KEYMAP_COMPILE_NO_FLAGS,
                    )
                });
                if let Some(v) = state.ime.virtuals.get_mut(&vk.id()) {
                    v.keymap = compiled.map(|k| {
                        let s = xkb::State::new(&k);
                        (k, s)
                    });
                }
            }
            R::Key {
                time,
                key,
                state: s,
            } => {
                if state
                    .ime
                    .virtuals
                    .get(&vk.id())
                    .is_none_or(|v| v.keymap.is_none())
                {
                    vk.post_error(zwp_virtual_keyboard_v1::Error::NoKeymap, "no keymap set");
                    return;
                }
                state.virtual_key(vk, time, key, s == 1);
            }
            R::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
            } => {
                if let Some((_, st)) = state
                    .ime
                    .virtuals
                    .get_mut(&vk.id())
                    .and_then(|v| v.keymap.as_mut())
                {
                    st.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
                }
            }
            R::Destroy => {}
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: WlClientId, vk: &ZwpVirtualKeyboardV1, _: &()) {
        state.ime.virtuals.remove(&vk.id());
    }
}
