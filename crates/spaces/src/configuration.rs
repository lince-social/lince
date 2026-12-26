pub mod model;

use lince_content::lang::{Language, Token as Tr};
use lince_content::{
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind},
    runs::RunState,
    style::{LayoutStyle, Sizing, Visual},
    vocab::ItemId,
    world::{Builder, World},
};
use lince_controls::look;
use model::{MIB, Request, Snapshot};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Cell,
    Discovery,
    Storage,
    Contacts,
    Fiote,
    Map,
}

#[derive(Clone, Copy)]
enum Field {
    Name,
    Address,
    Minutes,
    Relays,
    Port,
    Budget,
    Proximity,
}

#[derive(Default)]
struct Input {
    text: RefCell<Arc<str>>,
    node: Cell<Option<NodeIdx>>,
}

impl Input {
    fn value(&self, w: &World) -> String {
        self.node
            .get()
            .and_then(|n| w.field_text(n))
            .map_or_else(|| self.text.borrow().to_string(), str::to_owned)
    }

    fn set(&self, w: &mut World, value: &str) {
        self.text.replace(value.into());
        if let Some(n) = self.node.get() {
            w.set_field_text(n, value);
        }
    }

    fn show(self: &Rc<Self>, w: &mut World, parent: NodeIdx, label: Tr, max: usize) {
        let text = self.text.borrow().clone();
        let n = crate::parts::field(w, parent, look::tr(label), &text, max);
        self.node.set(Some(n));
        let input = self.clone();
        w.on_cleanup(move |w| {
            if input.node.get() == Some(n) {
                if let Some(value) = w.field_text(n) {
                    input.text.replace(value.into());
                }
                input.node.set(None);
            }
        });
    }
}

pub struct Panel {
    item: ItemId,
    page: Signal<Page>,
    redraw: Signal<()>,
    status: Signal<Arc<str>>,
    snapshot: RefCell<Option<Arc<Snapshot>>>,
    inputs: [Rc<Input>; 7],
    discovery: Cell<[bool; 4]>,
    selected: RefCell<Option<String>>,
    trust: RefCell<String>,
    contact_page: Cell<usize>,
    pending: Cell<bool>,
    opened: Cell<bool>,
}

impl Panel {
    pub fn new(w: &mut World, item: ItemId) -> Rc<Self> {
        Rc::new(Self {
            item,
            page: w.signal(Page::Cell),
            redraw: w.signal(()),
            status: w.signal(look::tr(Tr::LoadingConfiguration).into()),
            snapshot: Default::default(),
            inputs: Default::default(),
            discovery: Cell::new([false, true, false, false]),
            selected: Default::default(),
            trust: RefCell::new("unknown".into()),
            contact_page: Cell::new(0),
            pending: Cell::new(false),
            opened: Cell::new(false),
        })
    }

    fn field(&self, f: Field) -> &Rc<Input> {
        &self.inputs[f as usize]
    }

    fn select(&self, w: &mut World, contact: &model::Contact) {
        self.selected.replace(Some(contact.uid.clone()));
        self.trust.replace(contact.trust.clone());
        self.field(Field::Proximity)
            .set(w, &contact.proximity.to_string());
    }

    fn update(&self, w: &mut World, snapshot: Arc<Snapshot>, request: &Request) {
        let all = matches!(request, Request::Refresh) || self.snapshot.borrow().is_none();
        if all || matches!(request, Request::Identity { .. }) {
            self.field(Field::Name).set(w, &snapshot.name);
            self.field(Field::Address).set(w, &snapshot.address);
        }
        if all || matches!(request, Request::FindLan | Request::Discovery { .. }) {
            self.discovery.set(snapshot.discovery);
            self.field(Field::Minutes)
                .set(w, &snapshot.minutes.to_string());
            self.field(Field::Relays).set(w, &snapshot.relays);
        }
        if all || matches!(request, Request::Port { .. }) {
            self.field(Field::Port).set(w, &snapshot.port.to_string());
        }
        if all || matches!(request, Request::Budget { .. }) {
            self.field(Field::Budget)
                .set(w, &(snapshot.storage.budget / MIB).to_string());
        }
        if all || matches!(request, Request::Contact { .. }) {
            let selected = self.selected.borrow().clone();
            if let Some(c) = snapshot
                .contacts
                .iter()
                .find(|c| Some(&c.uid) == selected.as_ref())
                .or(snapshot.contacts.first())
            {
                self.select(w, c);
            } else {
                self.selected.take();
            }
        }
        self.snapshot.replace(Some(snapshot));
        w.notify(self.redraw.id);
    }

