//! Camera and inference are opt-in for this placement and end with its view. The classifier
//! sees only its newest frame. Each output gesture is tied to the live placement and its run.
use lince_av::camera::{Camera,CameraState};
use lince_content::{image::ImageFit,media::MediaSource,reactive::{RtExt,Signal},style::{LayoutStyle,Sizing,Visual},runs::RunState,vocab::ItemId,world::World};
use lince_controls::look;
use lince_hand_input::{HandTracker,HeadRelativePan,PointerGesture,PointerTracker};
use lince_stage::{host::Host,stage::{Stage,input::HandMotion}};
use lince_tools_media::{Request,request};
use std::{cell::{Cell,RefCell},rc::Rc,sync::{Arc,atomic::{AtomicBool,AtomicU8,AtomicUsize,Ordering}},time::{Duration,Instant}};
pub const KIND:&str="media.hand-camera";
pub const ENTRY:crate::store::Entry=crate::store::Entry {kind:KIND,name:"Hand Camera",description:"Preview a camera and control a flat workspace with hand movements.",size:[640.,600.],group:lince_tools_workspace::model::StoreGroup::Sands};
pub enum Job {
    Outputs { poster:lince_content::jobs::Poster, answers:Signal<Vec<(usize,String)>> },
    Motion {item:ItemId,output:usize,motion:HandMotion,time:std::time::Instant},
}
pub fn apply<H:Host>(stage:&mut Stage<H>,locked:bool,job:Job) {
    match job {
        Job::Outputs {poster,answers} => {
            let list=stage.output_descs().into_iter().enumerate().map(|(id,o)|(id,o.name)).collect();
            poster.post(move |w| if w.rt.signal_alive(answers.id) { w.set(answers,list); });
        }
        Job::Motion {item,output,motion,time} => {
            let motion=if locked || time.elapsed()>Duration::from_millis(350) {HandMotion::Cancel} else {motion};
            stage.hand_motion(item,output,motion);
        }
    }
}
struct Panel {
    item:ItemId, devices:Signal<Vec<(u32,String)>>, outputs:Signal<Vec<(usize,String)>>, status:Signal<Arc<str>>,
    picture:Signal<Option<u64>>, source:RefCell<Option<MediaSource>>, state:RefCell<Option<Arc<Settings>>>,
    generation:Cell<u64>, mode:Cell<u8>, output:Cell<usize>, adder:crate::adding::Adder,
}
struct Settings {stop:AtomicBool, mode:AtomicU8, output:AtomicUsize}
impl Panel {
    fn cancel(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        if let Some(state)=self.state.take() {state.stop.store(true,Ordering::Release);}
        self.motion(HandMotion::Cancel);
    }
    fn motion(&self,motion:HandMotion) { self.adder.hand(Job::Motion {item:self.item,output:self.output.get(),motion,time:Instant::now()}); }
    fn start(self:&Rc<Self>,w:&mut World,index:u32) {
        self.cancel(); self.source.take(); w.set(self.picture,None);
        let generation=self.generation.get();
        let id=request(w,self.item,Request::Camera(index));
        let p=self.clone();
        w.on_run_end(id,move |w,end| {
            if p.generation.get()!=generation || !w.rt.signal_alive(p.status.id) { return; }
            match end {
                RunState::Done(Some(reply)) => if let Some(camera)=reply.get::<Camera>() {
                    let camera=camera.clone();
                    let display=camera.clone();
                    let source=MediaSource::new(lince_av::camera::WANT_SIZE,move || display.preview().ok());
                    p.source.replace(Some(source)); w.set(p.picture,Some(generation));
                    let settings=Arc::new(Settings{stop:AtomicBool::new(false),mode:AtomicU8::new(p.mode.get()),output:AtomicUsize::new(p.output.get())});
                    p.state.replace(Some(settings.clone()));
                    let (poster,status,adder,item)=(w.poster(),p.status,p.adder.clone(),p.item);
                    let p=p.clone();
                    w.job(move || analyse(camera,settings,adder,item,poster,status),move |w,res| {
                        if p.generation.get()==generation && w.rt.signal_alive(status.id) {
                            p.cancel();p.source.take();w.set(p.picture,None);
                            w.set(status,res.err().unwrap_or_else(||"Camera stopped".into()).into());
                        }
                    });
                },
                RunState::Failed(e)=>w.set(p.status,e.clone()),_=>{}
            }
            w.forget_run(id);
        });
    }
    fn scan(self:&Rc<Self>,w:&mut World) {
        let id=request(w,self.item,Request::Cameras);
        let devices=self.devices;let status=self.status;
        self.adder.hand(Job::Outputs {poster:w.poster(),answers:self.outputs});
        w.on_run_end(id,move |w,end| {
            if w.rt.signal_alive(status.id) {
                match end {
                    RunState::Done(Some(r))=>if let Some(list)=r.get::<Vec<(u32,String)>>() {w.set(devices,list.clone());w.set(status,if list.is_empty() {"No cameras found"} else {"Choose a camera"}.into());},
                    RunState::Failed(e)=>w.set(status,e.clone()),_=>{}
                }
            }
            w.forget_run(id);
        });
    }
}
fn analyse(camera:Camera,state:Arc<Settings>,adder:crate::adding::Adder,item:ItemId,poster:lince_content::jobs::Poster,status:Signal<Arc<str>>) -> Result<(),String> {
    let mut note=String::new();
    let mut tracker=None;
    let mut frames=None;
    let mut pointer=PointerTracker::default();let mut pan=HeadRelativePan::default();
    let mut last_mode=255; let mut last_at=0; let mut failure=None::<String>;
    while !state.stop.load(Ordering::Acquire) {
        let output=state.output.load(Ordering::Acquire);
        let send=|motion| adder.hand(Job::Motion {item,output,motion,time:Instant::now()});
        let mode=state.mode.load(Ordering::Acquire);
        if mode!=last_mode {send(HandMotion::Cancel);pan.reset();pointer.disarm();last_mode=mode;if mode!=0 {failure=None;}}
        let current=match camera.state() {
            CameraState::Failed(e)=>return Err(e),CameraState::Opening|CameraState::Off=>"Starting camera…",
            _ if mode==0=>failure.as_deref().unwrap_or("Camera on · analysis off"), _ if mode==1=>"Camera on · pan with an open palm", _=>"Camera on · pinch to move",
        };
        if note!=current {note=current.into();let text:Arc<str>=note.clone().into();let active=state.clone();poster.post(move |w| if !active.stop.load(Ordering::Acquire) && w.rt.signal_alive(status.id) {w.set(status,text);});}
        if mode==0 {frames=None;} else {
            if frames.is_none() {frames=Some(camera.frames([320,240],None).map_err(|e| e.to_string())?);}
            if tracker.is_none() {
                match HandTracker::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.cache-lince-hand")) {
                    Ok(loaded)=>tracker=Some(loaded),
                    Err(e)=>{failure=Some(format!("Camera on · analysis unavailable: {e}"));state.mode.store(0,Ordering::Release);continue;}
                }
            }
            if let (Some(tap),Some(tracker))=(&frames,&tracker) && let Some(mut frame)=tap.take() {
                let timestamp=frame.at;
                let rgb=image::RgbImage::from_raw(frame.size[0],frame.size[1],std::mem::take(&mut frame.rgb)).ok_or("Incomplete camera frame")?;
                let observation=tracker.observe_hands(&rgb).and_then(|hands| {
                    if mode==1 {tracker.head(&rgb).map(|head|(hands,head))} else {Ok((hands,None))}
                });
                let (hands,head)=match observation {
                    Ok(sample)=>sample,
                    Err(reason)=>{failure=Some(format!("Camera on · analysis stopped: {reason}"));state.mode.store(0,Ordering::Release);continue;}
                };
                frame.rgb=rgb.into_raw();tap.give_back(frame);
                let stale=lince_wire::time::now_ns().saturating_sub(timestamp)>350_000_000 || timestamp.saturating_sub(last_at)>350_000_000;
                last_at=timestamp;
                if stale || state.stop.load(Ordering::Acquire) || state.mode.load(Ordering::Acquire)!=mode || state.output.load(Ordering::Acquire)!=output {
                    pointer.disarm();pan.reset();send(HandMotion::Cancel);continue;
                }
                if mode==1 {
                    let open:Vec<_>=hands.iter().filter(|h| !h.pinched).map(|h| h.center).collect();
                    let delta=pan.update(head,&open,timestamp as f64*1e-9);
                    if delta!=[0.;2] {send(HandMotion::Pan(delta));}
                } else if let Some(gesture)=pointer.update(&hands) {
                    send(match gesture {PointerGesture::Begin(p)=>HandMotion::Begin(p),PointerGesture::Update(p)=>HandMotion::Move(p),PointerGesture::End(p)=>HandMotion::End(p),PointerGesture::Cancel=>HandMotion::Cancel,PointerGesture::Hover(_)=>continue});
                }
            }
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    Ok(())
}
pub fn declare(w:&mut World,item:ItemId,title:&str) {
    w.add_item(item,title,Rc::new(move |w,_,root| {
        let Some(adder)=w.ext::<crate::store::Placing>().and_then(|p| p.adder.clone()) else {return};
        // The old panel: "Hand Camera Castle" over its controls.
        let root=lince_tools_media::video::sand_frame(w,root,"Hand Camera Castle");look::block_input(w,root);
        let p=Rc::new(Panel{item,adder,devices:w.signal(vec![]),outputs:w.signal(vec![]),status:w.signal("Camera off".into()),picture:w.signal(None),source:Default::default(),state:Default::default(),generation:Cell::new(0),mode:Cell::new(0),output:Cell::new(0)});
        let scan=p.clone();look::button(w,root,"List cameras and outputs",move |w| scan.scan(w));
        let controls=look::column(w,root,3.);let devices=p.devices;let choose=p.clone();
        look::keyed(w,controls,move |w| w.get(devices),move |w,row,(index,name)| {let p=choose.clone();let i=*index;look::button(w,row,name,move |w| p.start(w,i))});
        let outputs=p.outputs;let choose=p.clone();let list=look::column(w,root,3.);
        look::keyed(w,list,move |w| w.get(outputs),move |w,row,(index,name)| {let p=choose.clone();let i=*index;look::button(w,row,name,move |w| {p.motion(HandMotion::Cancel);p.output.set(i);if let Some(s)=p.state.borrow().as_ref(){s.output.store(i,Ordering::Release);}w.set(p.status,format!("Selected output {}",i+1).into());})});
        let row=look::row(w,root,4.);
        for (label,mode) in [("Disable analysis",0),("Pan mode",1),("Pointer mode",2)] {let p=p.clone();look::button(w,row,label,move |w| {p.motion(HandMotion::Cancel);p.mode.set(mode);if let Some(s)=p.state.borrow().as_ref(){s.mode.store(mode,Ordering::Release);}w.set(p.status,label.into());});}
        let end=p.clone();look::button(w,row,"Stop camera",move |w| {end.cancel();end.source.take();w.set(end.picture,None);w.set(end.status,"Camera off".into());});
        let status=p.status;look::status(w,root,"Hand Camera status",move |w|w.get(status));
        let picture=p.picture;let host=look::column(w,root,0.);let display=p.clone();
        look::keyed(w,host,move |w|w.get(picture).into_iter().collect(),move |w,parent,_|{
            let holder=look::column(w,parent,0.);if let Some(s)=display.source.borrow().as_ref(){w.media(holder,LayoutStyle::default().w(Sizing::Fill(1.)).h(Sizing::Fixed(240.)),Visual::NONE,s,ImageFit::Contain);}holder
        });
        w.on_cleanup(move |_|p.cancel());
    }));
}
