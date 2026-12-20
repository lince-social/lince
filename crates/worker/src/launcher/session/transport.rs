//! FMI can return a checkpoint much larger than the socket buffers.
//! Check the original session deadline and cancellation on *every*
//! transfer, including reads after a length prefix and partial writes.
use super::{Cancel, Worker};
use crate::cgroup::Leaf;
use rustix::event::{PollFd, PollFlags, Timespec};
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::time::Instant;

pub(super) struct Channel<'a> {
    stream: &'a UnixStream,
    deadline: Instant,
    cancel: &'a Cancel,
    leaf: Option<&'a Leaf>,
    pidfd: Option<&'a OwnedFd>,
}

impl<'a> Channel<'a> {
    pub(super) fn new(worker: &'a Worker, deadline: Instant, cancel: &'a Cancel) -> Self {
        Self {
            stream: &worker.channel,
            deadline,
            cancel,
            leaf: worker.leaf.as_ref(),
            pidfd: worker.pidfd.as_ref(),
        }
    }

    pub(super) fn ready(&self) -> io::Result<()> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::other("the session was cancelled"));
        }
        if Instant::now() >= self.deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the session passed its time limit",
            ));
        }
        if self
            .leaf
            .is_some_and(|leaf| leaf.counters().process_limit_hits > 0)
        {
            return Err(io::Error::other("the worker hit its process limit"));
        }
        Ok(())
    }

    fn transfer(
        &self,
        interest: PollFlags,
        mut action: impl FnMut() -> io::Result<usize>,
    ) -> io::Result<usize> {
        loop {
            self.ready()?;
            match action() {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                result => return result,
            }
            let tick = self
                .deadline
                .saturating_duration_since(Instant::now())
                .min(super::super::TICK);
            let timeout = Timespec {
                tv_sec: tick.as_secs() as _,
                tv_nsec: tick.subsec_nanos() as _,
            };
            let mut fds = vec![
                PollFd::new(self.stream, interest),
                PollFd::new(&self.cancel.wait, PollFlags::IN),
            ];
            if let Some(pidfd) = self.pidfd {
                fds.push(PollFd::new(pidfd, PollFlags::IN));
            }
            match rustix::event::poll(&mut fds, Some(&timeout)) {
                Err(rustix::io::Errno::INTR) => continue,
                Err(e) => {
                    return Err(io::Error::other(format!(
                        "waiting for the FMU worker · {e}"
                    )));
                }
                Ok(_) => {}
            }
            // Read any queued final response even when its author has
            // exited in the meantime.
            if !fds[0].revents().contains(interest)
                && (fds[0].revents().intersects(PollFlags::HUP | PollFlags::ERR)
                    || fds.get(2).is_some_and(|fd| !fd.revents().is_empty()))
            {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the worker ended during the call",
                ));
            }
        }
    }
}

impl Read for Channel<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let mut socket = self.stream;
        self.transfer(PollFlags::IN, || socket.read(bytes))
    }
}
impl Write for Channel<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut socket = self.stream;
        self.transfer(PollFlags::OUT, || socket.write(bytes))
    }
    fn flush(&mut self) -> io::Result<()> {
        self.ready()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame;
    use std::time::Duration;

    #[test]
    fn a_partial_fmi_frame_cannot_extend_a_session_or_hide_cancellation() {
        let (driver, mut peer) = UnixStream::pair().unwrap();
        driver.set_nonblocking(true).unwrap();
        let cancel = Cancel::new().unwrap();
        let mut channel = Channel {
            stream: &driver,
            deadline: Instant::now() + Duration::from_millis(20),
            cancel: &cancel,
            leaf: None,
            pidfd: None,
        };
        peer.write_all(&32u32.to_le_bytes()).unwrap();
        peer.write_all(&[0]).unwrap();
        let err = frame::read::<Vec<u8>>(&mut channel).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        channel.deadline = Instant::now() + Duration::from_secs(1);
        cancel.cancel();
        assert!(
            frame::write(&mut channel, &0u8)
                .unwrap_err()
                .to_string()
                .contains("cancelled")
        );
        assert!(
            frame::read::<u8>(&mut channel)
                .unwrap_err()
                .to_string()
                .contains("cancelled")
        );
    }
}
