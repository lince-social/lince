//! The public wire selects an exact method on a live Space. A private
//! command never enters a behavior or a guard, even as serialized fields.
//! It stays with the form that created it until a single decision or expiry.
use super::*;
use lince_content::reactive::{ScopeId, Signal};
use lince_controls::look;
use lince_map::{Coordinate, navigation::Mode};
use lince_spaces::{
    behavior::{Mount, Review},
    configuration::{Panel, model::Request as Config},
    map::{
        Editor, Request as Settings,
        castle::{Castle, Task},
        navigation::Command as Navigation,
    },
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    time::Instant,
};

type Provider = (Navigation, Option<[NodeIdx; 5]>);

enum View {
    Configuration(Rc<Panel>),
    Sources(Rc<Editor>),
    Map(Rc<Castle>),
}

enum Submitted {
    Configuration(Config),
    Sources(Settings),
    Navigation(Provider),
    View(Task),
    Feed,
    Paint,
}

impl Submitted {
    fn member(&self) -> &'static str {
        match self {
            Self::Configuration(v) => match v {
                Config::Refresh => "space-configuration/Refresh",
                Config::Identity { .. } => "space-configuration/Identity",
                Config::Language { .. } => "space-configuration/Language",
                Config::FindLan => "space-configuration/FindLan",
                Config::Discovery { .. } => "space-configuration/Discovery",
                Config::Port { .. } => "space-configuration/Port",
                Config::Budget { .. } => "space-configuration/Budget",
                Config::Contact { .. } => "space-configuration/Contact",
            },
            Self::Sources(Settings::Load) => "space-map/Load",
            Self::Sources(Settings::Save { .. }) => "space-map/Save",
            Self::Navigation((v, _)) => match v {
                Navigation::Load => "space-navigation/Load",
                Navigation::Save { .. } => "space-navigation/Save",
                Navigation::Search(_) => "space-navigation/Search",
                Navigation::Reverse(_) => "space-navigation/Reverse",
                Navigation::Route { .. } => "space-navigation/Route",
                Navigation::Region { .. } => "space-navigation/Region",
            },
            Self::View(Task::Locate) => "space-view/Locate",
            Self::View(Task::Download { .. }) => "space-view/Download",
            Self::View(Task::SavePoint { .. }) => "space-view/SavePoint",
            Self::Feed | Self::View(Task::Feed(_)) => "space-view/Feed",
            Self::Paint | Self::View(Task::Paint { .. }) => "space-view/Paint",
        }
    }
}

pub(super) fn describe() -> Value {
    use lince_laboratory::geist_owner_arguments;
    let mut config = geist_owner_arguments!(Config {"Language"=>Language{tag:String}});
    let mut nav = geist_owner_arguments!(Navigation {"Route"=>Route{start:Coordinate,end:Coordinate,mode:Mode}});
    let mut tuples = geist_owner_arguments!(tuple Navigation {
        "Search"=>Search(query:String), "Reverse"=>Reverse(point:Coordinate)
    } in json!({}));
    nav["Search"] = json!({"query":tuples["Search"]["0"].take()});
    nav["Reverse"] = json!({"point":tuples["Reverse"]["0"].take()});
    let mut view =
        geist_owner_arguments!(Task {"SavePoint"=>SavePoint{record:String,point:Coordinate}});
    for key in [
        "Refresh",
        "Identity",
        "FindLan",
        "Discovery",
        "Port",
        "Budget",
        "Contact",
    ] {
        config[key] = json!({});
    }
    for key in ["Load", "Save", "Region"] {
        nav[key] = json!({});
    }
    for key in ["Feed", "Paint", "Locate", "Download"] {
        view[key] = json!({});
    }
    let args = json!({"space-configuration":config,"space-map":{"Load":{},"Save":{}},
        "space-navigation":nav,"space-view":view});
    let mut offer = json!({
        "space_address":"Choose the mounted Configuration, Map sources or Map placement, without a part. Use {} for a normal action with no arguments. A map point has finite latitude and longitude. Modes are driving, cycling and walking. Feed and Paint refresh the current authorized view.",
        "space_private":"Use Prepare on the matching panel and perform the action there, then review once with null within 60 seconds. Applies to identity, discovery, LAN, port, budget, contacts, changing map sources or providers, regional export, locating this device or downloading tiles.",
    });
    for (family, members) in args.as_object().unwrap() {
        offer[family] = json!(members.as_object().unwrap().keys().collect::<Vec<_>>());
    }
    offer["space_arguments"] = args;
    offer
}

