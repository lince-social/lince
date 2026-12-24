use std::sync::Arc;

use lince_kernel::{
    Advanced, Causality, Clock, Port, PortId, Snapshot, StepError, Stepping, Time, Ty, Value,
};
use lince_wire::stepping::StateHasher;
use lince_world::field::stencil::TypedField;
use lince_world::field::{BrickKey, Frame, SIDE, index};

use crate::rule::CellRule;

pub const GENERATION: Time = 10_000_000;
pub const CLOCK: Clock = Clock::fixed(GENERATION);

pub const X: PortId = 0;
pub const Y: PortId = 1;
pub const PAINT: PortId = 2;
pub const LIVE: PortId = 3;
pub const GENERATION_PORT: PortId = 4;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Pattern {
    width: u32,
    height: u32,
    cells: Vec<u8>,
}

const STATE_CHARS: [char; 4] = ['.', 'a', 'b', 'c'];

impl Pattern {
    pub fn new(width: u32, height: u32) -> Pattern {
        let side = SIDE as u32;
        let (width, height) = (
            width.max(1).div_ceil(side) * side,
            height.max(1).div_ceil(side) * side,
        );
        Pattern {
            width,
            height,
            cells: vec![0; width as usize * height as usize],
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn cells(&self) -> &[u8] {
        &self.cells
    }

    fn at(&self, x: i64, y: i64) -> Option<usize> {
        let inside =
            (0..i64::from(self.width)).contains(&x) && (0..i64::from(self.height)).contains(&y);
        inside.then(|| y as usize * self.width as usize + x as usize)
    }

    pub fn get(&self, x: i64, y: i64) -> u8 {
        self.at(x, y).map_or(0, |i| self.cells[i])
    }

    pub fn set(&mut self, x: i64, y: i64, state: u8) {
        if let Some(i) = self.at(x, y) {
            self.cells[i] = state;
        }
    }

    pub fn place(&mut self, at: [i64; 2], cells: &[[i64; 2]], state: u8) {
        for c in cells {
            self.set(at[0] + c[0], at[1] + c[1], state);
        }
    }

    pub fn live(&self) -> usize {
        self.cells.iter().filter(|&&c| c != 0).count()
    }

    pub fn clamped(mut self, states: usize) -> Pattern {
        let top = states.saturating_sub(1).min(usize::from(u8::MAX)) as u8;
        for c in &mut self.cells {
            *c = (*c).min(top);
        }
        self
    }

    pub fn resized(&self, width: u32, height: u32) -> Pattern {
        let mut p = Pattern::new(width, height);
        for y in 0..i64::from(self.height.min(p.height)) {
            for x in 0..i64::from(self.width.min(p.width)) {
                p.set(x, y, self.get(x, y));
            }
        }
        p
    }

    pub fn scatter(width: u32, height: u32, seed: u64, states: usize, percent: u64) -> Pattern {
        let mut p = Pattern::new(width, height);
        let mut s = seed;
        let others = states.saturating_sub(1).max(1) as u64;
        for c in &mut p.cells {
            let r = splitmix(&mut s);
            if r % 100 < percent {
                *c = (1 + (r >> 32) % others) as u8;
            }
        }
        p
    }

    pub fn encode(&self) -> String {
        let mut out = format!("{}x{}:", self.width, self.height);
        let end = self
            .cells
            .iter()
            .rposition(|&c| c != 0)
            .map_or(0, |i| i + 1);
        let mut i = 0;
        while i < end {
            let c = self.cells[i];
            let run = self.cells[i..end].iter().take_while(|&&d| d == c).count();
            if run > 1 {
                out.push_str(&run.to_string());
            }
            out.push(STATE_CHARS[usize::from(c).min(STATE_CHARS.len() - 1)]);
            i += run;
        }
        out
    }

    pub fn decode(text: &str) -> Option<Pattern> {
        let (size, runs) = text.split_once(':')?;
        let (w, h) = size.split_once('x')?;
        let mut p = Pattern::new(w.trim().parse().ok()?, h.trim().parse().ok()?);
        let mut i = 0usize;
        let mut count = 0usize;
        for ch in runs.chars() {
            if let Some(d) = ch.to_digit(10) {
                count = count.checked_mul(10)?.checked_add(d as usize)?;
                continue;
            }
            let state = STATE_CHARS.iter().position(|&s| s == ch)? as u8;
            let run = count.max(1);
            let end = i.checked_add(run)?;
            p.cells.get_mut(i..end)?.fill(state);
            i = end;
            count = 0;
        }
        Some(p)
    }
}

fn splitmix(s: &mut u64) -> u64 {
    *s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *s;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GardenState {
    pub generation: u64,
    pub pattern: Pattern,
}

impl GardenState {
    pub fn snapshot(self, rule: &CellRule) -> Snapshot {
        Snapshot {
            time: CLOCK.time_of(self.generation),
            hash: hash(rule, self.generation, &self.pattern),
            state: Box::new(self),
        }
    }
}

pub fn hash(rule: &CellRule, generation: u64, pattern: &Pattern) -> u64 {
    let mut h = StateHasher::new();
    h.bytes(rule.table());
    h.u32(pattern.width);
    h.u32(pattern.height);
    h.u64(generation);
    h.bytes(&pattern.cells);
    h.finish()
}

pub struct Garden {
    name: String,
    rule: Arc<CellRule>,
    width: u32,
    height: u32,
    field: TypedField,
    generation: u64,
    still: bool,
    at: [i64; 2],
    live: i64,
    ports: Vec<Port>,
}

impl std::fmt::Debug for Garden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Garden")
            .field("name", &self.name)
            .field("rule", &self.rule.name())
            .field("width", &self.width)
            .field("height", &self.height)
            .field("generation", &self.generation)
            .field("live", &self.live)
            .finish_non_exhaustive()
    }
}

impl Garden {
    pub fn new(name: &str, rule: Arc<CellRule>, pattern: &Pattern) -> Garden {
        let mut field = TypedField::new(Frame::default(), 1.0, "1", 1, 0.0);
        let side = SIDE as u32;
        for by in 0..pattern.height / side {
            for bx in 0..pattern.width / side {
                field.activate(BrickKey([bx as i32, by as i32, 0]));
            }
        }
        let int = |name: &str| Port::input(name, Ty::Int);
        let mut g = Garden {
            name: name.to_string(),
            rule,
            width: pattern.width,
            height: pattern.height,
            field,
            generation: 0,
            still: false,
            at: [0, 0],
            live: 0,
            ports: vec![
                int("x"),
                int("y"),
                int("paint"),
                Port::output("live", Ty::Int),
                Port::output("generation", Ty::Int),
            ],
        };
        g.load(pattern);
        g
    }

