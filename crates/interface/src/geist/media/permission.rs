//! Explicit operator route. Nothing here is registered as an owner call.
//! The only retained draft fields are the ordinary role and public Spec.
use super::{Grant,Spec,Photo,Registry,World,NodeIdx,ItemId,Signal,Ordering,Arc,RtExt,
    processor,shared,authorize,withdraw};
use lince_content::style::{LayoutStyle,Sizing};
use lince_controls::look;
use lince_wire::now_ns;
use std::{path::{Path,PathBuf},sync::atomic::AtomicBool,time::Duration};

struct Request {
    spec: Spec,
    until:u64,
    scores:bool,
    playback:bool,
    source:Source,
    photo:Option<PathBuf>,
    stop:Arc<AtomicBool>,
}

#[derive(Clone)]
enum Camera {
    Signal(shared::Selection),
    Hand(super::local::Selection),
}

impl Camera {
    fn current(&self,w:&World)->bool {
        match self { Self::Signal(c)=>c.current(w),Self::Hand(c)=>c.current(w) }
    }
    fn grant(self,spec:Spec,until:u64,scores:bool,photo:Photo,stop:Arc<AtomicBool>,
             worker:Option<shared::Attach>)->Result<Grant,String> {
        match self {
            Self::Signal(c)=>c.grant(spec,until,scores,photo,stop,worker),
            Self::Hand(c)=>c.grant(spec,until,scores,photo,stop,worker),
        }
    }
}

enum Source {
    Generated,
    Worker{endpoint:PathBuf,revision:String,camera:Option<Camera>,microphone:bool},
    Microphone,
    Camera(Camera),
    Recorded{video:Option<PathBuf>,sound:Option<PathBuf>,worker:Option<(PathBuf,String)>},
}

fn read_input(path:&Path,max:u64,refusal:&str)->Result<Vec<u8>,String> {
    use std::io::Read;
    if !path.is_absolute() {return Err(refusal.into());}
    let metadata=std::fs::symlink_metadata(path).map_err(|_|refusal)?;
    if !metadata.is_file() || metadata.len()>max || metadata.len()==0 {return Err(refusal.into());}
    let mut options=std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)] {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK|libc::O_NOCTTY);
    }
    let file=options.open(path).map_err(|_|refusal)?;
    let actual=file.metadata().map_err(|_|refusal)?;
    if !actual.is_file() || actual.len()!=metadata.len() {return Err(refusal.into());}
    #[cfg(unix)] {
        use std::os::unix::fs::MetadataExt;
        if actual.dev()!=metadata.dev() || actual.ino()!=metadata.ino() {return Err(refusal.into());}
    }
    let mut bytes=Vec::with_capacity(metadata.len() as usize);
    file.take(max+1).read_to_end(&mut bytes).map_err(|_|refusal)?;
    if bytes.len() as u64!=metadata.len(){return Err(refusal.into());}
    Ok(bytes)
}

fn open_photo(path:&Path,size:[u32;2])->Result<Photo,String> {
    let refusal="Choose a local PNG or JPEG no larger than the video and at most 1024 pixels per side";
    let bytes=read_input(path,8<<20,refusal)?;
    let revision=blake3::hash(&bytes).to_hex().to_string();
    let mut decoder=image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format().map_err(|_|refusal)?;
    if !matches!(decoder.format(),Some(image::ImageFormat::Png|image::ImageFormat::Jpeg)) {
        return Err(refusal.into());
    }
    let mut limits=image::Limits::default();
    limits.max_image_width=Some(size[0].min(1024));
    limits.max_image_height=Some(size[1].min(1024));
    limits.max_alloc=Some(24<<20);
    decoder.limits(limits);
    let pixels=decoder.decode().map_err(|_|refusal)?.into_rgba8();
    Photo::new(revision,[pixels.width(),pixels.height()],pixels.into_raw().into_boxed_slice())
}

