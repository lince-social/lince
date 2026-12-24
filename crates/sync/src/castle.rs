use super::*;
use lince_content::{rows::dirty, vocab::PopupSide};
use lince_controls::{
    icon::{self, Icon},
    popup,
};
use serde_json::json;

mod processes;

#[derive(Clone, PartialEq, Eq)]
enum Key {
    Personal,
    Folder(String),
    Plugin(String),
}

#[derive(Clone, PartialEq, Eq)]
enum Route {
    Home,
    Add,
    New(Key),
    Details(Key),
    Edit(Key),
    Remove(Key),
    General,
    Activity,
    Sources,
    Files,
    Offers,
    Plugins,
    Workspaces,
}

impl Route {
    fn title(&self) -> &'static str {
        match self {
            Self::Home => "Sync",
            Self::Add => "Add sync",
            Self::New(Key::Personal) => "Personal folder",
            Self::New(Key::Folder(_)) => "New folder sync",
            Self::New(Key::Plugin(_)) => "New plugin sync",
            Self::Details(_) => "Sync details",
            Self::Edit(_) => "Edit sync",
            Self::Remove(_) => "Remove sync",
            Self::General => "General settings",
            Self::Activity => "Sync activity",
            Self::Sources => "Sources",
            Self::Files => "File exchange",
            Self::Offers => "Pending offers",
            Self::Plugins => "Plugins",
            Self::Workspaces => "Shared workspaces",
        }
    }

    fn permanent(&self) -> bool {
        !matches!(
            self,
            Self::Add | Self::New(_) | Self::Details(_) | Self::Edit(_) | Self::Remove(_)
        )
    }
}

#[derive(Clone, Copy)]
struct Nav(Signal<Vec<Route>>);

impl Nav {
    fn open(self, w: &mut W, page: Route) {
        let mut path = w.get(self.0);
        if let Some(i) = path.iter().position(|p| *p == page) {
            path.truncate(i + 1);
        } else {
            path.push(page);
        }
        w.set(self.0, path);
    }

    fn back(self, w: &mut W) {
        let mut path = w.get(self.0);
        if path.len() > 1 {
            path.pop();
            w.set(self.0, path);
        }
    }

    fn done(self, w: &mut W, page: &Route) {
        let mut path = w.get(self.0);
        path.retain(|p| {
            p != page
                && !matches!((page, p), (Route::New(_), Route::Add))
                && !matches!((page,p), (Route::Remove(a), Route::Details(b)) if a == b)
        });
        w.set(self.0, path);
    }
}

#[derive(Clone)]
struct Hub {
    panel: Rc<Panel>,
    nav: Nav,
    folders: Signal<Value>,
    plugins: Signal<Value>,
    reload: Signal<u32>,
    full: bool,
}

struct View {
    route: Route,
    root: Node,
    scope: ScopeId,
    status: Signal<Arc<str>>,
    focus: Rc<Cell<Option<(Node, u32)>>>,
}

fn refresh_access(w: &mut W, root: Node) {
    let mut nodes = vec![root];
    while let Some(n) = nodes.pop() {
        w.sem_dirty.insert(n);
        nodes.extend(w.rows.children(n));
    }
}

