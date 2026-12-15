//! A second consumer of a camera already enabled in Hand Camera. The
//! operator selects the exact session again in the Square grant. The draft
//! can neither select another device nor turn the original one back on.
use super::{Block,Grant,Photo,Pipeline,RATE,ResultFrame,Session,Spec,World,AUDIO_RATE,processor,shared::Attach};
use lince_av::camera::{Camera,CameraState,Frames};
use lince_wire::now_ns;
use std::{rc::Rc,sync::{Arc,Weak,atomic::{AtomicBool,AtomicU64,Ordering}}};

#[derive(Clone)]
pub(super) struct Selection {
    camera:Camera,
    end:Weak<AtomicBool>,
}

pub(crate) fn offer(w:&mut World,camera:Camera,end:Arc<AtomicBool>) {
    w.set_ext(Rc::new(Selection {camera,end:Arc::downgrade(&end)}));
}

pub(super) fn inspect(w:&World)->Result<Selection,String> {
    w.ext::<Selection>().filter(|s|s.live()).map(|s|(*s).clone())
        .ok_or_else(||"Enable a live picture in Hand Camera first".into())
}

impl Selection {
    fn live(&self)->bool {
        self.end.upgrade().is_some_and(|end|!end.load(Ordering::Acquire))
            && matches!(self.camera.state(),CameraState::Live{..})
    }

    pub(super) fn index(&self)->u32 { self.camera.index() }

    pub(super) fn current(&self,w:&World)->bool {
        self.live() && w.ext::<Self>().is_some_and(|s|self.end.ptr_eq(&s.end))
    }

    pub(super) fn grant(self,spec:Spec,expires:u64,public:bool,photo:Photo,stop:Arc<AtomicBool>,
                        worker:Option<Attach>)->Result<Grant,String> {
        if !self.live() || worker.is_none() && matches!(spec.instruction,super::Instruction::Text(_)) {
            return Err("Choose a running Hand Camera and an available processor".into());
        }
        Grant::new(spec,expires,1,public,vec![],move|spec,activation|{
            if !self.live() || stop.load(Ordering::Acquire) {return Err("Camera grant ended".into());}
            let deadline=Arc::new(AtomicU64::new(expires));
            let processor=if let Some(open)=worker {
                let source=self.clone();
                let withdrawn=stop.clone();
                let limit=deadline.clone();
                open(&spec,activation,&photo,Box::new(move||
                    !withdrawn.load(Ordering::Acquire) && now_ns()<limit.load(Ordering::Acquire)
                    && source.live()))?
            } else {processor::built_in(&spec)};
            if !self.live() || stop.load(Ordering::Acquire) || now_ns()>=expires {
                return Err("The camera closed before activation".into());
            }
            let pipeline=Pipeline::open(spec,activation,photo,processor)?;
            let frames=self.camera.frames(pipeline.size(),None).map_err(|e|e.to_string())?;
            Ok(Box::new(View{owner:self,stop,frames,pipeline,expires,deadline,previous:None})
                as Box<dyn Session>)
        })
    }
}

struct View {
    owner:Selection,
    frames:Frames,
    pipeline:Pipeline,
    stop:Arc<AtomicBool>,
    expires:u64,
    deadline:Arc<AtomicU64>,
    previous:Option<u64>,
}

impl View {
    fn current(&self)->bool {
        !self.stop.load(Ordering::Acquire) && self.owner.live() && now_ns()<self.expires
    }
}

impl Session for View {
    fn pipeline(&mut self)->&mut Pipeline {&mut self.pipeline}
    fn next(&mut self,index:u32)->Result<ResultFrame,String> {
        if !self.current() {self.pipeline.revoke();return Err("Camera closed".into());}
        let window=self.pipeline.interval(index).ok_or("Invalid host window")?;
        let frame=self.frames.take().ok_or("No new picture")?;
        // A 30 Hz camera on a 60 Hz output leaves empty windows. Never
        // duplicate a decision by processing the same picture twice.
        let result=(||{
            if frame.size!=self.pipeline.size() || self.previous.is_some_and(|i|i>=frame.index) {
                self.pipeline.revoke();
                return Err("Camera changed".to_string());
            }
            self.previous=Some(frame.index);
            let until=self.expires.min(frame.at.saturating_add(self.pipeline.settings().age_ns()));
            if frame.at<window.start_ns || frame.at>=window.end_ns || now_ns()>=until {
                return Err("No picture in this receipt window".into());
            }
            let block=Block { activation:self.pipeline.activation(),index,video:window,audio:window,
                samples:RATE.span(u64::from(index),AUDIO_RATE).ok_or("Invalid audio window")? };
            self.deadline.store(until,Ordering::Release);
            let mut output=self.pipeline.submit(block,|out|{
                if frame.rgb.len()!=out.len()/4*3 { return Err("Camera frame has an invalid length".into()); }
                for (src,dst) in frame.rgb.chunks_exact(3).zip(out.chunks_exact_mut(4)) {
                    dst[..3].copy_from_slice(src);
                    dst[3]=255;
                }
                Ok(frame.rgb.len())
            },|out|{out.fill(0);Ok(())},now_ns)?;
            if !self.current() || now_ns()>=until {
                self.pipeline.revoke();
                return Err("Camera output withdrawn".into());
            }
            output.expires_ns=output.expires_ns.min(until);
            Ok(output)
        })();
        self.frames.give_back(frame);
        result
    }
}