#[cfg(unix)]
async fn local_socket(path:&Path)->Result<std::os::unix::net::UnixStream,String>{
    use std::os::unix::fs::{FileTypeExt,MetadataExt};
    let rejected="Choose your own local media socket in a private directory";
    let uid=rustix::process::getuid().as_raw();
    let stamp=||->Result<(u64,u64),String>{
        let parent=path.parent().ok_or(rejected)?;
        let directory=std::fs::symlink_metadata(parent).map_err(|_|rejected)?;
        let socket=std::fs::symlink_metadata(path).map_err(|_|rejected)?;
        if !path.is_absolute() || !directory.is_dir() || directory.uid()!=uid || directory.mode()&0o077!=0
            || socket.uid()!=uid || !socket.file_type().is_socket() {
            return Err(rejected.into());
        }
        Ok((socket.dev(),socket.ino()))
    };
    let before=stamp()?;
    let stream=tokio::time::timeout(Duration::from_secs(2),tokio::net::UnixStream::connect(path))
        .await.map_err(|_|"Local worker unavailable")?.map_err(|_|rejected)?;
    if before!=stamp()? || stream.peer_cred().map_err(|_|rejected)?.uid()!=uid {
        return Err("The local worker changed. Choose it again".into());
    }
    let stream=stream.into_std().map_err(|_|rejected)?;
    stream.set_nonblocking(false).map_err(|_|rejected)?;
    Ok(stream)
}

impl Request {
    async fn prepare(self)->Result<Grant,String> {
        let Self{spec,until,scores,source,photo,stop,playback}=self;
        let size=spec.size;
        let photo=if let Some(path)=photo {
            tokio::task::spawn_blocking(move||open_photo(&path,size)).await
                .map_err(|_|"Photo decoder stopped")??
        } else {spec.patch.photo()};
        if stop.load(Ordering::Acquire) || now_ns()>=until {return Err("Grant expired".into());}
        // Keep approved files and idle sockets bounded while the operator
        // decides whether to start. The running worker has a separate quota.
        static AVAILABLE:tokio::sync::Semaphore=tokio::sync::Semaphore::const_new(8);
        let permit=AVAILABLE.try_acquire().map_err(|_|"Use or withdraw a pending media grant")?;
        let grant=match source {
            Source::Generated=>{
                if matches!(spec.instruction,super::Instruction::Text(_)) {
                    return Err("Choose mirror or copy for the built-in processor".into());
                }
                Grant::new(spec,until,1,scores,vec![],move|spec,activation|{
                    let processor=processor::built_in(&spec);
                    let pipeline=super::Pipeline::open(spec,activation,photo,processor)?;
                    Ok(Box::new(pipeline) as Box<dyn super::Session>)
                })?
            }
            Source::Recorded{video,sound,worker}=>{
                let settings=spec.clone();
                let file=tokio::task::spawn_blocking(move|| {
                    let gif=video.map(|p|read_input(&p,lince_av::gif::MAX_FILE_BYTES,
                        "Choose an existing GIF up to 32 MiB")).transpose()?;
                    let wav=sound.map(|p|read_input(&p,super::recording::MAX_WAVE,
                        "Choose an existing WAV up to 24 MiB")).transpose()?;
                    super::Recording::new(&settings,gif,wav)
                }).await.map_err(|_|"Recording decoder stopped")??;
                if worker.is_none() && matches!(spec.instruction,super::Instruction::Text(_)) {
                    return Err("Select copy or mirror for the built-in processor".into());
                }
                let attach:Option<shared::Attach>=if let Some((endpoint,revision))=worker {
                    #[cfg(unix)]
                    {
                        let channel=local_socket(&endpoint).await?;
                        Some(Box::new(move|spec,activation,photo,current| {
                            let worker=super::MediaWorker::open(channel,&revision,spec,activation,photo,until,
                                move||current() && now_ns()<until)?;
                            Ok(Box::new(worker) as Box<dyn super::Processor>)
                        }))
                    }
                    #[cfg(not(unix))]
                    {let _=(endpoint,revision); return Err("This client supports in-process recordings".into());}
                } else {None};
                let flag=stop.clone();
                Grant::new(spec,until,1,scores,vec![],move|spec,activation|{
                    let processor=if let Some(open)=attach {
                        open(&spec,activation,&photo,Box::new(move||!flag.load(Ordering::Acquire)))?
                    } else {processor::built_in(&spec)};
                    let pipeline=super::Pipeline::open(spec,activation,photo,processor)?;
                    Ok(Box::new(file.attach(pipeline)?) as Box<dyn super::Session>)
                })?
            }
            Source::Camera(camera)=>camera.grant(spec,until,scores,photo,stop.clone(),None)?,
            Source::Microphone=>super::voice::grant(spec,until,scores,photo,stop.clone(),None)?,
            #[cfg(unix)]
            Source::Worker{endpoint,revision,camera,microphone}=>{
                let channel=local_socket(&endpoint).await?;
                if camera.is_some() || microphone {
                    let attach:shared::Attach=Box::new(move|spec,activation,photo,current| {
                        let worker=super::MediaWorker::open(channel,&revision,spec,activation,photo,until,
                            move||current() && now_ns()<until)?;
                        Ok(Box::new(worker))
                    });
                    if let Some(camera)=camera {
                        if microphone { return Err("Use one authorized source clock".into()); }
                        camera.grant(spec,until,scores,photo,stop.clone(),Some(attach))?
                    } else {
                        super::voice::grant(spec,until,scores,photo,stop.clone(),Some(attach))?
                    }
                } else {
                    let revoked=stop.clone();
                    Grant::generated_worker(spec,until,scores,channel,revision,photo,
                        move||!revoked.load(Ordering::Acquire) && now_ns()<until)?
                }
            }
            #[cfg(not(unix))]
            Source::Worker{..}=>return Err("Choose an in-process view on this client".into()),
        };
        let grant=if playback {
            grant.with_output(super::playback::reserve(until,&stop).await?)?
        } else {grant};
        Ok(grant.revoke_with(stop).reserve(permit))
    }
}

