use super::*;
use lince_content::vocab::PopupSide;
use lince_controls::popup;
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
    let container = w.node(body, NodeKind::Box, layout(framed), Visual::NONE);
    crate::views::mount(
        w,
        panel,
        container,
        nav.0,
        Route::permanent,
        move |w, parent, route, status| hub.view(w, parent, route, status, framed),
    );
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
    fn view(
        &self,
        w: &mut W,
        parent: Node,
        route: &Route,
        status: Signal<Arc<str>>,
        framed: bool,
    ) -> (Node, Node) {
        let root = w.node(
            parent,
            NodeKind::Box,
            layout(framed).gap(look::PANEL_GAP),
            Visual::NONE,
        );
        let nav = self.nav;
        let header = look::page_header(
            w,
            root,
            look::tr_text(route.title()),
            (*route != Route::Home).then_some(move |w: &mut W| nav.back(w)),
        );
        if *route == Route::Home {
            let add = look::primary_button(w, header, look::tr_text("Add sync"), move |w| {
                nav.open(w, Route::Add)
            });
            w.set_navigates(add, true);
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
            pages.retain(|p| p != route);
            menu(
                w,
                header,
                look::tr_text("Pages"),
                look::tr_text("Sync menu"),
                pages
                    .iter()
                    .map(|page| look::tr_text(page.title()))
                    .collect(),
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
        match route {
            Route::Home => self.home(w, body),
            Route::Add => self.add(w, body),
            Route::Details(key) => self.details(w, body, key),
            Route::Edit(key) | Route::New(key) => self.editor(w, body, key, route, status),
            Route::Remove(key) => self.remove(w, body, key),
            Route::General | Route::Activity => {
                if let Some(h) = w.ext::<lince_component_hosts::SyncActivity>() {
                    if *route == Route::General {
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
        (root, body)
    }
}

pub(super) fn menu(
    w: &mut W,
    parent: Node,
    symbol: &str,
    name: &str,
    options: Vec<&'static str>,
    select: impl Fn(&mut W, usize) + 'static,
) {
    menu_for(w, parent, None, symbol, name, options, select);
}

pub(super) fn menu_for(
    w: &mut W,
    parent: Node,
    card: Option<Node>,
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
            Visual {
                fill: look::POPOVER,
                radius: look::RADIUS,
                ..Visual::NONE
            },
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
            look::menu_option(w, n, true);
        }
        popup::escape_closes(w, frame, Rc::new(move |w| popup::close(w, item)));
    });
    let label = name.to_owned();
    let open = Rc::new(move |w: &mut W| {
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
    if let Some(card) = card {
        let show = open.clone();
        w.rows.handlers.entry(card).or_default().context = Some(Rc::new(move |w, _, _| show(w)));
    }
    look::make_button(w, trigger, Some(name.into()), move |w| open(w));
    look::tip(w, trigger, name, false);
    popup::picker_trigger(w, trigger);
}

#[cfg(test)]
mod tests;