    fn load(&mut self, pattern: &Pattern) {
        let top = (self.rule.states() - 1) as u8;
        for y in 0..i64::from(self.height) {
            for x in 0..i64::from(self.width) {
                let v = pattern.get(x, y).min(top);
                self.field.set([x as i32, y as i32, 0], 0, f32::from(v));
            }
        }
        self.live = self.count_live() as i64;
        self.still = false;
    }

    pub fn pattern(&self) -> Pattern {
        let mut p = Pattern::new(self.width, self.height);
        self.each_cell(|x, y, v| p.set(x, y, v));
        p
    }

    fn each_cell(&self, mut f: impl FnMut(i64, i64, u8)) {
        let side = SIDE as u32;
        for by in 0..self.height / side {
            for bx in 0..self.width / side {
                let Some(samples) = self.field.brick(BrickKey([bx as i32, by as i32, 0]), 0) else {
                    continue;
                };
                for j in 0..SIDE {
                    for i in 0..SIDE {
                        let v = samples[index(i, j, 0)];
                        f(
                            i64::from(bx * side) + i as i64,
                            i64::from(by * side) + j as i64,
                            v as u8,
                        );
                    }
                }
            }
        }
    }

    fn count_live(&self) -> usize {
        let mut n = 0usize;
        self.each_cell(|_, _, v| n += usize::from(v != 0));
        n
    }