fn current(w:&World,subject:&str)->Result<(ItemId,String,u64),String> {
    let item=crate::geist::item(w,subject)?;
    if w.cell_source(item).is_some() || w.items.get(&item).is_none_or(|it|it.presentational) {
        return Err("Choose a local Square under your control".into());
    }
    let square=w.ext::<Registry>().and_then(|r|r.squares.borrow().get(&item).cloned())
        .ok_or("Select the receiving Square first")?;
    Ok((item,square.incarnation.clone(),square.revision.get()))
}

fn field(w:&mut World,p:NodeIdx,label:&str,default:&str,limit:usize)->NodeIdx {
    look::label(w,p,look::SMALL,look::MUTED,label);
    look::input(w,p,LayoutStyle::default().w(Sizing::Fill(1.)),label,default,limit)
}

fn protected(w:&mut World,parent:NodeIdx,label:&str,f:impl Fn(&mut World)+'static) {
    let node=look::button(w,parent,label,f);
    w.part_key(node,"geist-authority");
}

#[derive(Clone,Copy)]
struct Options {
    mode:Signal<usize>,
    scores:Signal<bool>,
    photo:Signal<bool>,
    disclose:Signal<bool>,
    microphone:Signal<bool>,
    share_sound:Signal<bool>,
    share_clip:Signal<bool>,
    playback:Signal<bool>,
    headphones:Signal<bool>,
    video:NodeIdx,
    sound:NodeIdx,
    path:NodeIdx,
    endpoint:NodeIdx,
    revision:NodeIdx,
    seconds:NodeIdx,
    camera:Signal<Option<Camera>>,
    pending:Signal<Option<Arc<AtomicBool>>>,
    status:Signal<Arc<str>>,
}

