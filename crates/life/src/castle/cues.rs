use super::entries::{Category, Entry, Origin};
use super::{SoundDef, SoundMode};
use crate::clock::Clock;
use lince_content::bus::{MutationId, RecordId};
use lince_content::reactive::{RtExt, Signal};
use lince_content::runs::RunState;
use lince_content::vocab::ItemId;
use lince_content::world::{TimerId, World};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

const BLIP_HZ: f32 = 660.0;
const BLIP_PART: u32 = 12;
const BLIP_RATE: u32 = 48_000;
const LATE_MS: i64 = 5_000;
const LONGEST_WAIT_MS: i64 = 60_000;
const TEST_TITLE: &str = "Time Castle";

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    Occurrence(Arc<str>, i64),
    Record(RecordId, i64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub key: Key,
    pub at_ms: i64,
    pub title: Arc<str>,
    pub projected: bool,
    pub sound: SoundDef,
}

pub fn of_entry(e: &Entry, sound: &SoundDef) -> Option<Cue> {
    if e.category == Category::AllDay || e.queue.is_some() {
        return None;
    }
    let key = match (&e.rule, e.intended_ms) {
        (Some(rule), Some(at)) => Key::Occurrence(rule.clone(), at),
        _ => Key::Record(e.record, e.from_ms),
    };
    Some(Cue {
        key,
        at_ms: e.from_ms,
        title: e.title.clone(),
        projected: e.preview || e.origin == Origin::Projection,
        sound: sound.clone(),
    })
}

pub fn of_entries(es: &[Entry], sound: &SoundDef) -> Vec<Cue> {
    es.iter().filter_map(|e| of_entry(e, sound)).collect()
}

pub fn blip(rate: u32) -> Vec<f32> {
    let count = (rate / BLIP_PART).max(1);
    (0..count)
        .map(|i| {
            let t = i as f32 / rate.max(1) as f32;
            let envelope = (std::f32::consts::PI * i as f32 / count as f32)
                .sin()
                .powi(2);
            (std::f32::consts::TAU * BLIP_HZ * t).sin() * envelope * 0.18
        })
        .collect()
}

struct Held {
    last_ms: i64,
    cues: Vec<Cue>,
}

#[derive(Default)]
pub struct Queue {
    held: BTreeMap<ItemId, Held>,
    played: HashSet<Key>,
}

impl Queue {
    pub fn refresh(&mut self, clock: ItemId, now: i64, mut cues: Vec<Cue>) {
        cues.sort_by(|a, b| a.at_ms.cmp(&b.at_ms).then_with(|| a.key.cmp(&b.key)));
        let last_ms = self.held.get(&clock).map_or(now, |h| h.last_ms);
        self.held.insert(clock, Held { last_ms, cues });
    }

    pub fn remove(&mut self, clock: ItemId) -> bool {
        self.held.remove(&clock).is_some()
    }

    pub fn holds(&self, clock: ItemId, key: &Key, at_ms: i64) -> bool {
        self.held
            .get(&clock)
            .is_some_and(|h| h.cues.iter().any(|c| c.at_ms == at_ms && c.key == *key))
    }

    pub fn next_ms(&self, now: i64) -> Option<i64> {
        self.held
            .values()
            .filter_map(|h| {
                let start = h.cues.partition_point(|c| c.at_ms <= now);
                h.cues[start..]
                    .iter()
                    .find(|c| c.sound.mode != SoundMode::Off && !self.played.contains(&c.key))
                    .map(|c| c.at_ms)
            })
            .min()
    }