pub(super) fn mount(panel: &Rc<Panel>, w: &mut W, body: Node, framed: bool, full: bool) {
    let mut path = vec![Route::Home];
    if full && panel.shared_host.borrow().is_some() {
        path.push(Route::Workspaces);
    } else if full && panel.open_sources.get() {
        path.push(Route::Sources);
    }
    let nav = Nav(w.signal(path));
    let hub = Hub {
        panel: panel.clone(),
        nav,
        folders: w.signal(Value::Null),
        plugins: w.signal(Value::Null),
        reload: w.signal(0u32),
        full,
    };
    let watch = hub.clone();
    w.effect(move |w| {
        w.get(watch.reload);
        w.untrack(|w| {
            let folders = watch.folders;
            watch.panel.watch(w, Page::Directory, move |w, data| {
                if !data.is_null() {
                    w.set(folders, data.clone());
                }
            });
            if full {
                let plugins = watch.plugins;
                watch.panel.watch(w, Page::Plugins, move |w, data| {
                    if !data.is_null() {
                        w.set(plugins, data.clone());
                    }
                });
            }
        });
    });
    let host = w.current_scope();
    let container = w.node(body, NodeKind::Box, layout(framed), Visual::NONE);
    let reset = panel.clone();
    w.on_cleanup(move |_| reset.page_status.set(None));
    let mut views = Vec::<View>::new();
    w.effect(move |w| {
        let path = w.get(nav.0);
        let Some(route) = path.last() else { return };
        w.untrack(|w| {
            let same = views
                .iter()
                .any(|v| &v.route == route && w.rows.parent[v.root as usize] == container);
            let mut restore = false;
            views.retain_mut(|v| {
                if !same && w.rows.parent[v.root as usize] == container {
                    if w.focus
                        .is_some_and(|(_, n)| w.focus_order_under(v.root).contains(&n))
                    {
                        restore = true;
                        w.set_focus(None);
                    }
                    w.rows.detach(v.root);
                    refresh_access(w, v.root);
                }
                if !v.route.permanent() && !path.contains(&v.route) {
                    w.dispose(v.scope);
                    return false;
                }
                true
            });
            if same {
                return;
            }
            let target = if let Some(v) = views.iter().find(|v| &v.route == route) {
                w.rows.append(container, v.root);
                hub.panel.page_status.set(Some(v.status));
                v
            } else {
                let scope = w.new_scope_in(host);
                let view = w.within(scope, |w| {
                    hub.view(w, container, route.clone(), scope, framed)
                });
                views.push(view);
                views.last().unwrap()
            };
            w.rows.mark(target.root, dirty::PLACE);
            refresh_access(w, target.root);
            w.rows.mark(container, dirty::STRUCT | dirty::MEASURE);
            w.sem_dirty.insert(container);
            w.paint_dirty.insert(w.rows.content_boundary(container));
            w.layout_dirty.insert(hub.panel.item);
            w.hit_dirty.insert(hub.panel.item);
            if restore {
                let order = w.focus_order_under(target.root);
                let focus = target
                    .focus
                    .get()
                    .filter(|&(n, ver)| order.contains(&n) && w.rows.ver[n as usize] == ver);
                w.set_focus(focus.map(|f| f.0).or_else(|| order.first().copied()));
            }
        });
    });
    if framed {
        popup::escape_closes(w, container, Rc::new(move |w| nav.back(w)));
    }
}

fn layout(framed: bool) -> LayoutStyle {
    if framed {
        look::column_layout().h(Sizing::Fill(1.)).clip()
    } else {
        look::column_layout()
    }
}

