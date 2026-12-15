//! One wall-paced owner group. The driver interpolates between completed
//! poses. Content gets an immutable camera, with no model work or polling.
use super::*;
use lince_laboratory::geist::{
    runtime::{VisitPlan,VisitTrial,Will},
    learning::performance::VisibleHinges,
};
use lince_wire::now_ns;
use std::{sync::{Mutex,atomic::AtomicBool,mpsc},thread,time::Duration};

const PERIOD: u64 = 20_000_000;

#[derive(Clone,Copy)]
enum PoseSample {
    Room(Sample,f64),
    Swing([f64;3]),
}

impl PoseSample {
    fn angle(self) -> f64 {
        match self {
            Self::Room(sample,_) => sample.left.angle.abs(),
            Self::Swing(q) => q.into_iter().map(f64::abs).fold(0.,f64::max),
        }
    }
}

enum Group {
    Rooms(Vec<VisitTrial>),
    Hinges(VisibleHinges),
}

impl Group {
    fn new(count:usize,enabled:bool,swing:bool)->Result<Self,String> {
        if swing {
            let bytes = MODEL.get().ok_or("Missing trained swing artifact")?;
            return Ok(Self::Hinges(VisibleHinges::new(bytes,enabled,count)?));
        }
        let mut plan = VisitPlan::for_will(Will::Careful);
        plan.end_ns = 60_000_000_000;
        let will = if enabled { Will::Careful } else { Will::Ordinary };
        let mut rooms = Vec::with_capacity(count);
        for _ in 0..count { rooms.push(VisitTrial::with_plan(will,plan.clone())?); }
        Ok(Self::Rooms(rooms))
    }

    fn initial(&self) -> PoseSample {
        match self {
            Self::Rooms(group) => PoseSample::Room(group[0].sample(),group[0].trace().plan.model.length_m),
            Self::Hinges(_) => PoseSample::Swing([0.;3]),
        }
    }

    fn step(&mut self,at:u64) -> Result<PoseSample,String> {
        match self {
            Self::Rooms(group) => {
                for room in &mut *group { room.advance_to(at+PERIOD)?; }
                let pose = group[0].sample();
                if group.iter().skip(1).any(|r|r.sample()!=pose) {
                    return Err("Independent rooms diverged".into());
                }
                Ok(PoseSample::Room(pose,group[0].trace().plan.model.length_m))
            }
            Self::Hinges(g) => Ok(PoseSample::Swing(g.step(at)?)),
        }
    }

    fn release(&mut self) -> Result<u64,String> {
        match self {
            Self::Rooms(group) => {
                let mut decisions = 0u64;
                for room in group {
                    decisions += u64::from(room.trace().evaluations);
                    room.release();
                    if room.trace().released.is_none() { return Err("Room release failed".into()); }
                }
                Ok(decisions)
            }
            Self::Hinges(g) => g.close(),
        }
    }
}

#[derive(Clone,Copy)]
struct Pair {
    at: u64,
    previous: PoseSample,
    next: PoseSample,
}

pub(crate) struct Picture {
    pub(super) image: Arc<ScaleView>,
    pub(super) caption: Arc<str>,
}

impl PartialEq for Picture {
    fn eq(&self,other:&Self)->bool { std::ptr::eq(self,other) }
}

impl Pair {
    fn render(self,at:u64,copies:usize)->Arc<Picture> {
        let factor = (at.saturating_sub(self.at) as f64 / PERIOD as f64).min(1.);
        let mix = |a:f64,b:f64| a + factor*(b-a);
        let (image,angle) = match (self.previous,self.next) {
            (PoseSample::Room(mut a,length),PoseSample::Room(b,_)) => {
                a.left.angle = mix(a.left.angle,b.left.angle);
                a.right.angle = mix(a.right.angle,b.right.angle);
                (tile(&room_frame(a,length),copies),a.left.angle)
            }
            (PoseSample::Swing(a),PoseSample::Swing(b)) => {
                let pictures = std::array::from_fn::<_,3,_>(|i| {
                    let marker = f64::from(learning::swing::TARGETS[i]).to_radians();
                    mechanism(0.,mix(a[i],b[i]),marker,AMBER)
                });
                (compose(&pictures,copies),mix(a[0],b[0]))
            }
            _ => unreachable!(),
        };
        Arc::new(Picture {
            image, caption:format!("Live · {} roles · first angle {:+.2}°",copies,angle.to_degrees()).into(),
        })
    }
}

