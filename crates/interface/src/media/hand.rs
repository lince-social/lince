//! Camera and inference are opt-in for this placement and end with its view. The classifier
//! sees only its newest frame. Each output gesture is tied to the live placement and its run.
use lince_av::camera::{Camera, CameraState};
use lince_content::{
    image::ImageFit,
    media::MediaSource,
    reactive::{RtExt, Signal},
    runs::RunState,
    style::{LayoutStyle, Sizing, Visual},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_hand_input::{HandTracker, HeadRelativePan, PointerGesture, PointerTracker};
use lince_media_components::{Request, request};
use lince_stage::{
    host::Host,
    stage::{Stage, input::HandMotion},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
pub const KIND: &str = "media.hand-camera";
pub const ENTRY: crate::store::Entry = crate::store::Entry {
    kind: KIND,
    name: "Hand Camera",
    description: "Preview a camera and control a flat workspace with hand movements.",
    size: [640., 470.],
    group: lince_workspace::model::StoreGroup::Sands,
};
/// Authority is checked again after both the inference queue and the
/// display queue. A queued pinch cannot survive a new grant.
#[derive(Clone)]
pub(crate) struct Authority {
    pub(crate) lease: std::sync::Weak<lince_av::feed::observation::Lease>,
    pub(crate) focus: Option<Arc<AtomicBool>>,
    pub(crate) until_ns: u64,
    pub(crate) captured_ns: u64,
}
impl Authority {
    pub(crate) fn current(&self) -> bool {
        let now = lince_wire::time::now_ns();
        self.focus.as_ref().is_none_or(|f|f.load(Ordering::Acquire))
            && now < self.until_ns && now >= self.captured_ns
            && now - self.captured_ns <= lince_hand_input::registration::STALE_NS
            && self.lease.upgrade().is_some_and(|lease| lease.current())
    }
}

pub(crate) struct Observation {
    pub(crate) item: ItemId,
    pub(crate) motion: HandMotion,
    pub(crate) sequence: u64,
    pub(crate) confidence: f32,
    pub(crate) authority: Authority,
    pub(crate) reply: Box<dyn FnOnce(String) + Send>,
}

pub enum Job {
    Observed(Box<Observation>, Option<crate::canvas_host::physical::stationary::Route>),
    Outputs {
        poster: lince_content::jobs::Poster,
        answers: Signal<Vec<(usize, String)>>,
    },
    Motion {
        item: ItemId,
        output: usize,
        motion: HandMotion,
        time: std::time::Instant,
    },
}
pub fn apply<H: Host>(stage: &mut Stage<H>, locked: bool, job: Job) {
    match job {
        Job::Observed(mut frame, surface) => {
            let invalid = locked || !stage.session_active() || !frame.authority.current();
            if invalid {frame.motion = HandMotion::Cancel;}
            if let Some(route) = surface {
                frame.authority.focus = Some(stage.projected_hand(frame.item, frame.motion));
                route.offer(frame);
                return;
            }
            let motion = frame.motion;
            let before = stage.hand_dragging(frame.item);
            stage.hand_motion(frame.item, 0, motion);
            let after = stage.hand_dragging(frame.item);
            let action = match motion {
                _ if invalid => "cancelled · expired, locked or revoked before display",
                HandMotion::Hover(_) if stage.hand_pointing(frame.item) => "pointer shown",
                HandMotion::Begin(_) if after => "selected and focused",
                HandMotion::Begin(_) => "missed selection · no movable Sand at the hit",
                HandMotion::Move(_) if before && after => "drag moved",
                HandMotion::End(_) if before && !after => "released",
                HandMotion::Cancel => "cancelled",
                _ => "ignored · no active hit or focus",
            };
            (frame.reply)(action.into());
        }
        Job::Outputs { poster, answers } => {
            let list = stage
                .output_descs()
                .into_iter()
                .enumerate()
                .map(|(id, o)| (id, o.name))
                .collect();
            poster.post(move |w| {
                if w.rt.signal_alive(answers.id) {
                    w.set(answers, list);
                }
            });
        }
        Job::Motion {
            item,
            output,
            motion,
            time,
        } => {
            let motion = if locked || time.elapsed() > Duration::from_millis(350) {
                HandMotion::Cancel
            } else {
                motion
            };
            stage.hand_motion(item, output, motion);
        }
    }
}
struct Panel {
    item: ItemId,
    devices: Signal<Vec<(u32, String)>>,
    outputs: Signal<Vec<(usize, String)>>,
    status: Signal<Arc<str>>,
    picture: Signal<Option<u64>>,
    source: RefCell<Option<MediaSource>>,
    state: RefCell<Option<Arc<Settings>>>,
    generation: Cell<u64>,
    mode: Cell<u8>,
    output: Cell<usize>,
    adder: crate::adding::Adder,
}
struct Settings {
    stop: Arc<AtomicBool>,
    mode: AtomicU8,
    output: AtomicUsize,
}
impl Panel {
    fn cancel(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        if let Some(state) = self.state.take() {
            state.stop.store(true, Ordering::Release);
        }
        self.motion(HandMotion::Cancel);
    }
    fn motion(&self, motion: HandMotion) {
        self.adder.hand(Job::Motion {
            item: self.item,
            output: self.output.get(),
            motion,
            time: Instant::now(),
        });
    }
    fn start(self: &Rc<Self>, w: &mut World, index: u32) {
        self.cancel();
        self.source.take();
        w.set(self.picture, None);
        let generation = self.generation.get();
        let id = request(w, self.item, Request::Camera(index));
        let p = self.clone();
        w.on_run_end(id, move |w, end| {
            if p.generation.get() != generation || !w.rt.signal_alive(p.status.id) {
                return;
            }
            match end {
                RunState::Done(Some(reply)) => {
                    if let Some(camera) = reply.get::<Camera>() {
                        let camera = camera.clone();
                        let display = camera.clone();
                        let source = MediaSource::new(lince_av::camera::WANT_SIZE, move || {
                            display.preview().ok()
                        });
                        p.source.replace(Some(source));
                        w.set(p.picture, Some(generation));
                        let settings = Arc::new(Settings {
                            stop: Arc::new(AtomicBool::new(false)),
                            mode: AtomicU8::new(p.mode.get()),
                            output: AtomicUsize::new(p.output.get()),
                        });
                        crate::geist::media::local::offer(w,camera.clone(),settings.stop.clone());
                        p.state.replace(Some(settings.clone()));
                        let (poster, status, adder, item) =
                            (w.poster(), p.status, p.adder.clone(), p.item);
                        let p = p.clone();
                        w.job(
                            move || analyse(camera, settings, adder, item, poster, status),
                            move |w, res| {
                                if p.generation.get() == generation && w.rt.signal_alive(status.id)
                                {
                                    p.cancel();
                                    p.source.take();
                                    w.set(p.picture, None);
                                    w.set(
                                        status,
                                        res.err().unwrap_or_else(|| "Camera stopped".into()).into(),
                                    );
                                }
                            },
                        );
                    }
                }
                RunState::Failed(e) => w.set(p.status, e.clone()),
                _ => {}
            }
            w.forget_run(id);
        });
    }
    fn scan(self: &Rc<Self>, w: &mut World) {
        let id = request(w, self.item, Request::Cameras);
        let devices = self.devices;
        let status = self.status;
        self.adder.hand(Job::Outputs {
            poster: w.poster(),
            answers: self.outputs,
        });
        w.on_run_end(id, move |w, end| {
            if w.rt.signal_alive(status.id) {
                match end {
                    RunState::Done(Some(r)) => {
                        if let Some(list) = r.get::<Vec<(u32, String)>>() {
                            w.set(devices, list.clone());
                            w.set(
                                status,
                                if list.is_empty() {
                                    "No cameras found"
                                } else {
                                    "Choose a camera"
                                }
                                .into(),
                            );
                        }
                    }
                    RunState::Failed(e) => w.set(status, e.clone()),
                    _ => {}
                }
            }
            w.forget_run(id);
        });
    }
}
fn analyse(
    camera: Camera,
    state: Arc<Settings>,
    adder: crate::adding::Adder,
    item: ItemId,
    poster: lince_content::jobs::Poster,
    status: Signal<Arc<str>>,
) -> Result<(), String> {
    let mut note = String::new();
    let mut tracker = None;
    let mut frames = None;
    let mut pointer = PointerTracker::default();
    let mut pan = HeadRelativePan::default();
    let mut last_mode = 255;
    let mut last_at = 0;
    let mut failure = None::<String>;
    while !state.stop.load(Ordering::Acquire) {
        let output = state.output.load(Ordering::Acquire);
        let send = |motion| {
            adder.hand(Job::Motion {
                item,
                output,
                motion,
                time: Instant::now(),
            })
        };
        let mode = state.mode.load(Ordering::Acquire);
        if mode != last_mode {
            send(HandMotion::Cancel);
            pan.reset();
            pointer.disarm();
            last_mode = mode;
            if mode != 0 {
                failure = None;
            }
        }
        let current = match camera.state() {
            CameraState::Failed(e) => return Err(e),
            CameraState::Opening | CameraState::Off => "Starting camera…",
            _ if mode == 0 => failure.as_deref().unwrap_or("Camera on · analysis off"),
            _ if mode == 1 => "Camera on · pan with an open palm",
            _ => "Camera on · pinch to move",
        };
        if note != current {
            note = current.into();
            let text: Arc<str> = note.clone().into();
            let active = state.clone();
            poster.post(move |w| {
                if !active.stop.load(Ordering::Acquire) && w.rt.signal_alive(status.id) {
                    w.set(status, text);
                }
            });
        }
        if mode == 0 {
            frames = None;
        } else {
            if frames.is_none() {
                frames = Some(camera.frames([320, 240], None).map_err(|e| e.to_string())?);
            }
            if tracker.is_none() {
                match HandTracker::load(
                    &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../.cache-lince-hand"),
                ) {
                    Ok(loaded) => tracker = Some(loaded),
                    Err(e) => {
                        failure = Some(format!("Camera on · analysis unavailable: {e}"));
                        state.mode.store(0, Ordering::Release);
                        continue;
                    }
                }
            }
            if let (Some(tap), Some(tracker)) = (&frames, &tracker)
                && let Some(mut frame) = tap.take()
            {
                let timestamp = frame.at;
                let rgb = image::RgbImage::from_raw(
                    frame.size[0],
                    frame.size[1],
                    std::mem::take(&mut frame.rgb),
                )
                .ok_or("Incomplete camera frame")?;
                let observation = tracker.observe_hands(&rgb).and_then(|hands| {
                    if mode == 1 {
                        tracker.head(&rgb).map(|head| (hands, head))
                    } else {
                        Ok((hands, None))
                    }
                });
                let (hands, head) = match observation {
                    Ok(sample) => sample,
                    Err(reason) => {
                        failure = Some(format!("Camera on · analysis stopped: {reason}"));
                        state.mode.store(0, Ordering::Release);
                        continue;
                    }
                };
                frame.rgb = rgb.into_raw();
                tap.give_back(frame);
                let stale = lince_wire::time::now_ns().saturating_sub(timestamp) > 350_000_000
                    || timestamp.saturating_sub(last_at) > 350_000_000;
                last_at = timestamp;
                if stale
                    || state.stop.load(Ordering::Acquire)
                    || state.mode.load(Ordering::Acquire) != mode
                    || state.output.load(Ordering::Acquire) != output
                {
                    pointer.disarm();
                    pan.reset();
                    send(HandMotion::Cancel);
                    continue;
                }
                if mode == 1 {
                    let open: Vec<_> = hands
                        .iter()
                        .filter(|h| !h.pinched)
                        .map(|h| h.center)
                        .collect();
                    let delta = pan.update(head, &open, timestamp as f64 * 1e-9);
                    if delta != [0.; 2] {
                        send(HandMotion::Pan(delta));
                    }
                } else if let Some(gesture) = pointer.update(&hands) {
                    send(match gesture {
                        PointerGesture::Begin(p) => HandMotion::Begin(p),
                        PointerGesture::Update(p) => HandMotion::Move(p),
                        PointerGesture::End(p) => HandMotion::End(p),
                        PointerGesture::Cancel => HandMotion::Cancel,
                        PointerGesture::Hover(_) => continue,
                    });
                }
            }
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    Ok(())
}
pub fn declare(w: &mut World, item: ItemId, title: &str) {
    w.add_item(item,title,Rc::new(move |w,_,root| {
        let Some(adder)=w.ext::<crate::store::Placing>().and_then(|p| p.adder.clone()) else {return};
        let root=lince_media_components::video::sand_frame(w,root,"Hand Camera Castle");look::block_input(w,root);
        let p=Rc::new(Panel{item,adder,devices:w.signal(vec![]),outputs:w.signal(vec![]),status:w.signal("Off".into()),picture:w.signal(None),source:Default::default(),state:Default::default(),generation:Cell::new(0),mode:Cell::new(0),output:Cell::new(0)});
        look::paragraph(w,root,look::BODY,look::INK,"Pan: hold an open palm above, below or beside your head. Pointer: aim with your index finger, pinch to select and move, and open your hand to release. Press Escape to cancel.");
        let camera:Signal<u32>=w.signal(0);let display:Signal<Option<usize>>=w.signal(None);let chosen:Signal<u8>=w.signal(1);let analysis=Rc::new(Cell::new(false));
        w.part_key(root, "geist-authority");
        let panel = p.clone();
        lince_media_components::mounted::register(w,item,"camera",move |w, op:&Request, apply| {
            let devices = w.peek(panel.devices).ok_or("Hand Camera closed")?;
            let current = w.peek(camera).ok_or("Camera selection closed")?;
            let generation = panel.generation.get();
            match op {
                Request::Cameras => if apply { panel.scan(w); },
                Request::Camera(index) if *index == current && devices.iter().any(|(id,_)| id == index)
                    && panel.mode.get() == 0 => if apply { panel.start(w,*index); },
                _ => return Err("Select a listed camera with hand control disabled".into()),
            }
            Ok(serde_json::json!([current,devices,generation]))
        });
        let apply=Rc::new({let p=p.clone();let analysis=analysis.clone();move |w:&mut World|{
            let mode=if analysis.get(){w.peek(chosen).unwrap_or(1)}else{0};
            p.motion(HandMotion::Cancel);p.mode.set(mode);if let Some(s)=p.state.borrow().as_ref(){s.mode.store(mode,Ordering::Release);}
        }});
        let row=look::wrap_row(w,root);
        look::button(w,row,"Previous camera",move |w| {let c=w.peek(camera).unwrap_or(0);w.set(camera,c.saturating_sub(1));});
        let devices=p.devices;look::button(w,row,"Next camera",move |w| {let c=w.peek(camera).unwrap_or(0);let n=w.peek(devices).map_or(0,|d|d.len()) as u32;w.set(camera,if n>0 {(c+1)%n} else {c+1});});
        let start=p.clone();let enable=look::button(w,row,"Enable camera",move |w| {let c=w.peek(camera).unwrap_or(0);start.start(w,c);});
        w.part_key(enable,"geist-authority");
        let end=p.clone();look::button(w,row,"Disable camera",move |w| {end.cancel();end.source.take();w.set(end.picture,None);w.set(end.status,"Off".into());});
        let row=look::wrap_row(w,root);
        let (a,on)=(apply.clone(),analysis.clone());look::button(w,row,"Enable hand analysis",move |w| {on.set(true);a(w);});
        let (a,on)=(apply.clone(),analysis.clone());look::button(w,row,"Disable hand analysis",move |w| {on.set(false);a(w);});
        let next=p.clone();look::button(w,row,"Next control display",move |w| {
            let n=w.peek(next.outputs).map_or(0,|o|o.len());
            if n==0 {next.scan(w);return;}
            let i=w.peek(display).flatten().map_or(0,|i|(i+1)%n);
            next.motion(HandMotion::Cancel);next.output.set(i);if let Some(s)=next.state.borrow().as_ref(){s.output.store(i,Ordering::Release);}
            w.set(display,Some(i));
        });
        let row=look::wrap_row(w,root);
        for (label,mode) in [("Pan mode",1u8),("Pointer mode",2)] {let a=apply.clone();look::button(w,row,label,move |w| {w.set(chosen,mode);a(w);});}
        let outputs=p.outputs;
        look::value_label(w,root,LayoutStyle::default(),look::SMALL,look::INK,"Hand Camera choices",move |w| {
            let shown=match w.get(display) {Some(i)=>w.get(outputs).iter().find(|(id,_)|*id==i).map_or_else(||(i+1).to_string(),|(_,n)|n.clone()),None=>"automatic".into()};
            format!("Camera {} · display {shown} · {}",w.get(camera),if w.get(chosen)==2 {"Pointer"} else {"Pan"}).into()
        });
        let status=p.status;look::status(w,root,"Hand Camera status",move |w|w.get(status));
        let picture=p.picture;let host=look::column(w,root,0.);let display=p.clone();
        look::keyed(w,host,move |w|w.get(picture).into_iter().collect(),move |w,parent,_|{
            let holder=look::column(w,parent,0.);if let Some(s)=display.source.borrow().as_ref(){w.media(holder,LayoutStyle::default().w(Sizing::Fill(1.)).h(Sizing::Fixed(240.)),Visual::NONE,s,ImageFit::Contain);}holder
        });
        w.on_cleanup(move |_|p.cancel());
    }));
}
