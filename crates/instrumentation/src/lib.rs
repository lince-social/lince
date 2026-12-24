use std::time::Duration;

#[derive(Debug)]
pub enum Reading {
    Elapsed(&'static str, Duration),
    Count(&'static str, u64),
    Mark(&'static str, u64),
}

pub type Observer = fn(Reading);

#[cfg(feature = "measure")]
mod observed {
    use super::{Observer, Reading};
    use std::{
        collections::hash_map::RandomState,
        fmt::{self, Debug},
        hash::BuildHasher,
        sync::OnceLock,
        time::Instant,
    };

    static OBSERVER: OnceLock<Observer> = OnceLock::new();

    pub fn install(observer: Observer) -> bool {
        OBSERVER.set(observer).is_ok()
    }

    pub fn add(name: &'static str, count: u64) {
        if let Some(observer) = OBSERVER.get() {
            observer(Reading::Count(name, count));
        }
    }

    #[derive(Clone, Copy, Default)]
    pub struct Operation(Option<(Observer, u64)>);

    impl Debug for Operation {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter
                .debug_struct("Operation")
                .field("id", &self.id())
                .finish()
        }
    }

    impl Operation {
        pub fn new(identity: &str) -> Self {
            Self::with_observer(identity, OBSERVER.get().copied())
        }

        pub(crate) fn with_observer(identity: &str, observer: Option<Observer>) -> Self {
            static HASHER: OnceLock<RandomState> = OnceLock::new();
            Self(observer.map(|observer| {
                (
                    observer,
                    HASHER.get_or_init(RandomState::new).hash_one(identity),
                )
            }))
        }

        pub fn id(self) -> Option<u64> {
            self.0.map(|(_, identity)| identity)
        }

        pub fn mark(self, name: &'static str) {
            if let Some((observer, identity)) = self.0 {
                observer(Reading::Mark(name, identity));
            }
        }
    }

    pub struct Span {
        name: &'static str,
        started: Option<(Observer, Instant)>,
    }

    impl Debug for Span {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter
                .debug_struct("Span")
                .field("name", &self.name)
                .field("active", &self.started.is_some())
                .finish()
        }
    }

    impl Span {
        pub fn new(name: &'static str) -> Self {
            Self::with_observer(name, OBSERVER.get().copied())
        }

        pub(crate) fn with_observer(name: &'static str, observer: Option<Observer>) -> Self {
            Self {
                name,
                started: observer.map(|observer| (observer, Instant::now())),
            }
        }
    }

    impl Drop for Span {
        fn drop(&mut self) {
            if let Some((observer, started)) = self.started {
                observer(Reading::Elapsed(self.name, started.elapsed()));
            }
        }
    }
}

#[cfg(feature = "measure")]
pub use observed::{Operation, Span, add, install};

#[cfg(not(feature = "measure"))]
mod quiet {
    use super::Observer;

    pub fn install(_observer: Observer) -> bool {
        false
    }

    #[inline(always)]
    pub fn add(_name: &'static str, _count: u64) {}

    #[derive(Clone, Copy, Default, Debug)]
    pub struct Operation;

    impl Operation {
        #[inline(always)]
        pub fn new(_identity: &str) -> Self {
            Self
        }

        #[inline(always)]
        pub fn id(self) -> Option<u64> {
            None
        }

        #[inline(always)]
        pub fn mark(self, _name: &'static str) {}
    }

    #[derive(Debug)]
    pub struct Span;

    impl Span {
        #[inline(always)]
        pub fn new(_name: &'static str) -> Self {
            Self
        }
    }
}

#[cfg(not(feature = "measure"))]
pub use quiet::{Operation, Span, add, install};

#[cfg(all(test, feature = "measure"))]
mod tests;
