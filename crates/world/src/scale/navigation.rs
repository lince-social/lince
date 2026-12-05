//! Bounded navigation between declared, permitted occurrence views. The host
//! resolves saved view ids against its current source and permission revision.
use super::frame::FrameKey;
use std::collections::VecDeque;

/// Registry key for one occurrence's saved relative framing and focus intent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ViewId {
    pub subject: FrameKey,
    pub context: u64,
}

pub const HISTORY: usize = 16;
pub const PREFETCH: usize = 2;

pub trait Views {
    /// A declaration may be absent, offline or currently private.
    fn available(&self, id: ViewId) -> bool;
    fn inside(&self, from: ViewId, target: ViewId) -> bool;
    fn surroundings(&self, from: ViewId) -> Option<ViewId>;
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    NoCurrentView,
    NoDeclaredInterior,
    NoSurroundings,
    NoHistory,
    Unavailable,
    Editing,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    pub view: ViewId,
    pub immediate: bool,
}

/// One desktop view's navigation state; owns no source payload, camera or lease.
pub struct Navigation {
    current: Option<ViewId>,
    history: VecDeque<ViewId>,
}
impl Navigation {
    pub fn new(initial: ViewId, views: &impl Views) -> Result<Self, Failure> {
        if !views.available(initial) {
            return Err(Failure::Unavailable);
        }
        Ok(Self {
            current: Some(initial),
            history: VecDeque::with_capacity(HISTORY),
        })
    }
    pub fn current(&self) -> Option<ViewId> {
        self.current
    }
    fn go(
        &mut self,
        target: ViewId,
        views: &impl Views,
        reduced_motion: bool,
        editing: bool,
    ) -> Result<Change, Failure> {
        if editing {
            return Err(Failure::Editing);
        }
        if !views.available(target) {
            return Err(Failure::Unavailable);
        }
        if self.current != Some(target) {
            if let Some(previous) = self.current {
                if self.history.len() == HISTORY {
                    self.history.pop_front();
                }
                self.history.push_back(previous);
            }
            self.current = Some(target);
        }
        Ok(Change {
            view: target,
            immediate: reduced_motion,
        })
    }
    pub fn enter(
        &mut self,
        target: ViewId,
        views: &impl Views,
        reduced_motion: bool,
        editing: bool,
    ) -> Result<Change, Failure> {
        let from = self.current.ok_or(Failure::NoCurrentView)?;
        if !views.available(from) {
            return Err(Failure::Unavailable);
        }
        if !views.inside(from, target) {
            return Err(Failure::NoDeclaredInterior);
        }
        self.go(target, views, reduced_motion, editing)
    }
    pub fn surroundings(
        &mut self,
        views: &impl Views,
        reduced_motion: bool,
        editing: bool,
    ) -> Result<Change, Failure> {
        let from = self.current.ok_or(Failure::NoCurrentView)?;
        if !views.available(from) {
            return Err(Failure::Unavailable);
        }
        let target = views.surroundings(from).ok_or(Failure::NoSurroundings)?;
        self.go(target, views, reduced_motion, editing)
    }
    pub fn back(
        &mut self,
        views: &impl Views,
        reduced_motion: bool,
        editing: bool,
    ) -> Result<Change, Failure> {
        if editing {
            return Err(Failure::Editing);
        }
        while let Some(id) = self.history.pop_back() {
            if views.available(id) {
                self.current = Some(id);
                return Ok(Change {
                    view: id,
                    immediate: reduced_motion,
                });
            }
        }
        Err(Failure::NoHistory)
    }
    pub fn recover(&mut self, views: &impl Views, fallback: Option<ViewId>) -> Option<ViewId> {
        self.history.retain(|id| views.available(*id));
        if !self.current.is_some_and(|id| views.available(id)) {
            self.current = self
                .history
                .pop_back()
                .or_else(|| fallback.filter(|id| views.available(*id)));
        }
        self.current
    }
    /// At most two permitted declared neighbours, even if the caller supplies a large list.
    pub fn prefetch(&self, views: &impl Views, candidates: &[ViewId]) -> Vec<ViewId> {
        let mut ids = Vec::new();
        if let Some(from) = self.current.filter(|id| views.available(*id)) {
            for &id in candidates {
                if !ids.contains(&id) && views.inside(from, id) && views.available(id) {
                    ids.push(id);
                    if ids.len() == PREFETCH {
                        break;
                    }
                }
            }
        }
        ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Map(u64);
    fn v(context: u64) -> ViewId {
        ViewId {
            subject: FrameKey(10),
            context,
        }
    }
    impl Views for Map {
        fn available(&self, id: ViewId) -> bool {
            id.context < self.0
        }
        fn inside(&self, a: ViewId, b: ViewId) -> bool {
            b.context == a.context + 1
        }
        fn surroundings(&self, a: ViewId) -> Option<ViewId> {
            Some(v(a.context.checked_sub(1)?))
        }
    }
    #[test]
    fn return_restores_context_and_revocation_removes_unreadable_entries() {
        let map = Map(100);
        let mut n = Navigation::new(v(0), &map).unwrap();
        assert_eq!(
            n.enter(v(8), &map, false, false),
            Err(Failure::NoDeclaredInterior)
        );
        for i in 1..=25 {
            assert!(n.enter(v(i), &map, true, false).unwrap().immediate);
        }
        assert_eq!(n.history.len(), HISTORY);
        assert_eq!(n.back(&map, false, false).unwrap().view, v(24));
        assert_eq!(n.recover(&Map(20), None), Some(v(19)));
    }
}