pub(crate) struct Live {
    stop: Arc<AtomicBool>,
    shared: Arc<Mutex<Option<Pair>>>,
    copies: usize,
    begin: mpsc::SyncSender<u64>,
    worker: Option<thread::JoinHandle<Result<serde_json::Value,String>>>,
    latest: Option<Pair>,
    stale: usize,
}

impl Live {
    pub(crate) fn prepare(swing:bool,warm:usize,frames:usize) -> Result<Self,String> {
        let enabled = std::env::var("GEIST_SIDE").as_deref() == Ok("enabled");
        let copies = LIMIT.get().ok_or("No live admission")?.admitted;
        let stop = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Mutex::new(None));
        let (cancel,latest) = (stop.clone(),shared.clone());
        let (ready,rx) = mpsc::sync_channel(1);
        let (begin,origin) = mpsc::sync_channel::<u64>(1);
        let worker = thread::Builder::new().name("geist-display-owners".into()).spawn(move || {
            let started = now_ns();
            let mut warmup = Group::new(copies,enabled,swing)?;
            let mut measured = Group::new(copies,enabled,swing)?;
            let setup_ns = now_ns()-started;
            let warm_batches = warm as u64 * 50 / 60;
            let batches = frames as u64 * 50 / 60;
            let mut costs = Vec::with_capacity(batches as usize);
            let mut peak_angle = 0f64;
            let mut missed = 0;
            let mut worst = 0u64;
            ready.send(()).map_err(|_|"Driver detached")?;
            let epoch = origin.recv_timeout(Duration::from_secs(5)).map_err(|_|"Missing start")?;
            for (start,n,group) in [(0,warm_batches,&mut warmup),(warm_batches,batches,&mut measured)] {
                let mut previous = group.initial();
                for i in 0..n {
                    if cancel.load(Ordering::Acquire) { return Err("Live study cancelled".into()); }
                    let due = epoch + (start+i)*PERIOD;
                    thread::sleep(Duration::from_nanos(due.saturating_sub(now_ns())));
                    let t = now_ns();
                    let next = group.step(i*PERIOD)?;
                    *latest.lock().map_err(|_|"Owner mailbox lost")? = Some(Pair{at:due,previous,next});
                    let elapsed = now_ns();
                    if start>0 {
                        peak_angle = peak_angle.max(next.angle());
                        costs.push(elapsed-t);
                        worst = worst.max(elapsed-due);
                        missed += usize::from(elapsed>due+PERIOD);
                    }
                    previous = next;
                }
            }
            let before_release = now_ns();
            let events = measured.release()?;
            warmup.release()?;
            let release_ns = now_ns()-before_release;
            let rank = (costs.len()*99).div_ceil(100)-1;
            let p99 = *costs.select_nth_unstable(rank).1;
            Ok(serde_json::json!({
                "setup_ns":setup_ns,"warm_batches":warm_batches,"batches":batches,
                "roles":copies,"events":events,"enabled":enabled,"peak_angle_rad":peak_angle,
                "batch_including_integration_p99_ns":p99,"worst_with_wake_ns":worst,
                "missed":missed,"release_ns":release_ns,
            }))
        }).map_err(|e|e.to_string())?;
        if rx.recv().is_err() {
            return Err(worker.join().ok().and_then(Result::err).unwrap_or_else(||"Owner setup failed".into()));
        }
        Ok(Self{stop,shared,copies,begin,worker:Some(worker),latest:None,stale:0})
    }

    pub(crate) fn start(&self,epoch:u64)->Result<(),String> {
        self.begin.send(epoch).map_err(|_|"Owner group stopped".into())
    }

    pub(crate) fn pose(&mut self,at:u64,measured:bool)->Option<Arc<Picture>> {
        if let Ok(s) = self.shared.try_lock() { self.latest = *s; }
        let pair = self.latest?;
        self.stale += usize::from(measured && at.saturating_sub(pair.at)>2*PERIOD);
        Some(pair.render(at,self.copies))
    }

    pub(crate) fn finish(mut self)->Result<serde_json::Value,String> {
        let mut result = self.worker.take().ok_or("Owner worker closed")?.join()
            .map_err(|_|"Owner worker panicked")??;
        result["stale"] = serde_json::json!(self.stale);
        Ok(result)
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.stop.store(true,Ordering::Release);
        if let Some(worker) = self.worker.take() { let _ = worker.join(); }
    }
}
