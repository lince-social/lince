use super::{Clipboard, State, lock};
use crate::state::{ClientState, caps_of};
use crate::types::Automation;
use smithay::reexports::wayland_protocols::ext::data_control::v1::server::{
    ext_data_control_device_v1 as device, ext_data_control_manager_v1 as manager,
    ext_data_control_offer_v1 as offer, ext_data_control_source_v1 as source,
};
use smithay::reexports::wayland_server::backend::ClientId;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};
use std::sync::Mutex;

type Manager = manager::ExtDataControlManagerV1;
pub(super) type Device = device::ExtDataControlDeviceV1;
pub(crate) type Source = source::ExtDataControlSourceV1;
type Offer = offer::ExtDataControlOfferV1;
type MimeTypes = Mutex<Option<Vec<String>>>;

pub(crate) fn register(dh: &DisplayHandle) {
    dh.create_global::<State, Manager, _>(1, ());
}

fn controller(client: &Client) -> bool {
    caps_of(client).automation.contains(Automation::CLIPBOARD)
}

fn snapshot(client: &Client) -> Option<u64> {
    client.get_data::<ClientState>()?.clipboard_snapshot
}

fn plain_text(types: &[String]) -> bool {
    !types.is_empty()
        && types.iter().all(|mime| {
            matches!(mime.as_str(), "UTF8_STRING" | "STRING" | "TEXT")
                || mime.eq_ignore_ascii_case("text/plain")
                || mime.eq_ignore_ascii_case("text/plain;charset=utf-8")
        })
}

fn process_groups(pid: i32) -> Option<(i32, i32, i32)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let mut fields = stat.rsplit_once(") ")?.1.split_ascii_whitespace();
    let parent = fields.nth(1)?.parse().ok()?;
    let group = fields.next()?.parse().ok()?;
    let foreground = fields.nth(2)?.parse().ok()?;
    Some((parent, group, foreground))
}

fn foreground_child(
    mut pid: i32,
    owner: i32,
    lookup: impl Fn(i32) -> Option<(i32, i32, i32)>,
) -> bool {
    if owner <= 1 || owner == std::process::id() as i32 || owner == pid {
        return false;
    }
    for depth in 0..32 {
        if pid <= 1 {
            return false;
        }
        let Some((parent, group, foreground)) = lookup(pid) else {
            return false;
        };
        if depth == 0 && (group <= 0 || group != foreground) {
            return false;
        }
        if parent == owner {
            return true;
        }
        pid = parent;
    }
    false
}

impl State {
    fn focused_terminal_job(&self, pid: i32, uid: u32) -> bool {
        let Some(id) = self.effective_keyboard_focus() else {
            return false;
        };
        if self.is_x11_surface(id) || !self.toplevels.contains_key(&id) {
            return false;
        }
        let Some(owner) = self.wl(id).and_then(|s| s.client()) else {
            return false;
        };
        self.dd.focus.as_ref() == Some(&owner.id())
            && owner
                .get_credentials(&self.dh)
                .is_ok_and(|c| c.uid == uid && foreground_child(pid, c.pid, process_groups))
    }

    pub(crate) fn clipboard_snapshot(
        &self,
        stream: &std::os::unix::net::UnixStream,
    ) -> Option<u64> {
        if self.is_locked() {
            return None;
        }
        let peer = rustix::net::sockopt::socket_peercred(stream).ok()?;
        self.focused_terminal_job(peer.pid.as_raw_pid(), peer.uid.as_raw())
            .then_some(self.dd.snapshot_epoch)
    }

    fn current_snapshot(&self, epoch: Option<u64>) -> bool {
        !self.is_locked() && epoch == Some(self.dd.snapshot_epoch)
    }

    fn can_use_control(&self, client: &Client) -> bool {
        if controller(client) {
            return !self.is_locked();
        }
        self.current_snapshot(snapshot(client))
            && client
                .get_credentials(&self.dh)
                .is_ok_and(|c| self.focused_terminal_job(c.pid, c.uid))
    }

    fn offer_control_selection(&self, device: &Device) {
        let Some(client) = device.client() else {
            return;
        };
        let Some(types) = self
            .clipboard_types()
            .filter(|_| self.can_use_control(&client))
        else {
            device.selection(None);
            return;
        };
        let Ok(offer) =
            client.create_resource::<Offer, u64, State>(&self.dh, 1, self.dd.generation)
        else {
            return;
        };
        device.data_offer(&offer);
        for mime in types {
            offer.offer(mime);
        }
        device.selection(Some(&offer));
    }

