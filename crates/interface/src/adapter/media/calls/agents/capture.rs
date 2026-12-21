//! One detector per sending device. Echo cancellation and source selection
//! happen upstream. Capture never waits for inference or a network reply.
use super::{Input, Output, People, mpsc, watch};
use crate::adapter::fiote::{Event, acoustic::Gate};
use cell::fiote_communication::speech::{self, segment, wake};
use lince_media::native::session::UtteranceFrame;
use std::{collections::BTreeMap, sync::mpsc::Receiver};

pub(super) struct Capture {
    pub people: People,
    pub input: mpsc::Sender<Input>,
    pub output: mpsc::Sender<Output>,
    pub stop: watch::Sender<u64>,
    pub local: bool,
    pub wake: Option<wake::Profile>,
}

struct Channel {
    detector: segment::Segmenter,
    gate: Option<Gate>,
}

fn reduce(samples: &[i16]) -> Vec<f32> {
    samples
        .chunks_exact(3)
        .map(|v| (f32::from(v[0]) + f32::from(v[1]) + f32::from(v[2])) / (32768. * 3.))
        .collect()
}

impl Capture {
    pub fn run(self, frames: Receiver<UtteranceFrame>) {
        let mut channels = BTreeMap::new();
        while let Ok(frame) = frames.recv() {
            if self.input.is_closed() {
                break;
            }
            let id = frame.participant;
            let Some(speaker) = self.people.get(&id) else {
                continue;
            };
            let channel = channels.entry(id.clone()).or_insert_with(|| {
                let gate = self.wake.clone().and_then(|p| match Gate::new(p, 1) {
                    Ok(gate) => Some(gate),
                    Err(e) => {
                        let _ = self.output.try_send(Output::Note(e));
                        None
                    }
                });
                Channel {
                    detector: segment::Segmenter::continuous(),
                    gate,
                }
            });
            if let Err(e) = self.feed(channel, &id, speaker, &reduce(&frame.pcm)) {
                let _ = self.output.try_send(Output::Note(e));
            }
        }
    }

    fn feed(
        &self,
        channel: &mut Channel,
        id: &str,
        speaker: &str,
        samples: &[f32],
    ) -> Result<(), String> {
        let queue = |samples, wake| {
            self.input
                .try_send(Input::Speech {
                    id: id.to_string(),
                    speaker: speaker.to_string(),
                    samples,
                    wake,
                })
                .map_err(|_| "Call transcript has a gap. The recognizer is behind.".to_string())
        };
        let started = channel.detector.capturing();
        let events = channel.detector.push(samples)?;
        if !started && channel.detector.capturing() {
            self.stop.send_modify(|id| *id += 1);
            let _ = self.output.try_send(Output::Interrupt);
        }
        if self.local {
            for event in events {
                if let segment::Event::Utterance { samples, .. } = event {
                    queue(samples, false)?;
                }
            }
        }
        if let Some(gate) = &mut channel.gate {
            for event in gate.push(samples)? {
                match event {
                    Event::WokenSegment { audio, .. } => {
                        queue(speech::decode_audio(&audio)?, true)?
                    }
                    Event::Notice(n) => {
                        let _ = self.output.try_send(Output::Note(n));
                    }
                    Event::Segment { .. } => {}
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_mic_frame_is_ten_milliseconds_at_the_recognizers_rate() {
        assert_eq!(reduce(&[i16::MIN; 480]), vec![-1.; 160]);
        assert_eq!(reduce(&[100, 0, -100]), vec![0.]);
    }
}
