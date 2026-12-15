//! One optional playback consumer. Neither a stalled speaker nor revoking
//! sound can drop a decision, pause video, or redirect audio to another device.
use super::{AudioRoute,ResultFrame,WINDOW};
use lince_av::audio::VoiceWriter;
use lince_wire::{Wake,media::MediaClock,now_ns};
use std::{sync::{Arc,atomic::{AtomicBool,Ordering}},time::Duration};

pub(super) async fn reserve(until:u64, stop:&AtomicBool)->Result<VoiceWriter,String> {
    let valid=||!stop.load(Ordering::Acquire) && now_ns()<until;
    if !valid() {return Err("The output grant expired".into());}
    let output=crate::media::devices::audio()?
        .monitor_voice(Arc::new(MediaClock::new()),Wake::parked())
        .map_err(|_|"The selected output is unavailable")?;
    let deadline=now_ns().saturating_add(5_000_000_000);
    while valid() && now_ns()<deadline {
        match output.output_ready() {
            Ok(true)=>{
                output.set_gain(0.1);
                return Ok(output);
            }
            Ok(false)=>tokio::time::sleep(Duration::from_millis(5)).await,
            Err(_)=>break,
        }
    }
    Err("The current output did not stay available for this grant".into())
}

#[derive(Clone,Copy,Default,serde::Serialize)]
pub(super) struct Counts {
    pub submitted_frames:u32,
    pub peak_queued_frames:usize,
    pub starved_frames:u64,
    pub interrupted:bool,
}

pub(super) struct Playback {
    route: Option<AudioRoute>,
    counts: Counts,
    started: bool,
}

impl Playback {
    pub fn new(voice:Option<VoiceWriter>, epoch:u64) -> Self {
        Self {route:voice.map(|v|AudioRoute::new(v,epoch,0)),counts:Counts::default(),started:false}
    }

    pub fn counts(&self)->Option<Counts> {
        (self.route.is_some() || self.counts.interrupted).then_some(self.counts)
    }

    pub fn interrupt(&mut self) {
        if let Some(output)=self.route.take() {
            self.counts.starved_frames=output.voice.starved();
            self.counts.interrupted=true;
        }
    }

    pub fn submit(&mut self, frame:&ResultFrame, last:bool) {
        self.submit_at(frame,last,now_ns());
    }

    pub(super) fn submit_at(&mut self,frame:&ResultFrame,last:bool,at:u64) {
        let Some(output)=&mut self.route else{return};
        if !self.started {
            // Live capture can take several ticks to acquire its first window.
            output.start_at(frame.index);
            self.started=true;
        }
        if output.voice.buffered()>2*WINDOW as usize || output.write(frame,at).is_err() {
            self.interrupt();
            return;
        }
        self.counts.submitted_frames+=WINDOW;
        let queued=output.voice.buffered();
        self.counts.peak_queued_frames=self.counts.peak_queued_frames.max(queued);
        if last {output.voice.end();}
        if !output.voice.playing() && (last || queued>=2*WINDOW as usize) {
            output.voice.set_playing(true);
        }
        self.counts.starved_frames=output.voice.starved();
    }

    pub fn gap(&mut self) {
        if self.started {self.interrupt();}
    }

    pub fn finish(&mut self, expired:impl Fn()->bool) {
        let Some(output)=&self.route else{return};
        let deadline=now_ns().saturating_add(75_000_000);
        while output.voice.buffered()!=0 {
            if expired() || !output.voice.playing() || now_ns()>=deadline {
                self.interrupt();
                return;
            }
            std::thread::park_timeout(Duration::from_millis(1));
        }
        self.counts.starved_frames=output.voice.starved();
        if !self.started || output.voice.output_ready()!=Ok(true) {self.interrupt();}
    }
}
