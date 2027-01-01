mod browser;
mod character;
pub(crate) mod login;
use crate::{
    adapter::rows::Interner,
    adding::{NewItem, new_placement},
    store,
};
use lince_content::{reactive::RtExt, vocab::ItemId, world::World};
use lince_fiote_castle::session::Panel;
use lince_scene::{Content, Pid, SceneOp, Text, Value};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::Path,
    rc::{Rc, Weak},
    sync::{Arc, Mutex, PoisonError},
};
pub const KIND: &str = "fiote.dashboard";
const SIZE: [f32; 2] = [880., 660.];
const COMPACT: [f32; 2] = [420., 520.];
pub const ENTRY: store::Entry = store::Entry {
    kind: KIND,
    name: "Xeno",
    description: "Follow threads, manage Organs and Actors, configure AI and control access.",
    size: SIZE,
    group: lince_workspace::model::StoreGroup::Castles,
};
pub const COMPONENTS: store::ComponentKinds = store::ComponentKinds {
    is_kind: |s| s == KIND,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "fiote.seeded",
    seed_ops: |pid, _| {
        vec![SceneOp::Setting {
            pid,
            key: "fiote.seeded".into(),
            value: Some(Value::Bool(true)),
        }]
    },
};
fn fields(record: &str, thread: &str) -> crate::saving::Settings {
    vec![
        ("fiote.record".into(), Value::Text(record.into())),
        ("fiote.thread".into(), Value::Text(thread.into())),
    ]
}
pub fn restore_colors(w: &mut World, item: ItemId, saved: &[(Text, Value)]) {
    let Some(colors) = saved.iter().find_map(|(key, value)| match value {
        Value::Text(s) if &**key == "fiote.colors" => {
            serde_json::from_str::<lince_fiote_castle::character::Palette>(s).ok()
        }
        _ => None,
    }) else {
        return;
    };
    if let Some(c) = w.ext::<lince_fiote_castle::character::Character>() {
        let local = c.local(w, item);
        w.set(local, Some(colors));
    }
}
fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    saved: &[(Text, Value)],
    pid: Pid,
    _: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    let text = |name: &str| {
        saved
            .iter()
            .find_map(|(k, v)| match v {
                Value::Text(s) if &**k == name => Some(s.as_ref()),
                _ => None,
            })
            .unwrap_or("")
    };
    let compact = saved
        .iter()
        .any(|(k, v)| &**k == "fiote.compact" && matches!(v, Value::Bool(true)));
    let view = if text("fiote.record").is_empty() {
        pid.to_string()
    } else {
        text("fiote.record").to_owned()
    };
    let scope = w.kept_scope(item);
    let panel = w.within(scope, |w| {
        Panel::new(
            w,
            item,
            text("fiote.record"),
            text("fiote.thread"),
            if text("fiote.view").is_empty() {
                &view
            } else {
                text("fiote.view")
            },
        )
    });
    panel.restore(
        w,
        text("fiote.source"),
        text("fiote.thread_source"),
        compact,
        text("fiote.defaults"),
    );
    match text("fiote.open") {
        "general"=>panel.open_general(w),
        "roles"=>panel.open_roles(w),
        "voice" => panel.open_voice(w),
        "account" => panel.open_account(w),
        "new" if text("fiote.thread").is_empty() => panel.open_new(w),
        "focus" => panel.focus_composer(),
        _ => (),
    }
    if let Some(castles) = w.ext::<Castles>() {
        let mut open = castles.0.borrow_mut();
        open.retain(|_, p| p.strong_count() > 0);
        open.insert(item, Rc::downgrade(&panel));
    }
    if let Some(pairs) = w.ext::<Pairs>() {
        let mut pairs = pairs.0.borrow_mut();
        pairs.retain(|_, id| *id != item);
        if !text("fiote.lynx").is_empty() {
            pairs.insert(text("fiote.lynx").into(), item);
        }
    }
    w.add_item(item, title, panel.builder());
    crate::saving::watch_with_initial(
        w,
        item,
        pid,
        saved,
        &["fiote.open", "fiote.view"],
        Rc::new(move |w, _| {
            let (r, t) = panel.target();
            let (origin, source, compact, defaults) = panel.kept(w);
            let mut saved = fields(&r, &t);
            if let Some(link) = linked_lynx(w, item) {
                saved.push(("fiote.lynx".into(), Value::Text(link.into())));
            }
            saved.push(("fiote.view".into(), Value::Text(panel.view_id().into())));
            saved.push(("fiote.source".into(), Value::Text(origin.into())));
            saved.push(("fiote.thread_source".into(), Value::Text(source.into())));
            saved.push(("fiote.compact".into(), Value::Bool(compact)));
            saved.push(("fiote.defaults".into(), Value::Text(defaults.into())));
            saved.push(("fiote.open".into(), Value::Text("".into())));
            saved
        }),
    );
    true
}
#[derive(Default)]
struct Pairs(RefCell<HashMap<String, ItemId>>);