    pub fn rule(&self) -> &CellRule {
        &self.rule
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn live(&self) -> i64 {
        self.live
    }

    pub fn at_rest(&self) -> bool {
        self.still
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn cell(&self, x: i64, y: i64) -> u8 {
        if (0..i64::from(self.width)).contains(&x) && (0..i64::from(self.height)).contains(&y) {
            self.field.get([x as i32, y as i32, 0], 0) as u8
        } else {
            0
        }
    }

    fn paint(&mut self, x: i64, y: i64, state: i64) {
        let inside =
            (0..i64::from(self.width)).contains(&x) && (0..i64::from(self.height)).contains(&y);
        if !inside || !(0..self.rule.states() as i64).contains(&state) {
            return;
        }
        let old = self.cell(x, y);
        let new = state as u8;
        if old == new {
            return;
        }
        self.field.set([x as i32, y as i32, 0], 0, f32::from(new));
        self.live += i64::from(new != 0) - i64::from(old != 0);
        self.still = false;
    }

    fn generate(&mut self) {
        self.field.step(&*self.rule);
        self.generation += 1;
        self.still = !self.field.changed();
        self.live = self.count_live() as i64;
    }
}

impl Stepping for Garden {
    fn name(&self) -> &str {
        &self.name
    }

    fn clock(&self) -> Clock {
        CLOCK
    }

    fn ports(&self) -> &[Port] {
        &self.ports
    }

    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        vec![(PAINT, LIVE)]
    }

    fn now(&self) -> Time {
        CLOCK.time_of(self.generation)
    }

    fn next_due(&self) -> Option<Time> {
        if self.still {
            None
        } else {
            Some(CLOCK.time_of(self.generation + 1))
        }
    }

    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        let p = self
            .ports
            .get(port as usize)
            .ok_or(StepError::NoSuchPort(port))?;
        if p.causality != Causality::Input {
            return Err(StepError::NotAnInput(port));
        }
        let Value::Int(v) = value else {
            return Err(StepError::WrongType {
                port,
                expected: p.ty,
            });
        };
        match port {
            X => self.at[0] = v,
            Y => self.at[1] = v,
            _ => self.paint(self.at[0], self.at[1], v),
        }
        Ok(())
    }

    fn output(&self, port: PortId) -> Option<Value> {
        match port {
            LIVE => Some(Value::Int(self.live)),
            GENERATION_PORT => Some(Value::Int(self.generation as i64)),
            _ => None,
        }
    }

    fn advance_to(&mut self, t: Time) -> Advanced {
        let target = CLOCK.ticks_at(t);
        let mut work = 0u32;
        while self.generation < target {
            if self.still {
                self.generation = target;
                break;
            }
            self.generate();
            work = work.saturating_add(1);
        }
        Advanced {
            reached: self.now(),
            work,
        }
    }

    fn get_state(&self) -> Snapshot {
        GardenState {
            generation: self.generation,
            pattern: self.pattern(),
        }
        .snapshot(&self.rule)
    }

    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
        let Some(s) = snapshot.state.downcast_ref::<GardenState>() else {
            return Err(StepError::ForeignSnapshot);
        };
        if s.pattern.width != self.width || s.pattern.height != self.height {
            return Err(StepError::ForeignSnapshot);
        }
        self.load(&s.pattern);
        self.generation = s.generation;
        Ok(())
    }

    fn state_hash(&self) -> u64 {
        hash(&self.rule, self.generation, &self.pattern())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_reads_back_from_its_text() {
        let mut p = Pattern::new(20, 9);
        assert_eq!((p.width(), p.height()), (24, 16), "whole bricks");
        p.place([3, 2], &[[0, 0], [1, 0], [2, 0]], 1);
        p.set(23, 15, 2);
        let text = p.encode();
        assert!(text.starts_with("24x16:"));
        assert_eq!(Pattern::decode(&text), Some(p.clone()));
        assert_eq!(Pattern::decode("8x8:"), Some(Pattern::new(8, 8)));
        assert_eq!(
            Pattern::decode("8x8:65a"),
            None,
            "more cells than the region"
        );
        assert_eq!(Pattern::decode("8x8:z"), None);
        assert_eq!(p.live(), 4);
        assert_eq!(p.clone().clamped(2).get(23, 15), 1);
        assert_eq!(p.resized(8, 8).live(), 3);
    }

    #[test]
    fn a_scatter_is_the_same_for_the_same_seed() {
        let a = Pattern::scatter(64, 64, 7, 3, 30);
        assert_eq!(a, Pattern::scatter(64, 64, 7, 3, 30));
        assert_ne!(a, Pattern::scatter(64, 64, 8, 3, 30));
        assert!(a.cells().iter().all(|&c| c <= 2));
        let live = a.live();
        assert!(
            (64 * 64 * 20 / 100..64 * 64 * 40 / 100).contains(&live),
            "{live}"
        );
    }
}
