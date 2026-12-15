//! Optional presentation feedback. The consumer records a stamp only on a
//! successfully submitted composition. A subsequent host presentation must
//! match that exact output and serial before the producer sees a receipt.
use super::{MediaClock, StreamSource, StreamWriter, Wake, stream};
use crate::time::Ns;
use std::{collections::VecDeque, sync::{Arc, atomic::{AtomicU64, Ordering}}};

const HISTORY: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picture {
    pub sequence: u64,
    pub(super) epoch: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presentation {
    pub picture: Picture,
    pub output: usize,
    pub serial: u64,
    /// Host-reported time. A null host supplies simulated timestamps.
    pub at_ns: Ns,
}

pub(super) struct Feedback {
    receipts: rtrb::Producer<Presentation>,
    pending: VecDeque<(usize, u64, Picture)>,
    missed: Arc<AtomicU64>,
    last: Option<Picture>,
}

pub(super) struct Reports {
    receipts: rtrb::Consumer<Presentation>,
    missed: Arc<AtomicU64>,
}

/// The same exchange as an ordinary stream, with bounded display receipts.
/// No receipt storage or wake is added to existing unindexed streams.
pub fn indexed_stream(clock: Arc<MediaClock>, producer_wake: Arc<Wake>) -> (StreamWriter, StreamSource) {
    let (mut writer, mut source) = stream(clock, producer_wake);
    let (tx, rx) = rtrb::RingBuffer::new(HISTORY);
    let missed = Arc::new(AtomicU64::new(0));
    writer.reports = Some(Reports { receipts: rx, missed: missed.clone() });
    source.feedback = Some(Feedback {
        receipts: tx, pending: VecDeque::with_capacity(HISTORY), missed, last: None,
    });
    (writer, source)
}

impl StreamSource {
    pub fn wants_presentations(&self) -> bool { self.feedback.is_some() }

    /// The host accepted a composition showing this frame. One upload can
    /// serve several outputs, each with its own pending serial.
    pub fn submitted(&mut self, output: usize, serial: u64, picture: Picture) {
        let Some(feedback) = &mut self.feedback else { return };
        if picture.epoch != self.shared.epoch.load(Ordering::Acquire)
            || feedback.last.is_some_and(|p| p.epoch == picture.epoch && p.sequence >= picture.sequence)
        {
            return;
        }
        if feedback.pending.len() >= HISTORY {
            feedback.pending.pop_front();
            feedback.missed.fetch_add(1, Ordering::Relaxed);
        }
        feedback.pending.push_back((output, serial, picture));
    }

    pub fn presented(&mut self, output: usize, serial: u64, at_ns: Ns) {
        let Some(feedback) = &mut self.feedback else { return };
        if feedback.pending.is_empty() { return; }
        let mut matched = None;
        let epoch = self.shared.epoch.load(Ordering::Acquire);
        feedback.pending.retain(|&(o, s, stamp)| {
            if stamp.epoch != epoch { return false; }
            if o != output || s > serial { return true; }
            if s == serial { matched = Some(stamp); }
            false
        });
        let Some(picture) = matched else { return };
        if feedback.last.is_some_and(|p| p.epoch == epoch && p.sequence >= picture.sequence) {
            return;
        }
        // Count each stream sample once, at the first confirmed display.
        feedback.last = Some(picture);
        let event = Presentation { picture, output, serial, at_ns };
        if feedback.receipts.push(event).is_err() {
            feedback.missed.fetch_add(1, Ordering::Relaxed);
        }
        self.shared.producer_wake.notify();
    }
}

impl StreamWriter {
    pub fn presentation(&mut self) -> Option<Presentation> {
        let feedback = self.reports.as_mut()?;
        while let Ok(event) = feedback.receipts.pop() {
            if event.picture.epoch == self.epoch { return Some(event); }
        }
        None
    }

    pub fn lost_presentations(&self) -> u64 {
        self.reports.as_ref().map_or(0, |r| r.missed.load(Ordering::Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::{Layout, PixelFormat};

    #[test]
    fn display_feedback_requires_an_exact_output_and_submitted_serial() {
        let (mut writer, mut source) = indexed_stream(Arc::new(MediaClock::new()), Wake::parked());
        writer.configure(Layout::new(2, 2, PixelFormat::Rgba8).unwrap());
        source.poll(&mut |_| {});
        source.grant(Box::new(vec![0_u8; 16]));
        assert!(writer.publish_indexed(23, 0, &[17; 16]));
        source.poll(&mut |_| {});
        let picture = source.latch(0, &mut |_| {}).unwrap().picture.unwrap();
        assert!(writer.presentation().is_none());
        source.submitted(1, 11, picture);
        source.submitted(0, 12, picture);
        source.presented(0, 11, 100);
        assert!(writer.presentation().is_none());
        source.presented(1, 11, 101);
        source.presented(0, 12, 102);
        let first = writer.presentation().unwrap();
        assert_eq!((first.output, first.serial, first.picture.sequence, first.at_ns), (1, 11, 23, 101));
        assert!(writer.presentation().is_none());
        writer.seek();
        source.submitted(0, 13, picture);
        source.presented(0, 13, 110);
        assert!(writer.presentation().is_none());
        source.grant(Box::new(vec![0_u8; 16]));
        assert!(writer.publish_indexed_before(24, 0, 120, &[1; 16], |_| {}));
        source.poll(&mut |_| {});
        assert!(source.latch(120, &mut |_| {}).is_none());
        assert!(writer.latched_sequence().is_none());
    }
}