pub(crate) fn partner(w: &World, at: ItemId, pid: Pid) -> Option<(ItemId, Rc<Panel>)> {
    let id = w
        .ext::<Pairs>()?
        .0
        .borrow()
        .get(&pid.to_string())
        .copied()?;
    if !w.items.contains_key(&id) || w.is_inert(id) || w.cell_source(id) != w.cell_source(at) {
        return None;
    }
    Some((id, castle(w, id)?))
}

fn linked_lynx(w: &World, item: ItemId) -> Option<String> {
    w.ext::<Pairs>()?
        .0
        .borrow()
        .iter()
        .find_map(|(link, &id)| (item == id).then(|| link.clone()))
}

pub(crate) fn beside(
    w: &mut World,
    at: ItemId,
    pid: Pid,
    who: Option<&lince_fiote_castle::session::Companion>,
    voice: bool,
) {
    if w.is_inert(at) {
        return;
    }
    let link = pid.to_string();
    if let Some((id, existing)) = partner(w, at, pid) {
        if voice {
            existing.open_voice(w);
        } else if let Some(who) = who {
            existing.return_to(w, &who.source, &who.thread);
        }
        lince_workspace::edit::show_item(w, id);
        return;
    }
    let mut settings = who.map_or_else(|| fields("", ""), |who| fields(&who.fiote, &who.thread));
    settings.push(("fiote.lynx".into(), Value::Text(link.into())));
    if let Some(who) = who {
        for key in ["fiote.source", "fiote.thread_source"] {
            settings.push((key.into(), Value::Text(who.source.as_str().into())));
        }
    }
    settings.push((
        "fiote.open".into(),
        Value::Text(
            if voice {
                "voice"
            } else if who.is_some() {
                "focus"
            } else {
                "new"
            }
            .into(),
        ),
    ));
    if let Some(source) = w.cell_source(at).cloned() {
        settings.push((crate::practice::KEY.into(), Value::Text(source)));
    }
    let (mut items, group) = placed("Xeno", settings);
    let from = w.untrack(|w| w.item_size(at));
    let dx = f64::from(from[0] + SIZE[0]) / 2. + BESIDE;
    for item in &mut items {
        item.placement.pos.offset[0] = dx;
    }
    if !store::add_grouped_near(w, items, vec![group], at) {
        w.notices
            .push("Could not open Xeno in this workspace".into());
    }
}
struct Castles(RefCell<HashMap<ItemId, Weak<Panel>>>);
fn castle(w: &World, item: ItemId) -> Option<Rc<Panel>> {
    w.ext::<Castles>()?.0.borrow().get(&item)?.upgrade()
}
struct CastleAgent {
    item: ItemId,
    panel: Rc<Panel>,
    source: Option<Text>,
    uids: Arc<Mutex<Interner>>,
}
fn waits(
    panel: &Panel,
    uids: &Mutex<Interner>,
    w: &mut World,
    message: lince_content::bus::RecordId,
) -> String {
    let uid = uids
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .uid(message)
        .cloned();
    uid.map_or_else(String::new, |uid| panel.waits(w, &uid))
}
impl lince_boards::threads::ThreadAgent for CastleAgent {
    fn allow_send(
        &self,
        w: &mut World,
        text: &str,
        links: &[lince_boards::threads::mentions::Link],
    ) -> bool {
        if self.source.is_some() {
            return true;
        }
        let body = {
            let uids = self.uids.lock().unwrap_or_else(PoisonError::into_inner);
            lince_boards::threads::mentions::encode(text, links, |id| {
                uids.uid(id).map(ToString::to_string)
            })
        };
        self.panel.allow_send(w, &body)
    }
    fn workspace_turn(&self, w: &mut World, stop: bool) {
        if self.source.is_none() {
            crate::canvas_host::desk::turn(w, self.panel.target(), stop, Some(self.item));
        }
    }
    fn watch(&self, _: &mut World) {}
    fn controls(&self, _: &mut World, _: lince_content::rows::NodeIdx) {}
    fn commands(&self, w: &mut World) -> Vec<(String, String, String, String)> {
        self.panel.commands(w)
    }
    fn account(&self, w: &mut World) {
        self.panel.open_account(w);
    }
    fn connect(&self, w: &mut World) {
        self.panel.connect_provider(w);
    }
    fn stop_all(&self, w: &mut World) {
        self.panel.stop_all(w);
    }
    fn writing(&self, w: &mut World, writing: bool) {
        self.panel.writing(w, writing);
    }
    fn stop(&self, w: &mut World, parent: lince_content::rows::NodeIdx) -> bool {
        self.panel.stop_button(w, parent);
        true
    }
    fn asking(&self, w: &mut World, parent: lince_content::rows::NodeIdx) {
        use crate::canvas_host::desk::{Controls, controls};
        let thread = self.panel.target().1;
        let held = thread.clone();
        let local = self.source.is_none();
        let near = w.rows.item[parent as usize];
        self.panel.workspace_controls(Rc::new(move |w, n| {
            if local {
                controls(w, n, held.clone(), Controls::Held(near));
            }
        }));
        self.panel.asking(w, parent, move |w, n| {
            if local {
                controls(w, n, thread, Controls::Requests);
            }
        });
    }
    fn mentions(&self, w: &mut World, names: Vec<String>) {
        self.panel.mentions(w, names);
    }
    fn tools(&self, w: &mut World, parent: lince_content::rows::NodeIdx) {
        if self.source.is_none() {
            self.panel.message_tools(w, parent);
        }
    }
    fn when(&self, at: &str) -> String {
        self.panel.when(at)
    }
    fn is_local_person(&self, w: &mut World, participant: &str) -> bool {
        self.panel.is_local_person(w, participant)
    }
    fn preview(&self, w: &mut World, message: lince_content::bus::RecordId) -> Option<Arc<str>> {
        let uid = self
            .uids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .uid(message)
            .cloned()?;
        self.panel.preview(w, &uid)
    }
    fn waits(&self, w: &mut World, message: lince_content::bus::RecordId) -> String {
        waits(&self.panel, &self.uids, w, message)
    }
    fn activity(&self, w: &mut World, parent: lince_content::rows::NodeIdx) {
        self.panel.activity_line(w, parent);
    }
    fn author_link(&self,w:&mut World,node:lince_content::rows::NodeIdx,id:&str,name:&str){
        self.panel.author_link(w,node,id,name);
    }
    fn face(&self, w: &mut World, parent: lince_content::rows::NodeIdx,id:&str, author: &str, size: f32) {
        self.panel.author_face(w, parent,id,author, size);
    }
}
struct ThreadAgent {
    panel: Rc<Panel>,
    source: Option<Text>,
    uids: Arc<Mutex<Interner>>,
}
impl lince_boards::threads::ThreadAgent for ThreadAgent {
    fn workspace_turn(&self, w: &mut World, stop: bool) {
        if self.source.is_none() {
            crate::canvas_host::desk::turn(w, self.panel.target(), stop, None);
        }
    }
    fn workspace_access(&self, w: &mut World, parent: lince_content::rows::NodeIdx) {
        if self.source.is_none() {
            use crate::canvas_host::desk::{Controls, controls};
            controls(w, parent, self.panel.target().1, Controls::All);
        }
    }
    fn watch(&self, w: &mut World) {
        self.panel.watch(w);
    }
    fn controls(&self, w: &mut World, parent: lince_content::rows::NodeIdx) {
        self.panel.thread_controls(w, parent);
    }
    fn commands(&self, w: &mut World) -> Vec<(String, String, String, String)> {
        self.panel.commands(w)
    }
    fn account(&self, w: &mut World) {
        let (record, thread) = self.panel.target();
        open(w, &record, &thread, self.source.as_ref(), true);
    }
    fn stop_all(&self, w: &mut World) {
        self.panel.stop_all(w);
    }
    fn writing(&self, w: &mut World, writing: bool) {
        self.panel.writing(w, writing);
    }
    fn preview(&self, w: &mut World, message: lince_content::bus::RecordId) -> Option<Arc<str>> {
        let uid = self
            .uids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .uid(message)
            .cloned()?;
        self.panel.preview(w, &uid)
    }
    fn waits(&self, w: &mut World, message: lince_content::bus::RecordId) -> String {
        waits(&self.panel, &self.uids, w, message)
    }
}
pub(crate) fn placed(
    title: &str,
    settings: crate::saving::Settings,
) -> (Vec<NewItem>, lince_scene::Group) {
    placed_at(title, settings, SIZE)
}
fn placed_at(
    title: &str,
    settings: crate::saving::Settings,
    size: [f32; 2],
) -> (Vec<NewItem>, lince_scene::Group) {
    use lince_workspace::areas::{Outline, Spec};
    let group = lince_scene::Group {
        pid: Pid::generate(),
        parent: None,
        name: Some(ENTRY.name.into()),
        orientation: None,
    };
    let mut spec = Spec::new(Outline::Square);
    spec.name = ENTRY.name.into();
    let mut area = new_placement(Content::Area, [0., 0.], size, ENTRY.name);
    area.summary.colour = 0;
    area.group = Some(group.pid);
    let record = crate::areas::record_of(area.pid, &spec, size);
    let mut castle = new_placement(Content::Native { kind: KIND.into() }, [0., 0.], size, title);
    castle.group = Some(group.pid);
    let items = vec![
        NewItem {
            placement: area,
            area: Some(record),
            settings: crate::areas::settings_of(&spec),
        },
        NewItem {
            placement: castle,
            area: None,
            settings,
        },
    ];
    (items, group)
}
pub(crate) fn configure(w:&mut World,organ:bool){
    let settings=vec![("fiote.open".into(),Value::Text(if organ{"general"}else{"roles"}.into()))];
    let (items,group)=placed(ENTRY.name,settings);
    store::add_grouped(w,items,vec![group],None);
}