    pub(crate) fn publish_control_selection(&self) {
        if !self.is_locked() {
            for device in &self.dd.controllers {
                self.offer_control_selection(device);
            }
        }
    }
}

impl GlobalDispatch<Manager, ()> for State {
    fn can_view(client: Client, _: &()) -> bool {
        controller(&client) || snapshot(&client).is_some()
    }

    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<Manager>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}

impl Dispatch<Manager, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &Manager,
        request: manager::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            manager::Request::CreateDataSource { id } => {
                init.init(id, MimeTypes::new(Some(Vec::new())));
            }
            manager::Request::GetDataDevice { id, .. } => {
                let device = init.init(id, ());
                state.offer_control_selection(&device);
                if controller(client) {
                    state.dd.controllers.push(device);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<Device, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        device: &Device,
        request: device::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let device::Request::SetSelection { source } = request else {
            return;
        };
        if !state.can_use_control(client) {
            if let Some(source) = source {
                source.cancelled();
            }
            return;
        }
        let selection = if let Some(source) = source {
            let Some(types) = source.data::<MimeTypes>().and_then(|m| lock(m).take()) else {
                device.post_error(device::Error::UsedSource, "data source already used");
                return;
            };
            if !controller(client) && !plain_text(&types) {
                source.cancelled();
                return;
            }
            Clipboard::Control(source, types)
        } else if controller(client) {
            Clipboard::Empty
        } else {
            return;
        };
        state.set_clipboard(selection, true);
    }

    fn destroyed(state: &mut Self, _: ClientId, device: &Device, _: &()) {
        state.dd.controllers.retain(|d| d != device);
    }
}

impl Dispatch<Source, MimeTypes> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        source: &Source,
        request: source::Request,
        types: &MimeTypes,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let source::Request::Offer { mime_type } = request {
            let mut types = lock(types);
            let Some(types) = types.as_mut() else {
                source.post_error(source::Error::InvalidOffer, "data source already used");
                return;
            };
            if !types.contains(&mime_type) {
                types.push(mime_type);
            }
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, source: &Source, _: &MimeTypes) {
        if matches!(&state.dd.clipboard, Clipboard::Control(s, _) if s == source) {
            state.dd.clipboard = Clipboard::Empty;
            state.set_clipboard(Clipboard::Empty, true);
        }
    }
}

impl Dispatch<Offer, u64> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &Offer,
        request: offer::Request,
        generation: &u64,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let offer::Request::Receive { mime_type, fd } = request
            && state.can_use_control(client)
        {
            state.clipboard_offer_receive(*generation, mime_type, fd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::LockState;
    use crate::{Compositor, Config};

    #[test]
    fn only_a_foreground_terminal_job_can_use_the_clipboard_for_its_own_window() {
        let terminal = i32::MAX;
        let processes = |pid| match pid {
            10 => Some((terminal, 10, 11)),
            11 => Some((10, 11, 11)),
            12 => Some((11, 11, 11)),
            13 => Some((10, 13, -1)),
            14 => Some((1, 14, 14)),
            _ => None,
        };
        assert!(foreground_child(11, terminal, processes));
        assert!(foreground_child(12, terminal, processes));
        for unrelated in [10, 13, 14, 15, terminal] {
            assert!(!foreground_child(unrelated, terminal, processes));
        }
        assert!(!foreground_child(11, 1, processes));
        assert!(!foreground_child(11, std::process::id() as i32, processes));
    }

    #[test]
    fn a_terminal_connection_cannot_follow_new_selections_focus_or_lock() {
        let mut comp = Compositor::new(Config::default()).unwrap();
        let state = &mut comp.state;
        state.set_clipboard(Clipboard::Native(vec!["image/png".into()]), false);
        let snapshot = Some(state.dd.snapshot_epoch);
        assert!(state.current_snapshot(snapshot));
        assert!(!state.current_snapshot(None));
        state.set_clipboard(Clipboard::Native(vec!["text/plain".into()]), false);
        assert!(!state.current_snapshot(snapshot));
        let next = Some(state.dd.snapshot_epoch);
        state.clipboard_focus_changed(None);
        assert!(!state.current_snapshot(next));
        let last = Some(state.dd.snapshot_epoch);
        state.lock = LockState::Locked;
        assert!(!state.current_snapshot(last));
    }
}