impl Options {
    fn supersede(&self,w:&mut World) {
        if let Some(token)=w.peek(self.pending).flatten() {
            token.store(true,Ordering::Release);
        }
        w.set_always(self.pending,None);
    }
    fn grant(self,w:&mut World,subject:String,spec:Spec)->Result<(),String> {
        if w.gated() || w.has_live_modal() {return Err("Complete the current interaction first".into());}
        let address=current(w,&subject)?;
        spec.validate()?;
        let backend=w.ext::<crate::driver::furnish_room::live::Setup>()
            .ok_or("Open a local Cell to authorize a media session")?;
        let runtime=backend.0.runtime().ok_or("Waiting for the Cell")?;
        let seconds=look::field_text(w,self.seconds).trim().parse::<u64>().ok()
            .filter(|n|(1..=900).contains(n)).ok_or("Choose a lifetime of 1 to 900 seconds")?;
        let until=now_ns().checked_add(seconds*1_000_000_000).ok_or("Invalid expiration")?;
        let scores=w.peek(self.scores)==Some(true);
        let playback=w.peek(self.playback)==Some(true);
        if playback && w.peek(self.microphone)==Some(true) && w.peek(self.headphones)!=Some(true) {
            return Err("Use headphones and confirm the output before playing live microphone results".into());
        }
        let path=look::field_text(w,self.path);
        let photo=match (w.peek(self.photo)==Some(true),path.is_empty()) {
            (false,true)=>None,
            (true,false)=>Some(PathBuf::from(path)),
            _=>return Err("Clear the photo path or enable the separate photo grant and choose its file".into()),
        };
        let selection=w.peek(self.camera).flatten();
        let mode=w.peek(self.mode);
        if (mode==Some(3)) != (w.peek(self.disclose)==Some(true)) {
            return Err("Choose camera to worker and explicitly allow the picture transfer, or clear that grant".into());
        }
        if matches!(mode,Some(4|5)) != (w.peek(self.microphone)==Some(true))
            || (mode==Some(5)) != (w.peek(self.share_sound)==Some(true)) {
            return Err("Match the microphone and worker permissions to the chosen input".into());
        }
        let inspected=|| {
            let chosen=selection.clone().ok_or("Inspect the attached camera before granting this view")?;
            if !chosen.current(w) {return Err("Inspect the current camera again".to_string());}
            Ok(chosen)
        };
        let endpoint=|| ->Result<(PathBuf,String),String> {
                let revision=look::field_text(w,self.revision);
                let endpoint=PathBuf::from(look::field_text(w,self.endpoint));
                if !endpoint.is_absolute() || revision.trim().is_empty() || revision.len()>256
                    || revision.chars().any(char::is_control) {
                    return Err("Enter an absolute local socket path and worker revision".into());
                }
                Ok((endpoint,revision))
        };
        if (mode==Some(7)) != (w.peek(self.share_clip)==Some(true)) {
            return Err("Confirm whether this worker may receive your selected recording".into());
        }
        let source=match mode {
            Some(0)=>Source::Generated,
            Some(6|7)=>{
                let path=|n| {
                    let text=look::field_text(w,n);
                    (!text.is_empty()).then(||PathBuf::from(text))
                };
                let worker=if mode==Some(7){Some(endpoint()?)}else{None};
                Source::Recorded{video:path(self.video),sound:path(self.sound),worker}
            }
            Some(1|3|5)=>{
                let (endpoint,revision)=endpoint()?;
                let camera=if mode==Some(3) { Some(inspected()?) } else { None };
                Source::Worker{endpoint,revision,camera,microphone:mode==Some(5)}
            }
            Some(2)=>Source::Camera(inspected()?),
            Some(4)=>Source::Microphone,
            _=>return Err("Choose a source".into()),
        };
        let camera=match &source {
            Source::Camera(c)|Source::Worker{camera:Some(c),..}=>Some(c.clone()),_=>None
        };
        self.supersede(w);
        let stop=Arc::new(AtomicBool::new(false));
        w.set_always(self.pending,Some(stop.clone()));
        w.set(self.scores,false);
        w.set(self.photo,false);
        w.set(self.disclose,false);
        w.set(self.microphone,false);
        w.set(self.share_sound,false);
        w.set(self.share_clip,false);
        w.set(self.playback,false);
        w.set(self.headphones,false);
        w.set(self.status,"Preparing an isolated, one-use input…".into());
        let poster=w.poster();
        let request=Request{spec,until,scores,source,photo,stop:stop.clone(),playback};
        let cleanup=runtime.clone();
        runtime.spawn(async move {
            let result=request.prepare().await;
            poster.post(move|w| {
                if w.peek(self.pending).flatten().is_none_or(|v|!Arc::ptr_eq(&v,&stop)) {return;}
                w.set_always(self.pending,None);
                let result=result.and_then(|grant| {
                    if stop.load(Ordering::Acquire) || current(w,&subject)?!=address
                        || camera.is_some_and(|c|!c.current(w)) {
                        return Err("The target or camera changed. Inspect it before granting access".into());
                    }
                    authorize(w,address.0,grant)
                });
                if let Err(reason)=result { w.set(self.status,Arc::from(reason)); return; }
                let policy=if scores {"shared scores"} else {"private scores"};
                let sound=if playback {"current audio output"} else {"no playback"};
                w.set(self.status,format!("Last approval allowed one start for up to {seconds} s with {policy} and {sound}.").into());
                let poster=w.poster();
                cleanup.spawn(async move {
                    tokio::time::sleep(Duration::from_nanos(until.saturating_sub(now_ns()))).await;
                    stop.store(true,Ordering::Release);
                    poster.post(move |w| {
                        let Some(square)=w.ext::<Registry>().and_then(|r|r.squares.borrow().get(&address.0).cloned()) else{return};
                        if square.incarnation!=address.1 {return;}
                        let pending=square.grant.borrow().as_ref().and_then(Grant::withdrawal)
                            .is_some_and(|v|Arc::ptr_eq(&v,&stop));
                        if pending { square.grant.take(); square.refresh(w); }
                        let retiring=square.active.borrow().as_ref().is_some_and(|a|a.contains(&stop));
                        if retiring {
                            square.active.take();
                            square.refresh(w);
                        }
                    });
                });
            });
        });
        Ok(())
    }
}