#[derive(Default)]
struct Registry(RefCell<BTreeMap<(ItemId, &'static str), Rc<Endpoint>>>);

struct Pending {
    scope: ScopeId,
    source: Option<Arc<str>>,
    request: Submitted,
}

struct Endpoint {
    id: ItemId,
    scope: ScopeId,
    instance: String,
    generation: Cell<u64>,
    view: View,
    armed: Cell<Option<Instant>>,
    pending: RefCell<Option<Pending>>,
    timer: Cell<Option<u64>>,
    note: Signal<Arc<str>>,
}

impl Endpoint {
    fn reset(&self, w: &mut World) {
        if let Some(timer) = self.timer.take() {
            w.cancel_timer(timer);
        }
        self.pending.take();
        self.armed.take();
        self.generation.set(self.generation.get().saturating_add(1));
    }
    fn status(&self, w: &mut World, message: &str) {
        if w.rt.signal_alive(self.note.id) {
            w.set(self.note, Arc::from(message));
        }
    }
    fn inert(&self) -> bool {
        self.armed
            .get()
            .is_none_or(|start| start.elapsed() >= Duration::from_secs(60))
    }
}

fn endpoint(w: &World, id: ItemId, family: &str) -> Option<Rc<Endpoint>> {
    let kind = match family {
        "space-configuration" => "configuration",
        "space-map" => "sources",
        "space-navigation" | "space-view" => "map",
        _ => return None,
    };
    w.ext::<Registry>()?.0.borrow().get(&(id, kind)).cloned()
}

fn mount(w: &mut World, id: ItemId, parent: NodeIdx, view: View) {
    let Some(registry) = w.ext::<Registry>() else {
        return;
    };
    let (kind, label) = match &view {
        View::Configuration(_) => ("configuration", "Prepare configuration action"),
        View::Sources(_) => ("sources", "Prepare map sources"),
        View::Map(_) => ("map", "Prepare map action"),
    };
    let slot = Rc::new(Endpoint {
        id,
        scope: w.current_scope(),
        view,
        instance: Pid::generate().ulid(),
        generation: Cell::new(0),
        armed: Cell::new(None),
        pending: RefCell::default(),
        timer: Cell::new(None),
        note: w.signal(Arc::from("")),
    });
    if let Some(previous) = registry.0.borrow_mut().insert((id, kind), slot.clone()) {
        previous.reset(w);
    }
    let row = look::wrap_row(w, parent);
    w.part_key(row, "geist-authority");
    let prepare = slot.clone();
    look::button(w, row, label, move |w| {
        prepare.reset(w);
        prepare.armed.set(Some(Instant::now()));
        let weak = Rc::downgrade(&prepare);
        prepare.timer.set(Some(w.after(60_000_000_000, move |w| {
            if let Some(live) = weak.upgrade() {
                live.timer.take();
                live.reset(w);
                live.status(w, "Preparation expired");
            }
        })));
        prepare.status(
            w,
            "Choose one private action here within 60 seconds. It will wait for review.",
        );
    });
    let cancel = slot.clone();
    look::button(w, row, "Cancel preparation", move |w| {
        cancel.reset(w);
        cancel.status(w, "Preparation cleared");
    });
    let note = slot.note;
    w.bound_label(
        row,
        Default::default(),
        look::text(look::STATUS, look::INK),
        move |w| w.get(note),
    );
    w.on_cleanup(move |w| {
        slot.reset(w);
        let mut slots = registry.0.borrow_mut();
        if slots
            .get(&(slot.id, kind))
            .is_some_and(|e| Rc::ptr_eq(&slot, e))
        {
            slots.remove(&(slot.id, kind));
        }
    });
}

// Called from a native form before it starts, cancels or replaces any work.
// A second attempted private operation replaces neither a decision nor the
// operator's selection. It is rejected until cancellation or expiry.
fn select<R>(
    w: &mut World,
    id: ItemId,
    family: &str,
    owns: impl FnOnce(&View) -> bool,
    input: R,
    private: bool,
    wrap: impl FnOnce(R) -> Submitted,
) -> Option<R> {
    let Some(slot) = endpoint(w, id, family) else {
        return Some(input);
    };
    if !owns(&slot.view) {
        return None;
    }
    slot.generation.set(slot.generation.get().saturating_add(1));
    if !private || slot.armed.get().is_none() {
        return Some(input);
    }
    if slot.inert() {
        slot.reset(w);
        slot.status(w, "Preparation expired. No action sent.");
    } else if slot.pending.borrow().is_some() {
        slot.status(w, "A selection is waiting. Finish or cancel it first.");
    } else {
        let request = wrap(input);
        slot.status(
            w,
            &format!(
                "Prepared {}. Review once with null arguments.",
                request.member()
            ),
        );
        slot.pending.replace(Some(Pending {
            scope: w.current_scope(),
            source: w.cell_source(id).cloned(),
            request,
        }));
    }
    None
}

pub(super) fn install(w: &mut World) {
    w.set_ext(Rc::new(Registry::default()));
    w.set_ext(Rc::new(Mount::<Panel>(|w, id, parent, p| {
        mount(w, id, parent, View::Configuration(p.clone()))
    })));
    w.set_ext(Rc::new(Mount::<Editor>(|w, id, parent, p| {
        mount(w, id, parent, View::Sources(p.clone()))
    })));
    w.set_ext(Rc::new(Mount::<Castle>(|w, id, parent, p| {
        mount(w, id, parent, View::Map(p.clone()))
    })));
    w.set_ext(Rc::new(Review::<Panel, Config>(|w, id, p, r| {
        let private = !matches!(r, Config::Refresh | Config::Language { .. });
        select(
            w,
            id,
            "space-configuration",
            |v| matches!(v,View::Configuration(c) if Rc::ptr_eq(p,c)),
            r,
            private,
            Submitted::Configuration,
        )
    })));
    w.set_ext(Rc::new(Review::<Editor, Settings>(|w, id, p, r| {
        let private = matches!(r, Settings::Save { .. });
        select(
            w,
            id,
            "space-map",
            |v| matches!(v,View::Sources(c) if Rc::ptr_eq(p,c)),
            r,
            private,
            Submitted::Sources,
        )
    })));
    w.set_ext(Rc::new(Review::<Castle, Provider>(|w, id, p, r| {
        let private = matches!(r.0, Navigation::Save { .. } | Navigation::Region { .. });
        select(
            w,
            id,
            "space-navigation",
            |v| matches!(v,View::Map(c) if Rc::ptr_eq(p,c)),
            r,
            private,
            Submitted::Navigation,
        )
    })));
    w.set_ext(Rc::new(Review::<Castle, Task>(|w, id, p, r| {
        let private = matches!(r, Task::Locate | Task::Download { .. });
        select(
            w,
            id,
            "space-view",
            |v| matches!(v,View::Map(c) if Rc::ptr_eq(p,c)),
            r,
            private,
            Submitted::View,
        )
    })));
}

fn parse(call: &Call) -> Result<Submitted, String> {
    let a = &call.args;
    let fields = |names: &[&str]| {
        a.as_object().is_some_and(|o| {
            names.len() == o.len() && names.iter().all(|name| o.contains_key(*name))
        })
    };
    let text = |name: &str| {
        a[name]
            .as_str()
            .filter(|s| !s.trim().is_empty() && s.len() <= 2048)
            .map(str::to_owned)
            .ok_or("Enter bounded, nonempty text")
    };
    let point = |name: &str| {
        serde_json::from_value::<Coordinate>(a[name].clone())
            .ok()
            .filter(|c| c.valid() && a[name].as_object().is_some_and(|o| o.len() == 2))
            .ok_or("Enter latitude and longitude in degrees")
    };
    let nav = |cmd| Submitted::Navigation((cmd, None));
    Ok(match call.member.as_str() {
        "space-configuration/Refresh" if fields(&[]) => Submitted::Configuration(Config::Refresh),
        "space-configuration/Language" if fields(&["tag"]) => {
            let tag = text("tag")?;
            lince_i18n::Language::from_tag(&tag).ok_or("Unknown interface language")?;
            Submitted::Configuration(Config::Language { tag })
        }
        "space-map/Load" if fields(&[]) => Submitted::Sources(Settings::Load),
        "space-navigation/Load" if fields(&[]) => nav(Navigation::Load),
        "space-navigation/Search" if fields(&["query"]) => nav(Navigation::Search(text("query")?)),
        "space-navigation/Reverse" if fields(&["point"]) => {
            nav(Navigation::Reverse(point("point")?))
        }
        "space-navigation/Route" if fields(&["start", "end", "mode"]) => nav(Navigation::Route {
            start: point("start")?,
            end: point("end")?,
            mode: serde_json::from_value(a["mode"].clone()).map_err(|_| "Choose a travel mode")?,
        }),
        "space-view/Feed" if fields(&[]) => Submitted::Feed,
        "space-view/Paint" if fields(&[]) => Submitted::Paint,
        "space-view/SavePoint" if fields(&["record", "point"]) => {
            Submitted::View(Task::SavePoint {
                record: text("record")?,
                point: point("point")?,
            })
        }
        _ => {
            return Err(
                "Use the exact public fields or prepare the private action on this panel".into(),
            );
        }
    })
}

impl Endpoint {
    fn check(&self, w: &mut World, request: &Submitted) -> Result<(), String> {
        let ready = match (&self.view, request) {
            (View::Configuration(p), Submitted::Configuration(r)) => p.ready(r),
            (View::Sources(p), Submitted::Sources(r)) => p.ready(r),
            (View::Map(p), Submitted::Navigation((r, fields))) => {
                p.navigation_ready(w, r)
                    && fields.is_none_or(|nodes| nodes.iter().all(|&n| w.rows.is_live(n)))
            }
            (View::Map(p), Submitted::View(r)) => {
                p.view_ready(w)
                    && match r {
                        Task::Locate => w.cell_source(self.id).is_none(),
                        Task::Download { area, camera } => p.download_matches(w, area, camera),
                        Task::SavePoint { record, .. } => p.single_record(record),
                        Task::Feed(_) | Task::Paint { .. } => false,
                    }
            }
            (View::Map(p), Submitted::Feed | Submitted::Paint) => {
                p.refresh(w, matches!(request, Submitted::Feed), false)
            }
            _ => false,
        };
        if ready {
            Ok(())
        } else {
            Err("The panel is busy, changed or unavailable".into())
        }
    }

    fn dispatch(&self, w: &mut World, request: Submitted) -> Result<(), String> {
        match (&self.view, request) {
            (View::Configuration(p), Submitted::Configuration(r)) => p.request(w, r),
            (View::Sources(p), Submitted::Sources(r)) => p.request(w, r),
            (View::Map(p), Submitted::Navigation((r, fields))) => p.nav_job(w, r, fields),
            (View::Map(p), Submitted::View(r)) => p.run(w, r),
            (View::Map(p), Submitted::Feed) => {
                p.refresh(w, true, true);
            }
            (View::Map(p), Submitted::Paint) => {
                p.refresh(w, false, true);
            }
            _ => return Err("The panel was replaced".into()),
        }
        Ok(())
    }
}

pub(super) fn invoke(w: &mut World, call: &Call, apply: bool) -> Result<Value, String> {
    if call.owner != "desktop" || call.version != 1 || !call.part.is_empty() {
        return Err("Choose a Space placement without a part".into());
    }
    let id = item(w, &call.subject)?;
    let (family, _) = call.member.split_once('/').ok_or("Choose a Space action")?;
    let slot = endpoint(w, id, family).ok_or("Open this panel first")?;
    if !w.control_permitted(w.items[&id].root) || !w.rt.scope_alive(slot.scope) {
        return Err("The requested panel is unavailable".into());
    }
    let request = if call.args.is_null() {
        let pending = slot.pending.borrow();
        let held = pending
            .as_ref()
            .ok_or("Prepare the private action on this panel")?;
        if slot.inert()
            || !w.rt.scope_alive(held.scope)
            || held.source.as_ref() != w.cell_source(id)
            || call.member != held.request.member()
        {
            return Err("The panel, Cell or prepared operation changed".into());
        }
        slot.check(w, &held.request)?;
        None
    } else {
        if slot.armed.get().is_some() {
            return Err("Finish or cancel the private selection first".into());
        }
        let request = parse(call)?;
        slot.check(w, &request)?;
        Some(request)
    };
    let generation = slot.generation.get();
    if generation >= u64::MAX - 1 {
        return Err("Space revision exhausted".into());
    }
    if !apply {
        let guard =
            nucleus::json::sha256_hex(&(call, &slot.instance, generation, w.cell_source(id)))
                .map_err(|e| e.to_string())?;
        return Ok(json!({"guard":guard,"review":true}));
    }
    let (scope, request) = if let Some(request) = request {
        (slot.scope, request)
    } else {
        let held = slot.pending.take().ok_or("Preparation withdrawn")?;
        (held.scope, held.request)
    };
    slot.reset(w);
    w.within(scope, |w| slot.dispatch(w, request))?;
    slot.status(w, "Sent for processing. Check this panel for the result.");
    Ok(json!({"queued":true,"member":call.member,"revision":slot.generation.get()}))
}