pub(crate) fn open(
    w: &mut World,
    record: &str,
    thread: &str,
    source: Option<&Text>,
    account: bool,
) {
    let mut settings = fields(record, thread);
    if account {
        settings.push(("fiote.open".into(), Value::Text("account".into())));
    }
    if let Some(cell) = source {
        settings.push((crate::practice::KEY.into(), Value::Text(cell.clone())));
    }
    let (items, group) = placed(ENTRY.name, settings);
    store::add_grouped(w, items, vec![group], None);
}
fn open_new(w: &mut World, source: &str, cell: Option<&Text>) {
    let mut settings = fields("", "");
    settings.push(("fiote.open".into(), Value::Text("new".into())));
    settings.push(("fiote.source".into(), Value::Text(source.into())));
    if let Some(cell) = cell {
        settings.push((crate::practice::KEY.into(), Value::Text(cell.clone())));
    }
    let (items, group) = placed(ENTRY.name, settings);
    store::add_grouped(w, items, vec![group], None);
}
fn manifest(w: &mut World, at: ItemId, who: lince_fiote_castle::session::Companion) {
    if !nucleus::valid_uid(&who.fiote, "r")
        || !nucleus::valid_uid(&who.thread, "r")
        || w.is_inert(at)
    {
        w.notices
            .push("Open a local conversation with a Fiote first".into());
        return;
    }
    if let Some(link) = linked_lynx(w, at)
        && crate::lynx::connect(w, at, &link, &who)
    {
        return;
    }
    let mut settings = crate::lynx::binding(&who);
    if let Some(cell) = w.cell_source(at).cloned() {
        settings.push((crate::practice::KEY.into(), Value::Text(cell)));
    }
    let lynx = &crate::lynx::ENTRY;
    let from = w.untrack(|w| w.item_size(at));
    let dx = f64::from(from[0] + lynx.size[0]) / 2. + BESIDE;
    let placement = new_placement(
        Content::Native {
            kind: lynx.kind.into(),
        },
        [dx, 0.],
        lynx.size,
        &format!("Lynx · {}", who.name),
    );
    let link = placement.pid.to_string();
    let resident = NewItem {
        placement,
        area: None,
        settings,
    };
    if store::add_grouped_near(w, vec![resident], vec![], at) {
        if let Some(pairs) = w.ext::<Pairs>() {
            let mut pairs = pairs.0.borrow_mut();
            pairs.retain(|_, id| *id != at);
            pairs.insert(link, at);
        }
    } else {
        w.notices
            .push("Could not place the Lynx in this workspace".into());
    }
}
fn place(w: &mut World, at: ItemId, place: lince_fiote_castle::session::Place) {
    let mut settings = fields(&place.record, &place.thread);
    for name in ["fiote.source", "fiote.thread_source"] {
        settings.push((name.into(), Value::Text(place.source.as_str().into())));
    }
    if place.compact {
        settings.push(("fiote.compact".into(), Value::Bool(true)));
    } else if !place.thread.is_empty() {
        settings.push(("fiote.open".into(), Value::Text("focus".into())));
    }
    if let Some(cell) = w.cell_source(at).cloned() {
        settings.push((crate::practice::KEY.into(), Value::Text(cell)));
    }
    let size = if place.compact { COMPACT } else { SIZE };
    let (mut items, group) = placed_at(ENTRY.name, settings, size);
    let from = w.untrack(|w| w.item_size(at));
    let dx = f64::from(from[0] + size[0]) / 2. + BESIDE;
    for item in &mut items {
        item.placement.pos.offset[0] = dx;
        item.placement.pos.offset[1] = 0.;
    }
    store::add_grouped_near(w, items, vec![group], at);
}
const BESIDE: f64 = 24.;
const FACE_BYTES: u64 = 1 << 20;

