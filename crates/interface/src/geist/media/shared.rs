//! One extra viewer of the already attached, authenticated Camera feeds
//! owner. No device or Signal can be opened from a behavior description.
use super::{Activation,FeedRoute,Grant,LiveFeed,Photo,Pipeline,ResultFrame,Session,Spec,World,processor};
use lince_av::feed::{Access,Feeds,SourceId,Status,Viewer};
use lince_content::jobs::Poster;
use nucleus::geist::stream::{Capacity,Format,Overflow,Pool,Sample};
use std::{rc::Rc,sync::{Arc,Mutex,Weak,atomic::{AtomicBool,Ordering}}};

const VIEW: Viewer=Viewer(u64::MAX-17);

struct Feed {
    input:Arc<Mutex<Feeds>>,
    source:SourceId,
    open:AtomicBool,
    assigned:AtomicBool,
}

/// A weak advertisement for an existing owner. It never counts as a
/// pixel viewer or keeps the subscription alive.
struct Current(Weak<Feed>);

pub(crate) struct Publisher(Arc<Feed>);

pub(crate) fn publish(poster:&Poster, input:Arc<Mutex<Feeds>>,source:SourceId)->Publisher {
    let feed=Arc::new(Feed{input,source,open:AtomicBool::new(true),assigned:AtomicBool::new(false)});
    let handle=Arc::downgrade(&feed);
    poster.post(move|w| {
        if handle.upgrade().is_some_and(|f|f.open.load(Ordering::Acquire)) {
            w.set_ext(Rc::new(Current(handle)));
        }
    });
    Publisher(feed)
}

impl Drop for Publisher {
    fn drop(&mut self) {
        self.0.open.store(false,Ordering::Release);
        let mut feeds=self.0.input.lock().unwrap_or_else(|e|e.into_inner());
        let _=feeds.revoke(self.0.source,VIEW);
    }
}

#[derive(Clone)]
pub(super) struct Selection {
    feed:Weak<Feed>,
    revision:u32,
    generation:u32,
    pub(super) place:u64,
    pub(super) size:[u32;2],
}

pub(super) fn inspect(w:&World)->Result<Selection,String> {
    let current=w.ext::<Current>().ok_or("Attach the authenticated Signal in Camera feeds first")?;
    let feed=current.0.upgrade().ok_or("The camera session ended")?;
    let owner=feed.input.try_lock().map_err(|_|"The camera is receiving a picture. Inspect again")?;
    if !feed.open.load(Ordering::Acquire) || owner.status(feed.source)!=Some(&Status::Live)
        || !owner.acquiring(feed.source) {
        return Err("Wait for an authorized live picture".into());
    }
    let desc=owner.descriptor(feed.source).ok_or("Camera descriptor missing")?;
    Ok(Selection {feed:Arc::downgrade(&feed),revision:desc.revision,
        generation:owner.generation(feed.source).ok_or("No camera generation")?,
        place:desc.binding.place,size:desc.image.delivered.ok_or("No camera frames yet")?})
}

struct Reservation(Arc<Feed>);
impl Drop for Reservation {
    fn drop(&mut self) { self.0.assigned.store(false,Ordering::Release); }
}

struct LocalSession {
    viewer:LiveFeed,
    reservation:Reservation,
    stop:Arc<AtomicBool>,
}

impl Session for LocalSession {
    fn pipeline(&mut self)->&mut Pipeline { self.viewer.pipeline() }
    fn next(&mut self,index:u32)->Result<ResultFrame,String>{
        let feed=&self.reservation.0;
        if !feed.open.load(Ordering::Acquire) || self.stop.load(Ordering::Acquire) {
            self.viewer.pipeline().revoke();
            return Err("The camera owner withdrew this view".into());
        }
        let result=self.viewer.next(index);
        if !feed.open.load(Ordering::Acquire) || self.stop.load(Ordering::Acquire) {
            self.viewer.pipeline().revoke();
            return Err("The camera owner withdrew this view".into());
        }
        result
    }
}