pub(crate) fn controls(w:&mut World,p:NodeIdx,subject:String,
                       spec:impl Fn(&World)->Result<Spec,String>+'static) {
    let group=look::column(w,p,6.);
    w.part_key(group,"geist-authority");
    let mode=w.signal(0usize);
    lince_controls::select(w,group,"Permission for one start",vec![
        Arc::from("Generated input here"),Arc::from("Generated input to local worker"),
        Arc::from("Attached camera here, silent"),Arc::from("Attached camera to local worker, silent"),
        Arc::from("Microphone level here"),Arc::from("Microphone to local worker"),
        Arc::from("Saved media here"),Arc::from("Saved media to local worker")],mode);
    look::paragraph(w,group,look::SMALL,look::MUTED,
        "The draft saves the instruction, role and stream settings. Choose a trusted private media-v1 socket owned by your user. The worker receives your instruction, the selected video and an optional photo. Generated input includes test tones. The camera sends silent video. A microphone session uses a generated picture. Lince does not record audio. Playback is off unless you allow it separately.");
    let opts=Options{mode,scores:w.signal(false),photo:w.signal(false),disclose:w.signal(false),
        microphone:w.signal(false),share_sound:w.signal(false),
        share_clip:w.signal(false),playback:w.signal(false),headphones:w.signal(false),
        video:field(w,group,"Saved picture track · GIF path","",4096),
        sound:field(w,group,"Saved sound track · 48 kHz WAV path","",4096),
        path:field(w,group,"Optional local PNG or JPEG path","",4096),
        endpoint:field(w,group,"Private worker socket","",4096),
        revision:field(w,group,"Expected worker revision","",256),
        seconds:field(w,group,"Expire after seconds","60",4),
        camera:w.signal(None), pending:w.signal(None),status:w.signal("No new grant".into())};
    let row=look::wrap_row(w,group);
    for (signal,label) in [(opts.photo,"Include photo"),(opts.scores,"Share scores with Rules"),
        (opts.disclose,"Send camera frames to this worker"),
        (opts.microphone,"Use the default microphone"),(opts.share_sound,"Send microphone audio to this worker"),
        (opts.share_clip,"Send the selected recording to this worker"),
        (opts.playback,"Play processed sound on the current output at 10% gain"),
        (opts.headphones,"Headphones connected for live microphone playback")] {
        let node=look::toggle(w,row,move|w|
            format!("{label} · {}",if w.get(signal) {"yes"} else {"no"}).into(),
            move|w|{let next=w.peek(signal)!=Some(true); w.set(signal,next);});
        w.part_key(node,"geist-authority");
    }
    look::paragraph(w,group,look::SMALL,look::MUTED,
        "Enable Hand Camera or attach a trusted Signal in Camera feeds. Inspect the intended source here. A Signal requires matching dimensions. A Hand Camera view scales to the requested size. Both use host receipt times. Only allow picture transfers to a processor you trust.");
    look::paragraph(w,group,look::SMALL,look::MUTED,
        "For live sound, select the default 48 kHz microphone for one start. Use at least 60 frames and an age of 100 to 400 ms. The built-in score measures peak volume. To recognize words, separately authorize a trusted speech worker. Input times are host receipt windows.");
    look::paragraph(w,group,look::SMALL,look::MUTED,
        "For saved media, enter an absolute GIF or WAV path, or both. Match the GIF size. Each selected track must cover the chosen number of frames at 60 Hz. Missing tracks use black or silence.");
    let row=look::wrap_row(w,group);
    protected(w,row,"Inspect Hand Camera",move|w| {
        match super::local::inspect(w) {
            Ok(c)=>{
                w.set(opts.status,format!("Hand Camera {} selected",c.index()).into());
                w.set_always(opts.camera,Some(Camera::Hand(c)));
            }
            Err(reason)=>{w.set_always(opts.camera,None);w.set(opts.status,reason.into());}
        }
    });
    protected(w,row,"Inspect camera Signal",move|w| {
        match shared::inspect(w) {
            Ok(c)=>{
                w.set(opts.status,format!("Place {} · {} × {} · host receipt windows",c.place,c.size[0],c.size[1]).into());
                w.set_always(opts.camera,Some(Camera::Signal(c)));
            }
            Err(reason)=>{w.set_always(opts.camera,None);w.set(opts.status,reason.into());}
        }
    });
    look::status(w,group,"Camera selected for a grant",move|w| match w.get(opts.camera) {
        Some(Camera::Hand(c))=>format!("Hand Camera {} · silent",c.index()).into(),
        Some(Camera::Signal(c))=>format!("Signal place {} · {} × {} · silent",c.place,c.size[0],c.size[1]).into(),
        None=>"No camera selected".into(),
    });
    let row=look::wrap_row(w,group);
    let id=subject.clone();
    protected(w,row,"Grant one start",move|w| {
        if let Err(reason)=spec(w).and_then(|spec|opts.grant(w,id.clone(),spec)) {
            w.set(opts.status,reason.into());
        }
    });
    let id=subject.clone();
    protected(w,row,"Stop sound only",move|w|{
        opts.supersede(w);
        w.set(opts.playback,false);
        w.set(opts.headphones,false);
        if let Ok((item,_,_))=current(w,&id)
            && let Some(square)=w.ext::<Registry>().and_then(|r|r.squares.borrow().get(&item).cloned()) {
            if let Some(grant)=square.grant.borrow_mut().as_mut() {grant.sound.take();}
            if let Some(session)=square.active.borrow().as_ref() {session.mute();}
            square.refresh(w);
            w.set(opts.status,"Playback withdrawn. A new grant is needed to play sound.".into());
        }
    });
    let target=subject.clone();
    protected(w,row,"Revoke input and stop",move|w|{
        opts.supersede(w);
        if let Ok((item,_,_))=current(w,&subject){withdraw(w,item);}
        w.set_field_text(opts.path,"");
        w.set_field_text(opts.endpoint,"");
        w.set_field_text(opts.revision,"");
        w.set_always(opts.camera,None);
        w.set(opts.scores,false);
        w.set(opts.photo,false);
        w.set(opts.disclose,false);
        w.set(opts.microphone,false);
        w.set(opts.share_sound,false);
        w.set(opts.share_clip,false);
        w.set(opts.playback,false);
        w.set(opts.headphones,false);
        w.set_field_text(opts.video,"");
        w.set_field_text(opts.sound,"");
        w.set(opts.status,"Grant withdrawn".into());
    });
    look::status(w,group,"Current Square input",move|w|{
        let Ok((item,_,_))=current(w,&target) else{return "Choose a local Square".into()};
        let Some(square)=w.ext::<Registry>().and_then(|r|r.squares.borrow().get(&item).cloned()) else{
            return "No media receiver".into();
        };
        let _=w.get(square.changed);
        let queued=square.grant.borrow().as_ref()
            .filter(|g|g.expires()>now_ns()).map(|g|if g.scores() {
                "One start available with scores"
            } else {"One start available with private scores"}).unwrap_or("No pending grant");
        let live=square.active.borrow().as_ref().map(|a|match (a.finished(),a.score_generation().is_some()){
            (false,true)=>"running with scores",
            (false,false)=>"running with private scores",
            (true,true)=>"finished with scores",
            (true,false)=>"finished",
        }).unwrap_or("idle");
        let sound=if square.active.borrow().as_ref().is_some_and(|a|a.audible()) {
            "playback authorized"
        } else if square.grant.borrow().as_ref().is_some_and(|g|g.sound.is_some()) {
            "output reserved for one start"
        } else {"silent"};
        format!("{queued} · {live} · {sound}").into()
    });
    look::status(w,group,"Media authorization",move|w|w.get(opts.status));
    w.on_cleanup(move|w|{
        if let Some(token)=w.peek(opts.pending).flatten() { token.store(true,Ordering::Release); }
    });
}