fn resting_lynx(w: &mut World, parent: lince_content::rows::NodeIdx) {
    use lince_components::lynx::{Frame, Painter};
    use lince_content::{
        image::ImageFit,
        rows::NodeKind,
        style::{Align, LayoutStyle, Sizing, Visual},
    };
    use std::sync::OnceLock;
    const SIDE: usize = 448;
    const SIZE: [u32; 2] = [SIDE as u32; 2];
    static POSES: [OnceLock<Arc<[u8]>>; 2] = [const { OnceLock::new() }; 2];
    let centre = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .clip()
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    let lying = w.signal(false);
    let key = w.image_canvas(SIZE);
    let image = w.image(
        centre,
        LayoutStyle::default().fixed(180., 180.),
        Visual::NONE,
        key,
        ImageFit::Contain,
    );
    lince_controls::look::make_button(w, image, Some("Lynx".into()), move |w| {
        let next = !w.peek(lying).unwrap_or_default();
        w.set(lying, next);
    });
    let item = w.rows.item[image as usize];
    w.effect(move |w| {
        let lie = w.get(lying);
        let rgba = POSES[usize::from(lie)].get_or_init(|| {
            let mut pixels = vec![0; SIDE * SIDE * 4];
            Painter::default().draw(Frame::resting(lie), SIDE, &mut pixels);
            pixels.into()
        });
        let [width, height] = w.item_size(item);
        let edge = (height * if lie { 0.40 } else { 0.30 })
            .min(width * 0.4)
            .min(if lie { 300. } else { 210. });
        w.set_layout(image, LayoutStyle::default().fixed(edge, edge));
        w.set_image_pixels(key, SIZE, rgba.clone());
    });
}

