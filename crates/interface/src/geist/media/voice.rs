//! A microphone lease exists only while a permitted one-start source runs.
//! The receipt clock bounds the age of every sample passed to the worker.
//! Generated pixels have no independent sensor or scene clock.
use super::{Block,Grant,Microphone,Photo,Pipeline,RATE,ResultFrame,Session,Spec,WINDOW,
    AUDIO_RATE,processor,shared::Attach};
use crate::media::devices;
use lince_wire::now_ns;
use std::{collections::VecDeque,sync::{Arc,atomic::{AtomicBool,AtomicU64,Ordering}}};

const N:usize=WINDOW as usize;

/// The ring is single-reader. A newly observed suffix could have arrived
/// immediately after the previous poll. Keep that lower bound for all its
/// samples, including the tail carried to the next processing window.
struct Arrivals {
    previous:u64,
    buffered:usize,
    spans:VecDeque<(usize,u64)>,
}

impl Arrivals {
    fn new(opened:u64)->Self {
        Self { previous:opened, buffered:0, spans:VecDeque::with_capacity(8) }
    }

    fn observe(&mut self,before:u64,available:usize)->Result<Option<u64>,String> {
        if available<self.buffered || available>4*N || before<self.previous {
            return Err("Microphone lost its host clock".into());
        }
        if available>self.buffered {
            if self.spans.len()>=8 {return Err("Microphone backlog".into());}
            self.spans.push_back((available-self.buffered,self.previous));
            self.buffered=available;
        }
        self.previous=before;
        Ok(self.spans.front().map(|&(_,at)|at))
    }

    fn consume(&mut self) {
        let mut count=N;
        while let Some((size,_))=self.spans.front_mut() {
            let used=(*size).min(count);
            *size-=used;
            count-=used;
            self.buffered-=used;
            if *size==0 {self.spans.pop_front();}
            if count==0 {break;}
        }
    }
}

struct Live {
    microphone:Microphone,
    _lease:devices::MicrophoneLease,
    timeline:Arrivals,
    first:Option<u32>,
    pipeline:Pipeline,
    deadline:Arc<AtomicU64>,
    stop:Arc<AtomicBool>,
    expires:u64,
}

impl Session for Live {
    fn pipeline(&mut self)->&mut Pipeline {&mut self.pipeline}
    fn next(&mut self,index:u32)->Result<ResultFrame,String> {
        let at=now_ns();
        let available=self.microphone.buffered()
            .and_then(|n|self.timeline.observe(at,n).map(|oldest|(n,oldest)));
        let (n,oldest)=match available {
            Ok(v) if at<self.expires && !self.stop.load(Ordering::Acquire)=>v,
            _=>{self.pipeline.revoke();return Err("Microphone unavailable or withdrawn".into());}
        };
        // Allow one callback of headroom before establishing the first
        // complete block. Once running, a gap invalidates the whole stream.
        if self.first.is_none() && n<2*N {
            self.pipeline.missing(index);
            return Err("Waiting for a complete microphone window".into());
        }
        let age=self.pipeline.settings().age_ns();
        let until=oldest.unwrap_or(0).saturating_add(age).min(self.expires);
        if n<N || until<=at {
            self.pipeline.revoke();
            return Err("Microphone block missing or too old".into());
        }
        let first=*self.first.get_or_insert(index);
        let audio_index=index.checked_sub(first).ok_or("Invalid microphone sequence")?;
        let samples=RATE.span(u64::from(audio_index),AUDIO_RATE).ok_or("Invalid audio span")?;
        let mut pcm=[0u8;4*N];
        if let Err(reason)=self.microphone.read(samples,&mut pcm) {
            self.pipeline.revoke();
            return Err(reason);
        }
        self.timeline.consume();
        let interval=self.pipeline.interval(index).ok_or("Invalid receipt clock")?;
        let block=Block { activation:self.pipeline.activation(), index, video:interval, audio:interval,
            samples:RATE.span(u64::from(index),AUDIO_RATE).ok_or("Invalid audio span")? };
        self.deadline.store(until,Ordering::Release);
        let width=self.pipeline.size()[0];
        let result=self.pipeline.submit(block,|out|{
            processor::pattern(index,width,out); Ok(0)
        },|out|{out.copy_from_slice(&pcm); Ok(())},now_ns);
        let current=now_ns();
        if current>=until || self.stop.load(Ordering::Acquire) || result.is_err() {
            self.pipeline.revoke();
            return Err("Microphone session interrupted".into());
        }
        let mut frame=result?;
        frame.expires_ns=frame.expires_ns.min(until);
        Ok(frame)
    }
}

pub(super) fn grant(spec:Spec,expires:u64,scores:bool,photo:Photo,stop:Arc<AtomicBool>,worker:Option<Attach>)
    ->Result<Grant,String> {
    if !(100..=400).contains(&spec.max_age_ms) || spec.frames<60 {
        return Err("Choose a microphone session of at least 60 frames and a maximum age of 100 to 400 ms".into());
    }
    if worker.is_none() && matches!(spec.instruction,super::Instruction::Text(_)) {
        return Err("Choose copy or mirror for the local level meter".into());
    }
    Grant::new(spec,expires,1,scores,vec![],move|spec,activation|{
        let deadline=Arc::new(AtomicU64::new(expires));
        let processor=if let Some(open)=worker {
            let limit=deadline.clone();
            let revoked=stop.clone();
            open(&spec,activation,&photo,Box::new(move||!revoked.load(Ordering::Acquire)
                && now_ns()<limit.load(Ordering::Acquire)))?
        } else {
            processor::built_in(&spec)
        };
        let pipeline=Pipeline::open(spec,activation,photo,processor)?;
        let lease=devices::claim_microphone("Geist Square")?;
        let audio=devices::audio()?;
        let opened=now_ns();
        if stop.load(Ordering::Acquire) || opened>=expires {
            return Err("The microphone grant ended".into());
        }
        let microphone=Microphone::new(audio.listen(None,0.10,None),0);
        Ok(Box::new(Live {microphone,_lease:lease,timeline:Arrivals::new(opened),first:None,
            pipeline,deadline,stop,expires}) as Box<dyn Session>)
    })
}

#[cfg(test)]
#[test]
fn microphone_windows_keep_the_age_of_the_oldest_sample() {
    let mut queue=Arrivals::new(10);
    assert_eq!(queue.observe(20,0).unwrap(),None);
    assert_eq!(queue.observe(30,N+1).unwrap(),Some(20));
    queue.consume();
    assert_eq!(queue.observe(40,2*N).unwrap(),Some(20));
    queue.consume();
    assert_eq!(queue.observe(50,N).unwrap(),Some(30));
    assert!(queue.observe(60,N-1).is_err());
    assert!(queue.observe(60,5*N).is_err());
}

