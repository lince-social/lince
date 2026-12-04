//! Only a live Record row with an effective Castle or Record override gains a
//! floating presentation. A Sand's authored surface remains on the Sand.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placement {
    pub size: f32,
    pub gap: f32,
    pub elevation: f32,
    pub billboard: bool,
    pub sphere: bool,
}
impl From<&lince_spaces::shader::surface::Appearance> for Placement {
    fn from(a: &lince_spaces::shader::surface::Appearance) -> Self {
        Self {
            size: a.size,
            gap: a.gap,
            elevation: a.elevation,
            billboard: a.billboard,
            sphere: a.sphere,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Face {
    pub placement: Placement,
    pub program: Arc<str>,
    pub report: (u64, u64),
    pub mesh: bool,
    pub frozen: bool,
}
pub(crate) type Update = Vec<(ItemId, Option<Face>)>;
pub(crate) struct ToStage(pub Rc<dyn Fn(Update)>);
pub(super) struct Floating {
    sent: RefCell<HashMap<ItemId, Face>>,
    changed: lince_content::reactive::Signal<()>,
}
impl Floating {
    pub fn new(w: &mut World) -> Self {
        Self {
            sent: Default::default(),
            changed: w.signal(()),
        }
    }
    pub(super) fn has_report(&self, r: (u64, u64)) -> bool {
        self.sent.borrow().values().any(|f| f.report == r)
    }
    pub(super) fn sync(
        &self,
        w: &mut World,
        layouts: HashMap<ItemId, Placement>,
        effects: &mut HashMap<ItemId, Want>,
    ) {
        let Some(send) = w.ext::<ToStage>() else {
            return;
        };
        let mut out = Vec::new();
        let mut current = HashMap::new();
        let before = self.sent.borrow();
        let mut items: Vec<_> = layouts
            .into_iter()
            .filter(|(id, _)| effects.contains_key(id))
            .collect();
        items.sort_unstable_by_key(|(id, _)| *id);
        for (id, placement) in items {
            let Some((program, report, mesh, frozen)) = effects.remove(&id) else {
                continue;
            };
            let face = Face {
                placement,
                program,
                report,
                mesh,
                frozen,
            };
            if before.get(&id) != Some(&face) {
                out.push((id, Some(face.clone())));
            }
            current.insert(id, face);
        }
        out.extend(
            before
                .keys()
                .filter(|id| !current.contains_key(*id))
                .map(|id| (*id, None)),
        );
        drop(before);
        if !out.is_empty() {
            *self.sent.borrow_mut() = current;
            w.notify(self.changed.id);
            (send.0)(out);
        }
    }
    /// The floating face of `id` for a projector's picture of it (stage DR-114): the report
    /// that names its text, its program, whether it is one image, whether it is a mesh effect.
    pub(super) fn projection(&self, id: ItemId) -> Option<((u64, u64), Arc<str>, bool, bool)> {
        self.sent
            .borrow()
            .get(&id)
            .map(|f| (f.report, f.program.clone(), f.frozen, f.mesh))
    }
    pub(super) fn mesh_report(&self, id: ItemId) -> Option<(u64, u64)> {
        self.sent
            .borrow()
            .get(&id)
            .filter(|f| f.mesh)
            .map(|f| f.report)
    }
    pub fn inset(&self, w: &mut World, id: ItemId) -> f32 {
        w.get(self.changed);
        self.sent
            .borrow()
            .get(&id)
            .map_or(0., |face| face.placement.size + face.placement.gap)
    }
}
