use super::{Clipboard, State, lock};
use crate::state::caps_of;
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

impl State {
    fn offer_control_selection(&self, device: &Device) {
        let Some(types) = self.clipboard_types().filter(|_| !self.is_locked()) else {
            device.selection(None);
            return;
        };
        let Some(client) = device.client() else {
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
        caps_of(&client).automation.contains(Automation::CLIPBOARD)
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
        _: &Client,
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
                state.dd.controllers.push(device);
            }
            _ => {}
        }
    }
}

impl Dispatch<Device, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        device: &Device,
        request: device::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let device::Request::SetSelection { source } = request else {
            return;
        };
        if state.is_locked() {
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
            Clipboard::Control(source, types)
        } else {
            Clipboard::Empty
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
        _: &Client,
        _: &Offer,
        request: offer::Request,
        generation: &u64,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let offer::Request::Receive { mime_type, fd } = request
            && !state.is_locked()
        {
            state.clipboard_offer_receive(*generation, mime_type, fd);
        }
    }
}