    pub fn due(&mut self, now: i64) -> Vec<(ItemId, Cue)> {
        let mut due = BTreeMap::<(i64, Key), (ItemId, Cue)>::new();
        for (&clock, h) in &mut self.held {
            if now < h.last_ms {
                h.last_ms = now;
                continue;
            }
            let from = h.last_ms.max(now.saturating_sub(LATE_MS + 1));
            let start = h.cues.partition_point(|c| c.at_ms <= from);
            let end = h.cues.partition_point(|c| c.at_ms <= now);
            for cue in &h.cues[start..end] {
                if cue.sound.mode == SoundMode::Off
                    || now.saturating_sub(cue.at_ms) > LATE_MS
                    || self.played.contains(&cue.key)
                {
                    continue;
                }
                due.entry((cue.at_ms, cue.key.clone()))
                    .and_modify(|(held_by, before)| {
                        let volume = before.sound.volume.max(cue.sound.volume);
                        let projected = before.projected && cue.projected;
                        if cue.sound.mode == SoundMode::Speak
                            && before.sound.mode != SoundMode::Speak
                        {
                            *before = cue.clone();
                            *held_by = clock;
                        }
                        before.sound.volume = volume;
                        before.projected = projected;
                    })
                    .or_insert_with(|| (clock, cue.clone()));
            }
            h.last_ms = now;
        }
        let mut ready = Vec::new();
        let mut blipped_at = None;
        for ((at, key), (clock, cue)) in due {
            if self.played.contains(&key) {
                continue;
            }
            if cue.sound.mode != SoundMode::Blip || blipped_at != Some(at) {
                if cue.sound.mode == SoundMode::Blip {
                    blipped_at = Some(at);
                }
                ready.push((clock, cue));
            }
            self.played.insert(key);
        }
        ready
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Voice {
    pub id: Arc<str>,
    pub name: Arc<str>,
}

pub type Speak = dyn Fn(&mut World, &str, &str, u8) -> Result<MutationId, Arc<str>>;
pub type VoiceList = Box<dyn FnOnce(&mut World, Result<Vec<Voice>, Arc<str>>)>;
pub type Voices = dyn Fn(&mut World, VoiceList);

#[derive(Clone)]
pub struct Speech {
    pub speak: Rc<Speak>,
    pub voices: Rc<Voices>,
}

impl std::fmt::Debug for Speech {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Speech")
    }
}

struct Spoken {
    clock: Option<ItemId>,
    key: Key,
    at_ms: i64,
    text: Arc<str>,
    voice: Arc<str>,
    volume: u8,
}

pub struct Cues {
    clock: Rc<Clock>,
    queue: RefCell<Queue>,
    timer: Cell<Option<TimerId>>,
    error: Signal<Arc<str>>,
    speech: RefCell<Option<Speech>>,
    voices: Signal<Option<Rc<Vec<Voice>>>>,
    waiting: RefCell<VecDeque<Spoken>>,
    speaking: RefCell<Option<(Spoken, MutationId)>>,
    blip: Arc<[f32]>,
}

impl std::fmt::Debug for Cues {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cues")
            .field("armed", &self.timer.get().is_some())
            .field("waiting", &self.waiting.borrow().len())
            .finish_non_exhaustive()
    }
}

impl Cues {
    pub fn new(w: &mut World, clock: Rc<Clock>) -> Rc<Cues> {
        Rc::new(Cues {
            clock,
            queue: RefCell::new(Queue::default()),
            timer: Cell::new(None),
            error: w.signal(Arc::<str>::from("")),
            speech: RefCell::new(None),
            voices: w.signal(None),
            waiting: RefCell::new(VecDeque::new()),
            speaking: RefCell::new(None),
            blip: Arc::from(blip(BLIP_RATE)),
        })
    }

    pub fn set_speech(&self, speech: Speech) {
        *self.speech.borrow_mut() = Some(speech);
    }

    pub fn error(&self, w: &mut World) -> Arc<str> {
        w.get(self.error)
    }

    pub fn voice_name(&self, w: &mut World, id: &str) -> Arc<str> {
        if id.is_empty() {
            return Arc::from("system voice");
        }
        match w.get(self.voices) {
            Some(vs) => vs
                .iter()
                .find(|v| &*v.id == id)
                .map_or_else(|| Arc::from(id), |v| v.name.clone()),
            None => Arc::from(id),
        }
    }

    pub fn armed(&self) -> bool {
        self.timer.get().is_some()
    }

    pub fn refresh(self: &Rc<Self>, w: &mut World, clock: ItemId, cues: Vec<Cue>) {
        let now = self.clock.now_ms();
        self.queue.borrow_mut().refresh(clock, now, cues);
        let gone = |s: &Spoken| {
            s.clock == Some(clock) && !self.queue.borrow().holds(clock, &s.key, s.at_ms)
        };
        self.waiting.borrow_mut().retain(|s| !gone(s));
        let stop = self
            .speaking
            .borrow()
            .as_ref()
            .is_some_and(|(s, _)| gone(s));
        if stop {
            self.stop_speaking(w);
        }
        self.arm(w);
    }

    pub fn cancel(self: &Rc<Self>, w: &mut World, clock: ItemId) {
        if !self.queue.borrow_mut().remove(clock) {
            return;
        }
        self.waiting.borrow_mut().retain(|s| s.clock != Some(clock));
        let stop = self
            .speaking
            .borrow()
            .as_ref()
            .is_some_and(|(s, _)| s.clock == Some(clock));
        if stop {
            self.stop_speaking(w);
        }
        self.arm(w);
    }

