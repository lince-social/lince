//! One settled sample per rising edge. Include ready/valid and writeback
//! enables, so a delayed request cannot look like multiple memory effects.
use super::*;
use lince_mixed_signal::hdl::{
    capture,
    sv::{Signal, Word, pixels::Track},
};
pub(super) struct Wave {
    period: u32,
    times: Vec<u64>,
    tracks: Vec<Track>,
}
#[derive(Default)]
pub(super) struct Edge {
    pub phase: u8,
    pub pc: u32,
    pub instruction: Option<u32>,
    pub memory: Option<Memory>,
    pub ready: bool,
    pub register: Option<(u8, u32)>,
    pub retire: bool,
    pub cause: Option<u32>,
}
impl Wave {
    pub(super) fn new(period: u32) -> Self {
        let tracks = [
            ("cycle", 32),
            ("phase", 3),
            ("pc", 32),
            ("instruction", 32),
            ("bus.valid", 1),
            ("bus.ready", 1),
            ("bus.address", 32),
            ("bus.bytes", 3),
            ("bus.write", 1),
            ("bus.data", 32),
            ("writeback.enable", 1),
            ("writeback.rd", 5),
            ("writeback.data", 32),
            ("retire", 1),
            ("trap", 1),
            ("cause", 32),
        ]
        .into_iter()
        .map(|(name, width)| Track {
            signal: Signal {
                name: name.into(),
                width,
                direction: None,
                declaration: 0,
                operation: None,
            },
            values: String::new(),
        })
        .collect();
        Self {
            period,
            times: vec![],
            tracks,
        }
    }
    pub(super) fn cycles(&self) -> u64 {
        self.times.len() as u64
    }
    pub(super) fn edge(&mut self, e: Edge) {
        self.times
            .push((self.cycles() + 1) * u64::from(self.period));
        let m = e.memory;
        let values = [
            Some(self.cycles() as u32),
            Some(e.phase.into()),
            Some(e.pc),
            e.instruction,
            Some(m.is_some() as u32),
            Some(e.ready as u32),
            m.map(|m| m.address),
            m.map(|m| m.bytes.into()),
            m.map(|m| m.write as u32),
            m.filter(|m| m.write || e.ready).map(|m| m.data),
            Some(e.register.is_some() as u32),
            e.register.map(|r| r.0.into()),
            e.register.map(|r| r.1),
            Some(e.retire as u32),
            Some(e.cause.is_some() as u32),
            e.cause,
        ];
        for (t, v) in self.tracks.iter_mut().zip(values) {
            let width = t.signal.width;
            let w = v.map_or_else(|| Word::unknown(width), |n| Word::unsigned(width, n.into()));
            t.values.push_str(&w.text())
        }
    }
    pub(super) fn write(self) -> Result<Vec<u8>, String> {
        capture::write_tracks(&self.tracks, &self.times, "rv32")
    }
}
