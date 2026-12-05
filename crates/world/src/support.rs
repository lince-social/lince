//! Purpose-specific products of one source, published apart (Workspace stage 032; 08.T03, R0333,
//! R0887).
//!
//! A source (a field's bricks, a room, a model) gives a render product and a collision product.
//! Each is published on its own [`Channel`], stamped with a [`Generation`]: the source revision it
//! was made from and its place among that channel's products. The render channel commits at the
//! next frame; the collision channel commits only at a physics step boundary, so the support
//! under a body changes between two steps, never during one. [`products`](crate::products)
//! shares what is made by source key; this module says which product of a purpose is current.
//!
//! Rules (R0333, R0887):
//! - **A newer source revision** ([`Channel::revise`]) retires a staged product of an older one;
//!   the active product stays usable until its replacement commits.
//! - **An obsolete product is refused** ([`Channel::offer`]): one made from a revision older than
//!   the newest accepted, or not newer than the one active or staged. A bake that finishes late
//!   for a superseded source can never become active.
//! - **Commit** ([`Channel::commit`]) makes the staged product active and retires the one it
//!   replaces; nothing is lost before the replacement is ready.

/// A product's generation: the source revision it was made from, and its serial among the
/// products its channel has staged (from 1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Generation {
    pub source: u64,
    pub serial: u64,
}

/// What became of an offered product.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offer {
    /// Staged: it becomes active at the channel's next commit.
    Staged(Generation),
    /// Refused: made from source revision `source`, while the newest accepted is `newest` (or a
    /// product of that revision is already active or staged).
    Obsolete { source: u64, newest: u64 },
}

/// One purpose's products of one source: the one active, the one staged for the next boundary.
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

    /// The newest source revision accepted.
    pub fn newest(&self) -> u64 {
        self.newest
    }

    /// A newer source revision accepted: a staged product of an older revision is retired (the
    /// active one stays until its replacement commits). False for a revision not newer.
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

    /// Offers a product made from source revision `source`: staged for the next commit, or
    /// refused when obsolete. A revision newer than any accepted is accepted with it.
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

    /// The boundary: the staged product becomes active and the one it replaces is retired. The
    /// new active generation, or `None` when nothing was staged.
    pub fn commit(&mut self) -> Option<Generation> {
        let (generation, product) = self.staged.take()?;
        if self.active.replace((generation, product)).is_some() {
            self.retired += 1;
        }
        Some(generation)
    }

    /// The product in use and its generation.
    pub fn active(&self) -> Option<(Generation, &T)> {
        self.active.as_ref().map(|(g, p)| (*g, p))
    }

    /// The staged product's generation.
    pub fn staged(&self) -> Option<Generation> {
        self.staged.as_ref().map(|(g, _)| *g)
    }

    /// Products retired: replaced at a commit, or staged and superseded before one.
    pub fn retired(&self) -> u64 {
        self.retired
    }

    /// Products refused as obsolete.
    pub fn refused(&self) -> u64 {
        self.refused
    }
}

/// A source's render and collision products, each on its own channel.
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

    /// A newer source revision accepted, on both channels.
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
        // Two edits; the bake of revision 2 is still running when revision 3 is accepted.
        assert!(c.revise(2));
        assert!(c.revise(3));
        assert!(!c.revise(2), "an older revision is not newer");
        assert_eq!(c.commit(), None, "nothing ready: the old product stays");
        assert_eq!(c.active().map(|(g, p)| (g.source, *p)), Some((1, "first")));
        // Revision 2's bake finishes late: refused, at every later time too.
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
        // The frame takes the render product; the physics boundary has not come yet.
        assert!(p.render.commit().is_some());
        assert_eq!(p.render.active().map(|(_, v)| *v), Some(10));
        assert!(p.collision.active().is_none());
        assert_eq!(p.collision.staged().map(|g| g.source), Some(1));
        // A newer revision before the boundary retires the staged collision product.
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