    pub fn test(self: &Rc<Self>, w: &mut World, sound: &SoundDef) {
        w.set(self.error, Arc::from(""));
        if sound.mode == SoundMode::Speak {
            self.waiting.borrow_mut().push_back(Spoken {
                clock: None,
                key: Key::Record(0, 0),
                at_ms: 0,
                text: Arc::from(TEST_TITLE),
                voice: sound.voice.clone(),
                volume: sound.volume,
            });
            self.pump(w);
        } else {
            self.play_blip(w, sound.volume);
        }
    }

    pub fn next_voice(
        &self,
        w: &mut World,
        current: Arc<str>,
        select: impl FnOnce(&mut World, Arc<str>) + 'static,
    ) {
        let error = self.error;
        let available = self.voices;
        let choose: VoiceList = Box::new(move |w, result| {
            let list = match result {
                Ok(list) if !list.is_empty() => list,
                Ok(_) => return w.set(error, "No voices are available.".into()),
                Err(why) => {
                    return w.set(error, format!("Title speech is unavailable. {why}").into());
                }
            };
            let index = list
                .iter()
                .position(|v| v.id == current)
                .map_or(0, |i| (i + 1) % list.len());
            let id = list[index].id.clone();
            w.set(error, "".into());
            w.set(available, Some(Rc::new(list)));
            select(w, id);
        });
        if let Some(list) = w.peek(available).flatten() {
            choose(w, Ok(list.as_ref().clone()));
        } else if let Some(speech) = self.speech.borrow().clone() {
            (speech.voices)(w, choose);
        } else {
            choose(w, Err("No speech output is installed.".into()));
        }
    }

    fn arm(self: &Rc<Self>, w: &mut World) {
        if let Some(t) = self.timer.take() {
            w.cancel_timer(t);
        }
        let now = self.clock.now_ms();
        let Some(next) = self.queue.borrow().next_ms(now) else {
            return;
        };
        let wait_ms = next.saturating_sub(now).clamp(1, LONGEST_WAIT_MS) as u64;
        let me = self.clone();
        self.timer
            .set(Some(w.after(wait_ms * 1_000_000, move |w| me.tick(w))));
    }

    fn tick(self: &Rc<Self>, w: &mut World) {
        self.timer.set(None);
        let due = self.queue.borrow_mut().due(self.clock.now_ms());
        for (clock, cue) in due {
            match cue.sound.mode {
                SoundMode::Off => {}
                SoundMode::Blip => self.play_blip(w, cue.sound.volume),
                SoundMode::Speak => {
                    let text: Arc<str> = if cue.projected {
                        Arc::from(format!("Projected. {}", cue.title))
                    } else {
                        cue.title.clone()
                    };
                    self.waiting.borrow_mut().push_back(Spoken {
                        clock: Some(clock),
                        key: cue.key,
                        at_ms: cue.at_ms,
                        text,
                        voice: cue.sound.voice,
                        volume: cue.sound.volume,
                    });
                }
            }
        }
        self.pump(w);
        self.arm(w);
    }

    fn play_blip(&self, w: &mut World, volume: u8) {
        let cue = lince_component_hosts::Cue {
            samples: self.blip.clone(),
            rate: BLIP_RATE,
            gain: f32::from(volume.min(100)) / 100.0,
        };
        match lince_component_hosts::SoundCue::play(w, &cue) {
            Ok(()) => w.set(self.error, Arc::from("")),
            Err(why) => w.set(
                self.error,
                Arc::from(format!("Interface sound is unavailable: {why}")),
            ),
        }
    }