    pub fn ready(&self, request: &Request) -> bool {
        !self.pending.get() && (matches!(request, Request::Refresh) || self.snapshot.borrow().is_some())
    }

    pub fn request(self: &Rc<Self>, w: &mut World, request: Request) {
        if self.pending.get() {
            w.set(self.status, look::tr(Tr::WaitForRequest).into());
            return;
        }
        if self.snapshot.borrow().is_none() && !matches!(request, Request::Refresh) {
            w.set(self.status, look::tr(Tr::LoadConfigurationFirst).into());
            return;
        }
        let Some(request) = crate::behavior::review(w, self.item, self, request) else { return };
        let body = match serde_json::to_string(&request) {
            Ok(body) => body,
            Err(e) => {
                w.set(self.status, e.to_string().into());
                return;
            }
        };
        let sent: [String; 7] = std::array::from_fn(|i| self.inputs[i].value(w));
        let selected = self.selected.borrow().clone();
        let trust = self.trust.borrow().clone();
        let discovery = self.discovery.get();
        let primary = w.cell_source(self.item).is_none();
        let issued_language = w.language();
        let id = w.run(Some(self.item), None, &format!("{}{body}", model::PREFIX));
        self.pending.set(true);
        w.set(self.status, look::tr(Tr::WaitForRequest).into());
        let panel = self.clone();
        w.on_run_end(id, move |w, state| {
            panel.pending.set(false);
            if !w.rt.signal_alive(panel.status.id) {
                return;
            }
            let status =
                if let Some(snapshot) = state.reply().and_then(|r| r.get::<Arc<Snapshot>>()) {
                    let later: [Option<String>; 7] = std::array::from_fn(|i| {
                        let text = panel.inputs[i].value(w);
                        (text != sent[i]).then_some(text)
                    });
                    let new_contact = panel.selected.borrow().clone();
                    let new_trust = panel.trust.borrow().clone();
                    let new_discovery = panel.discovery.get();
                    panel.update(w, snapshot.clone(), &request);
                    if selected != new_contact {
                        if let Some(c) = snapshot
                            .contacts
                            .iter()
                            .find(|c| Some(&c.uid) == new_contact.as_ref())
                        {
                            panel.select(w, c);
                        }
                    }
                    if new_trust != trust {
                        panel.trust.replace(new_trust);
                    }
                    if discovery != new_discovery {
                        panel.discovery.set(new_discovery);
                    }
                    for (input, draft) in panel.inputs.iter().zip(later) {
                        if let Some(value) = draft {
                            input.set(w, &value);
                        }
                    }
                    if primary
                        && w.items.contains_key(&panel.item)
                        && w.cell_source(panel.item).is_none()
                        && (matches!(&request, Request::Language { .. })
                            || w.language() == issued_language)
                        && let Some(language) = Language::from_tag(&snapshot.language)
                    {
                        w.set_language(language);
                    }
                    look::tr(Tr::LoadedSettings).into()
                } else if let RunState::Failed(reason) = state {
                    reason.clone()
                } else {
                    "Configuration request stopped".into()
                };
            w.set(panel.status, status);
        });
    }

    fn button(
        self: &Rc<Self>,
        w: &mut World,
        parent: NodeIdx,
        label: &str,
        f: impl Fn(&Rc<Self>, &mut World) -> Result<Request, &'static str> + 'static,
    ) {
        let this = self.clone();
        crate::parts::button(w, parent, label, false, move |w| match f(&this, w) {
            Ok(request) => this.request(w, request),
            Err(error) => {
                w.set(this.status, error.into());
            }
        });
    }

