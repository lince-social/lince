use std::{
    cell::RefCell,
    sync::{
        Arc,
        atomic::{
            AtomicBool,
            Ordering::{Acquire, Release},
        },
    },
};

#[cfg(feature = "test-driver-async")]
use tokio::sync::Notify;

#[derive(Debug, Default)]
struct State {
    cancelled: AtomicBool,
    #[cfg(feature = "test-driver-async")]
    signal: Notify,
}

thread_local! {
    static ACTIVE: RefCell<Option<Cancellation>> = const { RefCell::new(None) };
}

#[derive(Clone, Debug, Default)]
pub struct Cancellation(Arc<State>);

impl Cancellation {
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Release);
        #[cfg(feature = "test-driver-async")]
        self.0.signal.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Acquire)
    }

    pub fn current() -> Self {
        ACTIVE.with(|active| active.borrow().clone().unwrap_or_default())
    }

    #[cfg(feature = "test-driver-async")]
    pub fn scope<R>(&self, run: impl FnOnce() -> R) -> R {
        struct Restore(Option<Cancellation>);

        impl Drop for Restore {
            fn drop(&mut self) {
                ACTIVE.with(|active| active.replace(self.0.take()));
            }
        }

        let _restore = Restore(ACTIVE.with(|active| active.replace(Some(self.clone()))));
        run()
    }

    #[cfg(feature = "test-driver-async")]
    pub async fn cancelled(&self) {
        let notified = self.0.signal.notified();
        if !self.is_cancelled() {
            notified.await;
        }
    }
}