impl Hub {
    fn view(&self, w: &mut W, parent: Node, route: Route, scope: ScopeId, framed: bool) -> View {
        let root = w.node(
            parent,
            NodeKind::Box,
            layout(framed).gap(look::PANEL_GAP),
            Visual::NONE,
        );
        let status = w.signal(Arc::<str>::from(""));
        self.panel.page_status.set(Some(status));
        let nav = self.nav;
        let header = look::row(w, root, look::COLUMN_GAP);
        if route != Route::Home {
            icon::icon_button(w, header, Icon::Back, "Back", move |w| nav.back(w));
        }
        let heading = look::heading(w, header, route.title());
        w.set_layout(heading, LayoutStyle::default().w(Sizing::Fill(1.)));
        if route == Route::Home {
            icon::icon_button(w, header, Icon::Plus, "Add sync", move |w| {
                nav.open(w, Route::Add)
            });
        }
        if self.full {
            let mut pages = Vec::new();
            if w.ext::<lince_component_hosts::SyncActivity>().is_some() {
                pages.extend([Route::General, Route::Activity]);
            }
            if w.ext::<lince_component_hosts::SyncSources>().is_some() {
                pages.push(Route::Sources);
            }
            pages.extend([
                Route::Files,
                Route::Offers,
                Route::Plugins,
                Route::Workspaces,
            ]);
            pages.retain(|p| *p != route);
            menu(
                w,
                header,
                "Menu",
                "Sync menu",
                pages.iter().map(Route::title).collect(),
                move |w, index| {
                    nav.open(w, pages[index].clone());
                },
            );
        }
        let global = self.panel.status;
        let messages = look::column(w, root, 0.);
        w.effect(move |w| {
            let text = w.get(status);
            let common = w.get(global);
            let text = if common.is_empty() { text } else { common };
            if !text.is_empty() {
                w.untrack(|w| {
                    look::status(w, messages, "Sync status", move |_| text.clone());
                });
            }
        });
        let body = if framed {
            w.node(
                root,
                NodeKind::Scroll,
                layout(true).scroll_y().gap(look::PANEL_GAP),
                Visual::NONE,
            )
        } else {
            look::stack(w, root)
        };
        match &route {
            Route::Home => self.home(w, body),
            Route::Add => self.add(w, body),
            Route::Details(key) => self.details(w, body, key),
            Route::Edit(key) | Route::New(key) => self.editor(w, body, key, &route, status),
            Route::Remove(key) => self.remove(w, body, key),
            Route::General | Route::Activity => {
                if let Some(h) = w.ext::<lince_component_hosts::SyncActivity>() {
                    if route == Route::General {
                        (h.settings)(w, body);
                    } else {
                        (h.activity)(w, body);
                    }
                }
            }
            Route::Sources => {
                if let Some(h) = w.ext::<lince_component_hosts::SyncSources>() {
                    (h.0)(w, body);
                }
            }
            Route::Files => blobs::mount(&self.panel, w, body),
            Route::Offers => offers::mount(&self.panel, w, body),
            Route::Plugins => plugins::packages(&self.panel, w, body, self.plugins),
            Route::Workspaces => workspace::mount(&self.panel, w, body),
        }
        let focus = Rc::new(Cell::new(None));
        let previous = focus.clone();
        w.effect(move |w| {
            let Some(n) = w.focus_tracked() else { return };
            let mut ancestor = n;
            while w.rows.is_live(ancestor) {
                if ancestor == body {
                    previous.set(Some((n, w.rows.ver[n as usize])));
                    break;
                }
                ancestor = w.rows.parent[ancestor as usize];
            }
        });
        View {
            route,
            root,
            scope,
            status,
            focus,
        }
    }
}

fn menu(
    w: &mut W,
    parent: Node,
    symbol: &str,
    name: &str,
    options: Vec<&'static str>,
    select: impl Fn(&mut W, usize) + 'static,
) {
    let trigger = w.label(
        parent,
        look::button_layout(),
        look::text(look::BODY, look::INK),
        symbol,
    );
    w.set_visual(trigger, look::button_visual());
    let select = Rc::new(select);
    let scope = w.current_scope();
    let count = options.len();
    let build: Builder = Rc::new(move |w, item, root| {
        let frame = w.node(
            root,
            NodeKind::Scroll,
            layout(true).scroll_y().pad(look::COLUMN_GAP),
            look::panel_visual(),
        );
        for (index, label) in options.iter().enumerate() {
            let select = select.clone();
            let n = look::button(w, frame, label, move |w| {
                popup::close(w, item);
                if w.rt.scope_alive(scope) {
                    w.within(scope, |w| select(w, index));
                }
            });
            w.set_layout(n, look::button_layout().w(Sizing::Fill(1.)));
        }
        popup::escape_closes(w, frame, Rc::new(move |w| popup::close(w, item)));
    });
    let label = name.to_owned();
    look::make_button(w, trigger, Some(name.into()), move |w| {
        let theme = w.theme_of(w.rows.item[trigger as usize]);
        let size = [
            218. * theme.spacing(),
            (count as f32 * 38. + 20.) * theme.spacing(),
        ];
        popup::picker(
            w,
            trigger,
            popup::PopupDef {
                title: label.clone(),
                size,
                side: PopupSide::Below,
                layer: lince_content::vocab::layer::MENU,
            },
            build.clone(),
            None,
        );
    });
    look::tip(w, trigger, name, false);
    popup::picker_trigger(w, trigger);
}

#[cfg(test)]
mod tests;