    fn cell(self: &Rc<Self>, w: &mut World, body: NodeIdx, snapshot: &Snapshot, local: bool) {
        look::label(w, body, look::LEAD, look::INK, look::tr(Tr::LocalIdentity));
        self.field(Field::Name).show(w, body, Tr::Name, 160);
        self.field(Field::Address)
            .show(w, body, Tr::DescriptiveAddress, 2048);
        self.button(w, body, look::tr(Tr::SaveIdentity), |s, w| {
            Ok(Request::Identity {
                name: s.field(Field::Name).value(w),
                address: s.field(Field::Address).value(w),
            })
        });
        if local {
            return;
        }
        look::label(
            w,
            body,
            look::LEAD,
            look::INK,
            look::tr(Tr::InterfaceLanguage),
        );
        let active = w.language();
        let current = format!("{} · {}", look::tr(Tr::ActiveLanguage), active.name());
        look::paragraph(w, body, crate::parts::CAPTION, look::INK, &current);
        let selected = Language::from_tag(&snapshot.language);
        let row = crate::parts::row(w, body);
        for lang in Language::ALL {
            let label = if selected == Some(lang) {
                format!("✓ {}", lang.name())
            } else {
                lang.name().to_owned()
            };
            self.button(w, row, &label, move |_, _| {
                Ok(Request::Language {
                    tag: lang.tag().into(),
                })
            });
        }
        look::paragraph(
            w,
            body,
            crate::parts::CAPTION,
            look::INK,
            look::tr(Tr::IthkuilFallback),
        );
    }

    fn discovery(self: &Rc<Self>, w: &mut World, body: NodeIdx, snapshot: &Snapshot) {
        look::paragraph(w, body, look::BODY, look::INK, look::tr(Tr::DiscoveryHelp));
        self.button(w, body, look::tr(Tr::FindLan), |_, _| Ok(Request::FindLan));
        look::paragraph(
            w,
            body,
            crate::parts::CAPTION,
            look::INK,
            look::tr(Tr::LanDuration),
        );
        let captions = [
            Tr::AdvertiseLan,
            Tr::InternetReachability,
            Tr::DirectConnections,
            Tr::UnknownConversations,
        ];
        for (i, caption) in captions.into_iter().enumerate() {
            let this = self.clone();
            let label = format!(
                "{} · {}",
                look::tr(caption),
                if self.discovery.get()[i] {
                    look::tr(Tr::On)
                } else {
                    look::tr(Tr::Off)
                }
            );
            crate::parts::button(w, body, &label, false, move |w| {
                let mut v = this.discovery.get();
                v[i] = !v[i];
                this.discovery.set(v);
                w.notify(this.redraw.id);
            });
        }
        self.field(Field::Minutes).show(w, body, Tr::LanMinutes, 10);
        self.field(Field::Relays).show(w, body, Tr::RelayUrls, 8192);
        self.button(w, body, look::tr(Tr::SaveDiscovery), |s, w| {
            Ok(Request::Discovery {
                enabled: s.discovery.get(),
                minutes: s
                    .field(Field::Minutes)
                    .value(w)
                    .trim()
                    .parse()
                    .map_err(|_| "Enter a non-negative whole number of minutes")?,
                relays: s.field(Field::Relays).value(w),
            })
        });
        look::paragraph(
            w,
            body,
            crate::parts::CAPTION,
            look::INK,
            look::tr(Tr::DiscoveryRestartHelp),
        );
        self.field(Field::Port).show(w, body, Tr::PeerPort, 5);
        self.button(w, body, look::tr(Tr::SavePeerPort), |s, w| {
            Ok(Request::Port {
                port: s
                    .field(Field::Port)
                    .value(w)
                    .trim()
                    .parse()
                    .map_err(|_| "Enter a port between 0 and 65535")?,
            })
        });
        look::paragraph(w, body, crate::parts::CAPTION, look::INK, &snapshot.network);
    }