pub(super) type Attach = Box<dyn FnOnce(
    &Spec, Activation, &Photo, Box<dyn Fn() -> bool + Send>,
) -> Result<Box<dyn super::Processor>,String> + Send>;

impl Selection {
    pub(super) fn current(&self,w:&World)->bool {
        w.ext::<Current>().is_some_and(|link|link.0.ptr_eq(&self.feed))
            && self.feed.upgrade().is_some_and(|f|f.open.load(Ordering::Acquire))
    }

    pub(super) fn grant(self,spec:Spec,expires:u64,public:bool,photo:Photo,stop:Arc<AtomicBool>,
                        worker:Option<Attach>) ->Result<Grant,String> {
        if spec.size!=self.size || worker.is_none() && matches!(spec.instruction,super::Instruction::Text(_)) {
            return Err("Match the inspected resolution and choose copy or mirror".into());
        }
        Grant::new(spec,expires,u64::from(self.revision),public,vec![],move|spec,activation|{
            self.open(spec,activation,photo,stop,worker)
        })
    }

    fn open(self,spec:Spec,activation:Activation,photo:Photo,stop:Arc<AtomicBool>,worker:Option<Attach>)
        ->Result<Box<dyn Session>,String> {
        let feed=self.feed.upgrade().ok_or("The camera owner closed")?;
        feed.assigned.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire)
            .map_err(|_|"This camera already has a Square viewer")?;
        let reservation=Reservation(feed.clone());
        let mut sound=Pool::new(nucleus::new_uid("stream"),Format::Audio{
            rate:super::AUDIO_RATE,channels:2,frames:super::WINDOW,sample:Sample::I16Le,
        },activation.generation,activation.calibration,2,6400)?;
        sound.attach("silence".into(),Capacity{items:1,bytes:3200,overflow:Overflow::Gap})?;
        let permit=Arc::new(std::sync::OnceLock::<lince_av::feed::PixelGrant>::new());
        let processor=if let Some(open)=worker {
            // Negotiate using the inspected source only. Hold no Feeds lock
            // during this exchange or when the worker reads each picture.
            {
                let owner=feed.input.lock().map_err(|_|"Camera owner unavailable")?;
                if !feed.open.load(Ordering::Acquire) || stop.load(Ordering::Acquire)
                    || owner.generation(feed.source)!=Some(self.generation)
                    || owner.descriptor(feed.source).is_none_or(|d|d.revision!=self.revision
                        || d.image.delivered!=Some(self.size))
                    || owner.status(feed.source)!=Some(&Status::Live) || !owner.acquiring(feed.source) {
                    return Err("The inspected camera changed or stopped".into());
                }
            }
            let source=feed.clone();
            let active=permit.clone();
            let denied=stop.clone();
            open(&spec,activation,&photo,Box::new(move||
                source.open.load(Ordering::Acquire) && !denied.load(Ordering::Acquire)
                && active.get().is_none_or(|grant|grant.current())))?
        } else {
            processor::built_in(&spec)
        };
        let pipeline=Pipeline::open(spec,activation,photo,processor)?;
        let route={
            let mut owner=feed.input.lock().map_err(|_|"Camera owner unavailable")?;
            if !feed.open.load(Ordering::Acquire) || stop.load(Ordering::Acquire)
                || owner.generation(feed.source)!=Some(self.generation)
                || owner.status(feed.source)!=Some(&Status::Live) || !owner.acquiring(feed.source) {
                return Err("The inspected camera changed or stopped".into());
            }
            let mut route=FeedRoute::received(&owner,feed.source,VIEW,pipeline)?;
            owner.grant(feed.source,VIEW,Access::Pixels).map_err(|_|"No pixel grant for this viewer")?;
            let grant=owner.pixel_grant(feed.source,VIEW).ok_or("No current pixel grant")?;
            route.pin(grant.clone());
            let _=permit.set(grant);
            route
        };
        let viewer=LiveFeed::new(feed.input.clone(),route,move|_,interval|{
            sound.publish(interval,|out|{out.fill(0);Ok(())})?;
            sound.take("silence").map_err(|_|"Missing generated silence".into())
        });
        Ok(Box::new(LocalSession{viewer,reservation,stop}))
    }
}