#[cfg(all(test, target_os = "linux"))]
mod source_memory;

#[cfg(test)]
#[tokio::test]
async fn operator_grant_binds_private_photo_to_fixed_settings() {
    let scratch=tempfile::tempdir().unwrap();
    let path=scratch.path().join("private-operator-photo.png");
    image::RgbaImage::from_pixel(2,2,image::Rgba([11,22,33,255])).save(&path).unwrap();
    assert!(open_photo(&path,[1,1]).is_err());
    let spec=Spec {size:[16,16],frames:1,source:Some("local-video".into()),..Spec::default()};
    let request=||Request {spec:spec.clone(),until:now_ns()+60_000_000_000,scores:false,playback:false,
        source:Source::Generated,photo:Some(path.clone()),stop:Arc::new(AtomicBool::new(false))};
    let withdrawn=request();
    let stop=withdrawn.stop.clone();
    let grant=withdrawn.prepare().await.unwrap();
    assert!(grant.admits(&spec));
    assert!(!grant.scores());
    assert!(!grant.admits(&Spec {frames:2,..spec.clone()}));
    stop.store(true,Ordering::Release);
    assert!(!grant.admits(&spec));
    let grant=request().prepare().await.unwrap();
    std::fs::remove_file(&path).unwrap();
    let mut session=grant.open(&spec,super::Activation{generation:7,epoch:1,
        calibration:1,origin_ns:now_ns()}).unwrap();
    let end=session.pipeline().interval(0).unwrap().end_ns;
    let result=session.pipeline().generate(0,||end).unwrap();
    assert_eq!(&result.video.bytes().unwrap()[..4],&[11,22,33,255]);
    assert!(!serde_json::to_string(session.pipeline().settings()).unwrap().contains("private-operator-photo"));
}