    fn storage(self: &Rc<Self>, w: &mut World, body: NodeIdx, storage: &model::Storage) {
        self.field(Field::Budget).show(w, body, Tr::DiskBudget, 20);
        self.button(w, body, look::tr(Tr::SaveDiskBudget), |s, w| {
            let mib = s
                .field(Field::Budget)
                .value(w)
                .trim()
                .parse()
                .map_err(|_| "Enter a non-negative whole number of MiB")?;
            model::budget_bytes(mib)?;
            Ok(Request::Budget { mib })
        });
        let total = storage.total.map_or_else(
            || "Total directory size unavailable".into(),
            |n| format!("{:.1} MiB on disk in total", n as f64 / MIB as f64),
        );
        let share = if storage.budget == 0 {
            look::tr(Tr::Unlimited).to_owned()
        } else {
            format!("{:.1} MiB", (storage.budget / 100 * 5) as f64 / MIB as f64)
        };
        let usage = format!(
            "{total}\nDatabase: {:.1} MiB (kept)\nQuarantine payloads: {:.1} MiB · share: {share}\nMedia share: 70%\nFacade share: 25%\nThe budget applies to managed data; kept files can exceed it.",
            storage.database as f64 / MIB as f64,
            storage.quarantine as f64 / MIB as f64
        );
        look::paragraph(w, body, crate::parts::CAPTION, look::INK, &usage);
    }

    fn contacts(self: &Rc<Self>, w: &mut World, body: NodeIdx, snapshot: &Arc<Snapshot>) {
        if snapshot.contacts.is_empty() {
            look::label(w, body, look::BODY, look::INK, look::tr(Tr::NoContacts));
            return;
        }
        look::paragraph(
            w,
            body,
            crate::parts::CAPTION,
            look::INK,
            look::tr(Tr::SelectContactHelp),
        );
        const PER_PAGE: usize = 20;
        let last = (snapshot.contacts.len() - 1) / PER_PAGE;
        let current = self.contact_page.get().min(last);
        self.contact_page.set(current);
        if last > 0 {
            let row = crate::parts::row(w, body);
            for (label, page) in [
                (Tr::Previous, current.checked_sub(1)),
                (Tr::Next, (current < last).then_some(current + 1)),
            ] {
                if let Some(page) = page {
                    let panel = self.clone();
                    crate::parts::button(w, row, look::tr(label), false, move |w| {
                        panel.contact_page.set(page);
                        w.notify(panel.redraw.id);
                    });
                }
            }
            look::label(
                w,
                row,
                crate::parts::CAPTION,
                look::INK,
                &format!("{} / {}", current + 1, last + 1),
            );
        }
        for (i, contact) in snapshot
            .contacts
            .iter()
            .enumerate()
            .skip(current * PER_PAGE)
            .take(PER_PAGE)
        {
            let (this, list) = (self.clone(), snapshot.clone());
            crate::parts::button(w, body, &contact.name, false, move |w| {
                this.select(w, &list.contacts[i]);
                w.notify(this.redraw.id);
            });
        }
        let trust = self.trust.borrow().clone();
        let name = snapshot
            .contacts
            .iter()
            .find(|c| self.selected.borrow().as_ref() == Some(&c.uid))
            .map_or("", |c| c.name.as_str());
        look::label(w, body, look::BODY, look::INK, name);
        let row = crate::parts::row(w, body);
        for (tag, tr) in [
            ("unknown", Tr::Unknown),
            ("known", Tr::Known),
            ("blocked", Tr::Blocked),
        ] {
            let this = self.clone();
            let label = format!("{}{}", if tag == trust { "✓ " } else { "" }, look::tr(tr));
            crate::parts::button(w, row, &label, false, move |w| {
                this.trust.replace(tag.into());
                w.notify(this.redraw.id);
            });
        }
        self.field(Field::Proximity)
            .show(w, body, Tr::Proximity, 10);
        self.button(w, body, look::tr(Tr::SaveContact), |s, w| {
            Ok(Request::Contact {
                uid: s
                    .selected
                    .borrow()
                    .clone()
                    .ok_or("Choose a contact first")?,
                trust: s.trust.borrow().clone(),
                proximity: s
                    .field(Field::Proximity)
                    .value(w)
                    .trim()
                    .parse()
                    .map_err(|_| "Proximity must be a non-negative whole number")?,
            })
        });
    }

    pub fn builder(self: &Rc<Self>) -> Builder {
        self.settings(false)
    }

    pub fn organ_settings(self: &Rc<Self>) -> Builder {
        self.settings(true)
    }