#[cfg(test)]
#[test]
fn an_attached_camera_allows_only_one_silent_view() {
    use lince_av::feed::{fixture,Transport,decode::{Pool as DecoderPool,SurfaceDouble},ingress::SyntheticRoom};
    let mut feeds=Feeds::new(DecoderPool::new(4,fixture::VGA).unwrap(),vec![Box::new(SurfaceDouble::default())]);
    let (room,owner)=SyntheticRoom::new(fixture::VGA,60);
    feeds.attach(fixture::table(),Transport{endpoint:"in-process".into(),credential:None},Box::new(room)).unwrap();
    feeds.grant(fixture::TABLE,Viewer(1),Access::Pixels).unwrap();
    assert_eq!(feeds.pump(20_000_000).decoded,1);
    let desc=feeds.descriptor(fixture::TABLE).unwrap();
    let (place,revision)=(desc.binding.place,desc.revision);
    let generation=feeds.generation(fixture::TABLE).unwrap();
    let input=Arc::new(Mutex::new(feeds));
    let link=Publisher(Arc::new(Feed{input:input.clone(),source:fixture::TABLE,
        open:AtomicBool::new(true),assigned:AtomicBool::new(false)}));
    let offer=Selection{feed:Arc::downgrade(&link.0),revision,generation,place,size:fixture::VGA};
    let activation=Activation{generation:1,epoch:9,calibration:revision.into(),origin_ns:19_999_999};
    let spec=Spec{source:Some("camera".into()),size:fixture::VGA,..Spec::default()};
    {
        // Exercise the actual receive-window conversion without depending
        // on the machine keeping up with a camera in real time.
        let mut feeds=input.lock().unwrap();
        let pipeline=Pipeline::open(spec.clone(),activation,spec.patch.photo(),processor::built_in(&spec)).unwrap();
        let first=pipeline.interval(0).unwrap();
        let second=pipeline.interval(1).unwrap();
        let mut route=FeedRoute::received(&feeds,fixture::TABLE,VIEW,pipeline).unwrap();
        feeds.grant(fixture::TABLE,VIEW,Access::Pixels).unwrap();
        let mut sound=Pool::new(nucleus::new_uid("stream"),Format::Audio {
            rate:super::AUDIO_RATE,channels:2,frames:super::WINDOW,sample:Sample::I16Le,
        },activation.generation,activation.calibration,2,6400).unwrap();
        sound.attach("private".into(),Capacity{items:1,bytes:3200,overflow:Overflow::Gap}).unwrap();
        sound.publish(first,|out|{out.fill(0);Ok(())}).unwrap();
        let captured=route.capture(&mut feeds,0,&sound.take("private").unwrap(),||first.end_ns).unwrap();
        assert_eq!(captured.score,0.);
        assert!(captured.private_audio.bytes().unwrap().iter().all(|v|*v==0));
        drop(captured);
        sound.publish(second,|out|{out.fill(0);Ok(())}).unwrap();
        assert!(route.capture(&mut feeds,1,&sound.take("private").unwrap(),||second.end_ns).is_err());
        route.close(&mut feeds).unwrap();
    }
    let open=||offer.clone().open(spec.clone(),activation,spec.patch.photo(),Arc::new(AtomicBool::new(false)),None);
    let mut session=open().unwrap();
    assert!(open().is_err());
    drop(link);
    assert!(session.next(0).is_err());
    assert!(!session.pipeline().active());
    drop(session);
    assert!(owner.is_open());
    assert!(input.lock().unwrap().acquiring(fixture::TABLE));
    assert!(open().is_err());
}
