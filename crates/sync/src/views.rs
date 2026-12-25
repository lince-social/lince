use super::*;
use lince_content::rows::dirty;

struct View<R> {
    route: R,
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

pub(super) fn mount<R: Clone + Eq + 'static>(
    w: &mut W,
    panel: &Rc<Panel>,
    container: Node,
    path: Signal<Vec<R>>,
    permanent: impl Fn(&R) -> bool + 'static,
    build: impl Fn(&mut W, Node, &R, Signal<Arc<str>>) -> (Node, Node) + 'static,
) {
    let host = w.current_scope();
    let panel = panel.clone();
    let reset = panel.clone();
    w.on_cleanup(move |_| reset.page_status.set(None));
    let mut views = Vec::<View<R>>::new();
    w.effect(move |w| {
        let path = w.get(path);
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
                if !permanent(&v.route) && !path.contains(&v.route) {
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
                panel.page_status.set(Some(v.status));
                v
            } else {
                let scope = w.new_scope_in(host);
                let view = w.within(scope, |w| {
                    let status = w.signal(Arc::<str>::from(""));
                    panel.page_status.set(Some(status));
                    let (root, body) = build(w, container, route, status);
                    track(w, route.clone(), root, body, scope, status)
                });
                views.push(view);
                views.last().unwrap()
            };
            w.rows.mark(target.root, dirty::PLACE);
            refresh_access(w, target.root);
            w.rows.mark(container, dirty::STRUCT | dirty::MEASURE);
            w.sem_dirty.insert(container);
            w.paint_dirty.insert(w.rows.content_boundary(container));
            w.layout_dirty.insert(panel.item);
            w.hit_dirty.insert(panel.item);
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
}

fn track<R>(
    w: &mut W,
    route: R,
    root: Node,
    body: Node,
    scope: ScopeId,
    status: Signal<Arc<str>>,
) -> View<R> {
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
