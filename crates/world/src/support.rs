#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Generation {
    pub source: u64,
    pub serial: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offer {
    Staged(Generation),
    Obsolete { source: u64, newest: u64 },
}

#[derive(Clone, Debug)]
pub struct Channel<T> {
    newest: u64,
    serial: u64,
    active: Option<(Generation, T)>,
    staged: Option<(Generation, T)>,
    retired: u64,
    refused: u64,
}

impl<T> Default for Channel<T> {
    fn default() -> Self {
        Channel {
            newest: 0,
            serial: 0,
            active: None,
            staged: None,
            retired: 0,
            refused: 0,
        }
    }
}

impl<T> Channel<T> {
    pub fn new() -> Channel<T> {
        Channel::default()
    }

    pub fn newest(&self) -> u64 {
        self.newest
    }

    pub fn revise(&mut self, source: u64) -> bool {
        if source <= self.newest {
            return false;
        }
        self.newest = source;
        if self.staged.as_ref().is_some_and(|(g, _)| g.source < source) {
            self.staged = None;
            self.retired += 1;
        }
        true
    }

    pub fn offer(&mut self, source: u64, product: T) -> Offer {
        let held =
            |slot: &Option<(Generation, T)>| slot.as_ref().is_some_and(|(g, _)| g.source >= source);
        if source < self.newest || held(&self.active) || held(&self.staged) {
            self.refused += 1;
            return Offer::Obsolete {
                source,
                newest: self.newest,
            };
        }
        self.newest = source;
        self.serial += 1;
        let generation = Generation {
            source,
            serial: self.serial,
        };
        if self.staged.replace((generation, product)).is_some() {
            self.retired += 1;
        }
        Offer::Staged(generation)
    }

    pub fn commit(&mut self) -> Option<Generation> {
        let (generation, product) = self.staged.take()?;
        if self.active.replace((generation, product)).is_some() {
            self.retired += 1;
        }
        Some(generation)
    }

    pub fn active(&self) -> Option<(Generation, &T)> {
        self.active.as_ref().map(|(g, p)| (*g, p))
    }

    pub fn staged(&self) -> Option<Generation> {
        self.staged.as_ref().map(|(g, _)| *g)
    }

    pub fn retired(&self) -> u64 {
        self.retired
    }

    pub fn refused(&self) -> u64 {
        self.refused
    }
}

#[derive(Clone, Debug)]
pub struct Published<R, C> {
    pub render: Channel<R>,
    pub collision: Channel<C>,
}

impl<R, C> Default for Published<R, C> {
    fn default() -> Self {
        Published {
            render: Channel::default(),
            collision: Channel::default(),
        }
    }
}

impl<R, C> Published<R, C> {
    pub fn new() -> Published<R, C> {
        Published::default()
    }

    pub fn revise(&mut self, source: u64) {
        self.render.revise(source);
        self.collision.revise(source);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_product_for_a_superseded_source_never_becomes_active() {
        let mut c: Channel<&str> = Channel::new();
        assert_eq!(
            c.offer(1, "first"),
            Offer::Staged(Generation {
                source: 1,
                serial: 1
            })
        );
        assert_eq!(c.commit().map(|g| g.source), Some(1));
        assert!(c.revise(2));
        assert!(c.revise(3));
        assert!(!c.revise(2), "an older revision is not newer");
        assert_eq!(c.commit(), None, "nothing ready: the old product stays");
        assert_eq!(c.active().map(|(g, p)| (g.source, *p)), Some((1, "first")));
        assert_eq!(
            c.offer(2, "late"),
            Offer::Obsolete {
                source: 2,
                newest: 3
            }
        );
        assert_eq!(c.commit(), None);
        assert_eq!(c.active().map(|(g, _)| g.source), Some(1));
        assert!(matches!(c.offer(3, "third"), Offer::Staged(_)));
        assert!(matches!(c.offer(3, "again"), Offer::Obsolete { .. }));
        assert_eq!(c.commit().map(|g| (g.source, g.serial)), Some((3, 2)));
        assert!(matches!(c.offer(2, "late"), Offer::Obsolete { .. }));
        assert!(matches!(c.offer(3, "again"), Offer::Obsolete { .. }));
        assert_eq!(c.active().map(|(g, p)| (g.source, *p)), Some((3, "third")));
        assert_eq!((c.retired(), c.refused()), (1, 4));
    }

    #[test]
    fn a_newer_revision_retires_a_staged_product_and_render_and_collision_commit_apart() {
        let mut p: Published<u32, u32> = Published::new();
        assert!(matches!(p.render.offer(1, 10), Offer::Staged(_)));
        assert!(matches!(p.collision.offer(1, 100), Offer::Staged(_)));
        assert!(p.render.commit().is_some());
        assert_eq!(p.render.active().map(|(_, v)| *v), Some(10));
        assert!(p.collision.active().is_none());
        assert_eq!(p.collision.staged().map(|g| g.source), Some(1));
        p.revise(2);
        assert_eq!(p.collision.staged(), None);
        assert_eq!(p.collision.retired(), 1);
        assert_eq!(p.collision.commit(), None);
        assert_eq!(
            p.render.active().map(|(g, _)| g.source),
            Some(1),
            "still drawn"
        );
        assert!(matches!(p.collision.offer(2, 200), Offer::Staged(_)));
        assert_eq!(p.collision.commit().map(|g| g.source), Some(2));
        assert_eq!(p.collision.active().map(|(_, v)| *v), Some(200));
        assert_eq!(p.render.newest(), 2);
    }
}
