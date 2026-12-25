use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};

pin_project_lite::pin_project! {
    struct SharedPoll<F: Future> {
        #[pin]
        future: F,
        poll: fn(Pin<&mut F>, &mut Context<'_>) -> Poll<F::Output>,
    }
}

impl<F: Future> Future for SharedPoll<F> {
    type Output = F::Output;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.project();
        (this.poll)(this.future, context)
    }
}

pub fn shared_poll<F: Future>(future: F) -> impl Future<Output = F::Output> {
    SharedPoll {
        future,
        poll: F::poll,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, marker::PhantomPinned, pin::pin, task::Waker};

    struct Pending<'a> {
        polls: Cell<usize>,
        drops: &'a Cell<usize>,
        address: Cell<*const Self>,
        _pin: PhantomPinned,
    }

    impl Future for Pending<'_> {
        type Output = usize;

        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<usize> {
            let polls = self.polls.get();
            let current = self.as_ref().get_ref() as *const _;
            if polls == 0 {
                self.address.set(current);
            } else {
                assert_eq!(self.address.get(), current);
            }
            self.polls.set(polls + 1);
            if polls == 0 {
                cx.waker().wake_by_ref();
                Poll::Pending
            } else {
                Poll::Ready(polls + 1)
            }
        }
    }

    impl Drop for Pending<'_> {
        fn drop(&mut self) {
            self.drops.set(self.drops.get() + 1);
        }
    }

    #[test]
    fn polling_and_cancelling_preserve_the_pinned_future() {
        let drops = Cell::new(0);
        let mut context = Context::from_waker(Waker::noop());
        for finish in [false, true] {
            let future = Pending {
                polls: Cell::new(0),
                drops: &drops,
                address: Cell::new(std::ptr::null()),
                _pin: PhantomPinned,
            };
            let size = size_of_val(&future);
            let mut wrapped = pin!(shared_poll(future));
            assert_eq!(size_of_val(&*wrapped), size + size_of::<usize>());
            assert_eq!(wrapped.as_mut().poll(&mut context), Poll::Pending);
            if finish {
                assert_eq!(wrapped.as_mut().poll(&mut context), Poll::Ready(2));
            }
        }
        assert_eq!(drops.get(), 2);
    }
}