fn picture() -> impl Fn(&mut World, &str) -> Option<lince_content::image::ImageKey> {
    use std::io::Read;
    let read: RefCell<HashMap<String, lince_content::image::ImageKey>> = RefCell::default();
    move |w: &mut World, path: &str| {
        if let Some(key) = read.borrow().get(path) {
            return Some(*key);
        }
        let file = Path::new(path);
        if !file.is_absolute() || !std::fs::metadata(file).is_ok_and(|m| m.is_file()) {
            return None;
        }
        let mut bytes = Vec::new();
        std::fs::File::open(file)
            .ok()?
            .take(FACE_BYTES + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 > FACE_BYTES {
            return None;
        }
        let key = w.image_from_bytes(Arc::from(bytes));
        read.borrow_mut().insert(path.to_owned(), key);
        Some(key)
    }
}

#[derive(Clone)]
pub(crate) struct BrowserDisplay(pub String, pub Option<u32>);

fn browser_command(
    display: Option<&BrowserDisplay>,
    program: &str,
    args: &[String],
) -> std::process::Command {
    use std::process::{Command, Stdio};
    let mut command = if let Some(BrowserDisplay(socket, x)) = display {
        crate::launch::direct(program, args, None, socket, *x)
    } else {
        let mut command = Command::new(program);
        command.args(args).env_remove("LD_LIBRARY_PATH");
        lince_stage::gpu::driver_env::remove_from(&mut command);
        command
    };
    #[cfg(target_os = "linux")]
    for key in [
        "LD_LIBRARY_PATH",
        "GBM_BACKENDS_PATH",
        "__EGL_VENDOR_LIBRARY_DIRS",
    ] {
        let saved = format!("LINCE_HOST_{key}");
        if let Some(value) = std::env::var_os(&saved) {
            use std::os::unix::ffi::OsStrExt;
            command.env_remove(saved);
            match value.as_bytes() {
                b"0" => {
                    command.env_remove(key);
                }
                [b'1', rest @ ..] => {
                    command.env(key, std::ffi::OsStr::from_bytes(rest));
                }
                _ => {}
            }
        }
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

fn open_sign_in(w: &mut World, url: &str, status: lince_content::reactive::Signal<Arc<str>>) {
    let host = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .and_then(|s| s.split(['/', '?', '#']).next())
        .filter(|host| !host.is_empty());
    if host.is_none()
        || url.len() > 16_384
        || url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        w.set(status, "This sign-in address cannot be opened.".into());
        return;
    }
    let display = w.ext::<BrowserDisplay>().as_deref().cloned();
    let poster = w.poster();
    let url = url.to_owned();
    let opening: Arc<str> = "Opening browser… If no tab appears, choose Copy link.".into();
    w.set(status, opening.clone());
    let launched = std::thread::Builder::new()
        .name("fiote-browser".into())
        .spawn(move || {
            let result = browser::open(&url, display.is_some(), |program, args| {
                let mut command = browser_command(display.as_ref(), program, args);
                crate::launch::at_base(|| command.spawn())
            });
            poster.post(move |w| {
                if w.peek(status)
                    .is_some_and(|now| Arc::ptr_eq(&now, &opening))
                {
                    w.set(status, result.message().into());
                }
            });
        });
    if launched.is_err() {
        w.set(
            status,
            "Could not start the browser. Choose Copy link to continue.".into(),
        );
    }
}

#[test]
fn fiote_sign_in_uses_the_park_display_and_literal_arguments() {
    let url = "https://example.invalid/?a=b&c=d";
    let display = BrowserDisplay("wayland-test".into(), Some(5));
    let command = browser_command(Some(&display), "xdg-open", &[url.to_owned()]);
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        [std::ffi::OsStr::new(url)]
    );
    let env = |key: &str| {
        command
            .get_envs()
            .find(|(name, _)| *name == key)
            .and_then(|(_, value)| value)
            .and_then(|v| v.to_str())
    };
    assert_eq!(env("WAYLAND_DISPLAY"), Some("wayland-test"));
    assert_eq!(env("DISPLAY"), Some(":5"));
}

pub fn install(w: &mut World, uids: Arc<Mutex<Interner>>, data: &Path) {
    login::install(w);
    w.set_ext(Rc::new(lince_fiote_castle::session::MessageReferences(
        cell::fiote::references,
    )));
    w.set_ext(Rc::new(crate::canvas_host::balloon::LocalIds(uids.clone())));
    w.set_ext(Rc::new(lince_fiote_castle::session::Browser(Rc::new(
        open_sign_in,
    ))));
    w.set_ext(Rc::new(Castles(RefCell::new(HashMap::new()))));
    let records = uids.clone();
    w.set_ext(Rc::new(lince_boards::threads::AgentHost(Rc::new(
        move |w, item, record, thread| -> Option<Rc<dyn lince_boards::threads::ThreadAgent>> {
            if let Some(panel) = castle(w, item) {
                return Some(Rc::new(CastleAgent {
                    item,
                    panel,
                    source: w.cell_source(item).cloned(),
                    uids: records.clone(),
                }));
            }
            let ids = records.lock().unwrap_or_else(PoisonError::into_inner);
            let uid = ids.uid(record)?;
            let thread = ids.uid(thread)?;
            let panel = Panel::new(w, item, uid, thread, uid);
            Some(Rc::new(ThreadAgent {
                panel,
                source: ids.source(record).cloned(),
                uids: records.clone(),
            }))
        },
    ))));
    let (shown, records) = (uids.clone(), uids.clone());
    let intern = move |ids: &Arc<Mutex<Interner>>, source: Option<&Text>, uid: &str| {
        let mut book = ids.lock().unwrap_or_else(PoisonError::into_inner);
        match source {
            Some(s) => book.scoped_id(s, uid),
            None => book.id(uid),
        }
    };
    w.set_ext(Rc::new(lince_fiote_castle::session::ThreadPage {
        show: Rc::new(move |w, parent, item, record, thread, left| {
            let view = w.ext::<lince_component_hosts::ThreadView>()?;
            if !nucleus::valid_uid(thread, "r") {
                return None;
            }
            let source = w.cell_source(item).cloned();
            let record = if record.is_empty() { thread } else { record };
            let record = intern(&shown, source.as_ref(), record);
            let thread = intern(&shown, source.as_ref(), thread);
            Some((view.0)(w, parent, record, thread, left))
        }),
        record: Rc::new(move |w, item, uid| {
            if !nucleus::valid_uid(uid, "r") {
                return None;
            }
            let source = w.cell_source(item).cloned();
            Some(intern(&records, source.as_ref(), uid))
        }),
    }));
    w.set_ext(Rc::new(lince_fiote_castle::session::Placing(Rc::new(
        place,
    ))));
    w.set_ext(Rc::new(lince_fiote_castle::session::Manifest(Rc::new(
        manifest,
    ))));
    w.set_ext(Rc::new(Pairs::default()));
    crate::lynx::install(w);
    w.set_ext(Rc::new(lince_fiote_castle::session::WorkspaceRecords(
        Rc::new(crate::records::placed_records),
    )));
    w.set_ext(Rc::new(lince_component_hosts::FioteGrants {
        list: Rc::new(crate::canvas_host::desk::grants),
        pending: Rc::new(crate::canvas_host::desk::pending),
        show_sketch: Rc::new(crate::canvas_host::desk::show_sketch),
        revoke: Rc::new(crate::canvas_host::desk::revoke),
        stop: Rc::new(crate::canvas_host::desk::stop),
    }));
    w.set_ext(Rc::new(lince_component_hosts::OpenFioteAppearance(
        Rc::new(|w: &mut World| {
            crate::store::add_item(w, crate::spaces::components::CONFIGURATION);
        }),
    )));
    w.set_ext(Rc::new(lince_fiote_castle::session::Pictures(Rc::new(
        picture(),
    ))));
    w.set_ext(Rc::new(lince_fiote_castle::session::ReducedMotion(
        Rc::new(|w: &mut World| {
            w.ext::<crate::store::Placing>()
                .is_some_and(|placing| w.get(placing.workspace.model().settings).reduced_motion)
        }),
    )));
    w.set_ext(Rc::new(lince_component_hosts::RestingLynx(Rc::new(
        resting_lynx,
    ))));
    character::install(w, data);
    w.set_ext(Rc::new(lince_component_hosts::FioteBalloon(Rc::new(
        lince_fiote_castle::character::balloon,
    ))));
    w.set_ext(Rc::new(lince_component_hosts::FioteAppearance(Rc::new(
        lince_fiote_castle::character::Character::settings,
    ))));
    w.set_ext(Rc::new(lince_component_hosts::FioteControls(Rc::new(
        move |w, root, record| {
            let ids = uids.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(uid) = ids.uid(record).cloned() else {
                return;
            };
            let cell = ids.source(record).cloned();
            lince_controls::look::button(w, root, ENTRY.name, move |w| {
                open_new(w, &uid, cell.as_ref());
            });
        },
    ))));
}

#[cfg(test)]
#[test]
fn fiote_new_thread_tracks_the_preset_without_reopening() {
    use lince_content::{
        harness::{StageDouble, headless_content},
        rows::Role,
        vocab::Lod,
    };
    use lince_controls::theme::{self, ColorScheme, SandStyleKind, ThemeSettings};

    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, SIZE);
    let scope = stage.w().kept_scope(1);
    let panel = stage
        .w()
        .within(scope, |w| Panel::new(w, 1, "", "", "test"));
    stage.w().add_item(1, "Fiote", panel.builder());
    stage.place(1, [0., 0.], SIZE, Lod::Live);
    stage.attach();
    stage.pump();
    for scheme in ColorScheme::ALL {
        let theme = theme::table(
            &ThemeSettings {
                scheme,
                ..Default::default()
            },
            Some(SandStyleKind::Fiote),
            &Default::default(),
        );
        let gap = 8. * theme.spacing();
        stage.w().set_theme(theme);
        stage.pump();
        let within = stage.find(Role::ComboBox, "In").unwrap();
        let to = stage.find(Role::Button, "To").unwrap();
        let search = stage.find(Role::TextInput, "Search").unwrap();
        let message = stage.find(Role::TextInput, "Message").unwrap();
        let w = stage.w();
        let marker = w.rows.children(within).last().unwrap();
        let down = lince_controls::icon::key(w, lince_controls::icon::Icon::ChevronDown);
        assert_eq!(w.images.nodes[&marker].key, down);
        assert!(w.images.nodes[&marker].tint.is_some());
        let bounds = w.rows.lbox[marker as usize];
        assert_eq!([bounds.w, bounds.h], [18., 18.], "{scheme:?}");
        assert_eq!(w.layout_of(within).gap[0], gap, "{scheme:?}");
        let heights = [within, to, search, message].map(|n| w.rows.lbox[n as usize].h);
        println!("{scheme:?} gap {gap}, control heights {heights:?}");
        assert!(heights[0] >= 34.);
        assert_eq!(heights, [heights[0]; 4], "{scheme:?}");
    }
}