    fn settings(self: &Rc<Self>, local: bool) -> Builder {
        let panel = self.clone();
        Rc::new(move |w, _, root| {
            let frame = if local {
                root
            } else {
                crate::parts::sand_frame(w, root, look::tr(Tr::Configuration))
            };
            let row = crate::parts::row(w, frame);
            for (page, tr) in [
                (Page::Cell, Tr::Cell),
                (Page::Discovery, Tr::Discovery),
                (Page::Storage, Tr::Storage),
                (Page::Contacts, Tr::Contacts),
            ] {
                if local && page == Page::Contacts {
                    continue;
                }
                let sig = panel.page;
                let tab = crate::parts::button(w, row, look::tr(tr), false, move |w| {
                    w.set(sig, page);
                });
                look::bind_button_selection(w, tab, move |w| w.get(sig) == page);
            }
            if !local && w.ext::<lince_component_hosts::MapSettings>().is_some() {
                let sig = panel.page;
                let tab = crate::parts::button(w, row, "Map Settings", false, move |w| {
                    w.set(sig, Page::Map)
                });
                look::bind_button_selection(w, tab, move |w| w.get(sig) == Page::Map);
            }
            if !local && w.ext::<lince_component_hosts::FioteAppearance>().is_some() {
                let sig = panel.page;
                let tab = crate::parts::button(w, row, "Fiote appearance", false, move |w| {
                    w.set(sig, Page::Fiote)
                });
                look::bind_button_selection(w, tab, move |w| w.get(sig) == Page::Fiote);
            }
            let feedback = look::row(w, frame, look::COLUMN_GAP);
            let status = panel.status;
            let n = w.bound_label(
                feedback,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(look::SMALL, look::MUTED),
                move |w| w.get(status),
            );
            panel.button(w, feedback, look::tr(Tr::Refresh), |_, _| {
                Ok(Request::Refresh)
            });
            let body = w.node(
                frame,
                NodeKind::Scroll,
                look::column_layout()
                    .h(Sizing::Fill(1.0))
                    .scroll_y()
                    .gap(8.0),
                Visual::NONE,
            );
            w.semantics(
                n,
                lince_content::rows::Semantics {
                    role: lince_content::rows::Role::Label,
                    name: Some(look::tr(Tr::Configuration).into()),
                    live: Some(lince_content::rows::Live::Polite),
                    ..Default::default()
                },
            );
            crate::behavior::mount(w, panel.item, frame, &panel);
            let this = panel.clone();
            w.effect(move |w| {
                let page = w.get(this.page);
                w.get(this.redraw);
                w.untrack(|w| {
                    let data = this.snapshot.borrow().clone();
                    let Some(data) = data else {
                        return;
                    };
                    if matches!(page, Page::Fiote | Page::Map) { return; }
                    let body = look::column(w, body, 8.);
                    w.part_key(body, "geist-authority");
                    match page {
                        Page::Cell => this.cell(w, body, &data, local),
                        Page::Discovery => this.discovery(w, body, &data),
                        Page::Storage => this.storage(w, body, &data.storage),
                        Page::Contacts => this.contacts(w, body, &data),
                        Page::Fiote | Page::Map => (),
                    }
                });
            });
            let page = panel.page;
            w.effect(move |w| match w.get(page) {
                Page::Map => {
                    if let Some(part) = w.ext::<lince_component_hosts::MapSettings>() {
                        (part.0)(w, body);
                    }
                }
                Page::Fiote => {
                    if let Some(part) = w.ext::<lince_component_hosts::FioteAppearance>() {
                        (part.0)(w, body);
                    }
                }
                Page::Storage => {
                    if let Some(part) = w.ext::<lince_component_hosts::OwnerBackup>() {
                        (part.0)(w, body);
                    }
                    if let Some(part) = w.ext::<lince_component_hosts::SyncControls>() {
                        (part.0)(w, body);
                    }
                }
                _ => (),
            });
            if !panel.opened.replace(true) {
                panel.request(w, Request::Refresh);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::model::*;
    #[test]
    fn budget_is_a_whole_number_of_mib_within_the_cells_byte_counter() {
        assert_eq!(budget_bytes(0), Ok(0));
        assert_eq!(budget_bytes(4), Ok(4 * MIB));
        assert!(budget_bytes(-1).is_err());
        assert!(budget_bytes(i64::MAX / MIB + 1).is_err());
    }
}