    fn pump(self: &Rc<Self>, w: &mut World) {
        loop {
            if self.speaking.borrow().is_some() {
                return;
            }
            let Some(next) = self.waiting.borrow_mut().pop_front() else {
                return;
            };
            let speech = self.speech.borrow().clone();
            let Some(speech) = speech else {
                self.waiting.borrow_mut().clear();
                w.set(
                    self.error,
                    Arc::from("Title speech is unavailable: no speech output is installed"),
                );
                return;
            };
            if next.volume == 0 {
                continue;
            }
            if !next.voice.is_empty()
                && w.peek(self.voices)
                    .flatten()
                    .is_some_and(|vs| !vs.iter().any(|v| v.id == next.voice))
            {
                w.set(self.error, Arc::from("The selected voice is unavailable"));
                continue;
            }
            match (speech.speak)(w, &next.text, &next.voice, next.volume) {
                Ok(run) => {
                    *self.speaking.borrow_mut() = Some((next, run));
                    let me = self.clone();
                    w.on_run_end(run, move |w, state| {
                        let ours = me
                            .speaking
                            .borrow()
                            .as_ref()
                            .is_some_and(|(_, r)| *r == run);
                        if !ours {
                            return;
                        }
                        *me.speaking.borrow_mut() = None;
                        match state {
                            RunState::Failed(why) => w.set(
                                me.error,
                                Arc::from(format!("Title speech is unavailable: {why}")),
                            ),
                            _ => w.set(me.error, Arc::from("")),
                        }
                        me.pump(w);
                    });
                    return;
                }
                Err(why) => w.set(
                    self.error,
                    Arc::from(format!("Title speech is unavailable: {why}")),
                ),
            }
        }
    }

    fn stop_speaking(self: &Rc<Self>, w: &mut World) {
        let taken = self.speaking.borrow_mut().take();
        if let Some((_, run)) = taken {
            w.forget_run(run);
        }
        self.pump(w);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(key: u64, at_ms: i64, mode: SoundMode) -> Cue {
        Cue {
            key: Key::Record(key, 0),
            at_ms,
            title: Arc::from("x"),
            projected: false,
            sound: SoundDef {
                mode,
                ..SoundDef::default()
            },
        }
    }

    #[test]
    fn loading_is_silent_and_two_clocks_sound_an_occurrence_once() {
        let mut q = Queue::default();
        q.refresh(
            1,
            1000,
            vec![
                cue(1, 500, SoundMode::Speak),
                cue(2, 2000, SoundMode::Speak),
            ],
        );
        q.refresh(2, 1000, vec![cue(2, 2001, SoundMode::Speak)]);
        assert!(
            q.due(1000).is_empty(),
            "what was past when the clock loaded is silent"
        );
        assert_eq!(q.due(2001).len(), 1);
        q.refresh(1, 2000, vec![cue(2, 2000, SoundMode::Speak)]);
        assert!(q.due(2001).is_empty(), "a refresh does not sound it again");
    }

    #[test]
    fn simultaneous_titles_keep_their_order_and_blips_are_one() {
        for (mode, count) in [(SoundMode::Speak, 3), (SoundMode::Blip, 1)] {
            let mut q = Queue::default();
            q.refresh(
                1,
                1000,
                vec![cue(3, 2000, mode), cue(1, 2000, mode), cue(2, 2000, mode)],
            );
            let due = q.due(2000);
            assert_eq!(due.len(), count);
            assert_eq!(due[0].1.key, Key::Record(1, 0));
        }
    }

    #[test]
    fn a_moved_or_late_cue_does_not_sound() {
        let mut q = Queue::default();
        q.refresh(1, 1000, vec![cue(1, 2000, SoundMode::Speak)]);
        q.refresh(1, 1100, vec![cue(2, 4000, SoundMode::Speak)]);
        assert_eq!(q.next_ms(1100), Some(4000));
        assert!(q.due(2000).is_empty());
        assert!(q.due(10_000).is_empty(), "more than five seconds late");
        assert!(q.remove(1));
        assert_eq!(q.next_ms(10_000), None);
    }

    #[test]
    fn the_real_record_wins_over_its_projection_at_the_louder_volume() {
        let mut q = Queue::default();
        let mut projection = cue(1, 2000, SoundMode::Blip);
        projection.projected = true;
        projection.sound.volume = 90;
        let mut real = cue(1, 2000, SoundMode::Speak);
        real.sound.volume = 30;
        q.refresh(1, 1000, vec![projection]);
        q.refresh(2, 1000, vec![real]);
        let due = q.due(2000);
        assert_eq!(due.len(), 1);
        assert_eq!(
            (
                due[0].0,
                due[0].1.sound.mode,
                due[0].1.sound.volume,
                due[0].1.projected
            ),
            (2, SoundMode::Speak, 90, false)
        );
    }

    #[test]
    fn a_blip_is_short_and_fades_at_its_ends() {
        let s = blip(48_000);
        assert_eq!(s.len(), 4000);
        assert_eq!(s[0], 0.0);
        assert!(s.iter().all(|x| x.is_finite() && x.abs() <= 0.18));
    }
}
