//! A native source opens a pre-authorized private connection. Only the negotiated
//! frames cross it. The protocol never names a device, socket or arbitrary file.
//! Headers are length-prefixed UTF-8. Image and audio follow as exact byte spans.
use super::{Activation, Grant, Inputs, Photo, Pipeline, Processor, Reply, Session, Spec, WINDOW};
use lince_wire::now_ns;
use serde_json::{Value, json};
use std::{io::{self, Read, Write}, time::Duration};

const HEADER: usize = 64 << 10;

/// The native provider supplies an authenticated, already-connected endpoint.
/// Implementations must apply each deadline to both directions of the stream.
pub trait Channel: Read + Write + Send {
    fn timeout(&self, left: Duration) -> io::Result<()>;
}

#[cfg(unix)]
impl Channel for std::os::unix::net::UnixStream {
    fn timeout(&self, left: Duration) -> io::Result<()> {
        self.set_read_timeout(Some(left))?;
        self.set_write_timeout(Some(left))
    }
}

struct Port {
    io: Box<dyn Channel>,
    allowed: Box<dyn Fn() -> bool + Send>,
    deadline: u64,
}

fn transient(e:&io::Error)->bool {
    matches!(e.kind(),io::ErrorKind::Interrupted|io::ErrorKind::WouldBlock|io::ErrorKind::TimedOut)
}

impl Port {
    fn ready(&self) -> Result<(), String> {
        let left = self.deadline.saturating_sub(now_ns());
        if left == 0 || !(self.allowed)() {
            return Err("Media transfer expired or was withdrawn".into());
        }
        // A blocked peer must not hold up cancellation until its full reply deadline.
        self.io.timeout(Duration::from_nanos(left.min(20_000_000))).map_err(|_|"No bounded media transport".into())
    }
    fn write(&mut self, mut data: &[u8]) -> Result<(),String> {
        while !data.is_empty() {
            self.ready()?;
            let n = match self.io.write(&data[..data.len().min(128 << 10)]) {
                Ok(n)=>n,
                Err(e) if transient(&e)=>continue,
                _=>return Err("Media worker disconnected".into()),
            };
            if n == 0 { return Err("Incomplete media upload".into()); }
            data = &data[n..];
        }
        Ok(())
    }
    fn read(&mut self, mut data: &mut [u8]) -> Result<(),String> {
        while !data.is_empty() {
            self.ready()?;
            let n = match self.io.read(data) {
                Ok(n)=>n,
                Err(e) if transient(&e)=>continue,
                _=>return Err("Media worker disconnected".into()),
            };
            if n == 0 { return Err("Incomplete media reply".into()); }
            data = &mut data[n..];
        }
        Ok(())
    }
    fn send(&mut self, header:&Value) -> Result<(),String> {
        let encoded=serde_json::to_vec(header).map_err(|_|"Invalid media header")?;
        if encoded.len()>HEADER {return Err("Media header exceeds allowance".into());}
        self.write(&(encoded.len() as u32).to_be_bytes())?;
        self.write(&encoded)
    }
    fn receive(&mut self) -> Result<Value,String> {
        self.ready()?;
        self.io.flush().map_err(|_|"Media request interrupted")?;
        let mut size=[0;4];
        self.read(&mut size)?;
        let n=u32::from_be_bytes(size) as usize;
        if !(1..=HEADER).contains(&n) {return Err("Invalid media reply size".into());}
        let mut bytes=vec![0;n];
        self.read(&mut bytes)?;
        nucleus::geist::graph::decode(&bytes)
    }
}

/// One independent stream per activation. The processor is usable off-screen
/// through Pipeline::submit with leased video, recorded clips or generated data.
pub struct MediaWorker {
    port: Option<Port>,
    session: String,
    schema: String,
    spec: Spec,
    activation: Activation,
    photo: String,
    expires_ns: u64,
    previous: Option<u32>,
}

impl MediaWorker {
    /// Negotiate before transferring any pixels, sound or instructions.
    /// Recheck the source, worker and recipient grant before every transfer.
    pub fn open(stream: impl Channel + 'static, revision: &str, spec: &Spec,
        activation: Activation, photo: &Photo, expires_ns: u64,
        allowed: impl Fn() -> bool + Send + 'static) -> Result<Self,String> {
        spec.validate()?;
        if spec.source.is_none() || revision.is_empty() || revision.len()>256 ||
            revision.contains(char::is_control) || activation.epoch==0 || activation.generation==0 ||
            photo.size()[0]>spec.size[0] || photo.size()[1]>spec.size[1] {
            return Err("Choose an authorized role, processor revision and compatible photo".into());
        }
        let mut port=Port { io:Box::new(stream),allowed:Box::new(allowed),
            deadline:expires_ns.min(now_ns().saturating_add(2_000_000_000)) };
        let layout=json!({"size":spec.size,"image":"rgba8-srgb","audio":"i16-le","channels":2,
            "rate":super::AUDIO_RATE,"samples":WINDOW,"frames":spec.frames,
            "photo":photo.size(),"reply":spec.processor});
        let schema=nucleus::json::sha256_hex(&layout).map_err(|e|e.to_string())?;
        let session=nucleus::new_uid("stream");
        let hello=json!({"version":2,"op":"hello","codec":"media-v1","session":session,
            "revision":revision,"schema":schema,"layout":layout,"max_header":HEADER,
            "requests":1,"cancel":"disconnect","state":"explicit","max_microusd":0});
        port.send(&hello)?;
        if port.receive()?!=hello {return Err("Media negotiation failed".into());}
        let settings=json!({"session":session,"schema":schema,"op":"settings",
            "generation":activation.generation.to_string(),"epoch":activation.epoch.to_string(),
            "calibration":activation.calibration.to_string(),"instruction":spec.instruction.text(),
            "photo_revision":photo.revision(),"bytes":photo.rgba().len()});
        port.send(&settings)?;
        port.write(photo.rgba())?;
        let ready=json!({"op":"ready","session":session,"schema":schema});
        if port.receive()?!=ready {return Err("Worker rejected the static inputs".into());}
        Ok(Self { port:Some(port), session, schema, spec:spec.clone(), activation,
            photo:photo.revision().into(), expires_ns, previous:None })
    }
}

impl Processor for MediaWorker {
    fn process(&mut self, sample: Inputs<'_>, video:&mut [u8], audio:&mut [u8]) -> Result<Reply,String> {
        let mut port=self.port.take().ok_or("Session ended")?;
        let bytes=self.spec.size[0] as usize*self.spec.size[1] as usize*4;
        if sample.generation!=self.activation.generation || sample.interval.epoch!=self.activation.epoch
            || sample.index>=self.spec.frames || self.previous.is_some_and(|i|i>=sample.index)
            || sample.instruction!=self.spec.instruction.text() || sample.size!=self.spec.size
            || self.photo!=sample.photo.revision() || sample.rgba.len()!=bytes || video.len()!=bytes
            || sample.stereo_i16_le.len()!=WINDOW as usize*4 || audio.len()!=sample.stereo_i16_le.len()
            || Some(&sample.samples)!=super::RATE.span(u64::from(sample.index),super::AUDIO_RATE).as_ref() {
            return Err("Media transfer does not match the authorized view".into());
        }
        sample.interval.validate()?;
        port.deadline=self.expires_ns.min(sample.interval.end_ns.saturating_add(self.spec.age_ns())
            .saturating_sub(sample.interval.uncertainty_ns));
        let ticket=nucleus::new_uid("frame");
        let key=json!({"session":self.session,"schema":self.schema,"ticket":ticket,"index":sample.index,
            "interval":sample.interval,"first":sample.samples.start.to_string(),
            "after":sample.samples.end.to_string()});
        port.send(&json!({"op":"process","key":key,"remaining_ns":port.deadline.saturating_sub(now_ns()).to_string()}))?;
        port.write(sample.rgba)?;
        port.write(sample.stereo_i16_le)?;
        let mut message=port.receive()?;
        if message["key"]!=key || message["op"]!="final" ||
            message.as_object().is_none_or(|fields|fields.len()!=3) {
            return Err("Uncorrelated media reply".into());
        }
        let reply=serde_json::from_value::<Reply>(message["reply"].take()).map_err(|_|"Invalid frame result")?;
        port.read(video)?;
        port.read(audio)?;
        port.ready()?;
        self.previous=Some(sample.index);
        self.port=Some(port);
        Ok(reply)
    }
}

impl Grant {
    /// Explicitly allow the named worker to receive this photo, instruction and
    /// generated fixture. Live camera owners use MediaWorker::open on their own
    /// acquisition route, with its separate capture and disclosure checks.
    pub fn generated_worker(spec: Spec, expires_ns:u64, public_scores:bool,
        stream:impl Channel + 'static, revision:String, photo:Photo,
        allowed:impl Fn() -> bool + Send + 'static) -> Result<Self,String> {
        Self::new(spec,expires_ns,1,public_scores,vec![],move|spec,activation| {
            let session=MediaWorker::open(stream,&revision,&spec,activation,&photo,expires_ns,allowed)?;
            let pipeline=Pipeline::open(spec,activation,photo,Box::new(session))?;
            Ok(Box::new(pipeline) as Box<dyn Session>)
        })
    }
}

#[cfg(all(test,unix))]
mod tests {
    use super::*;
    use std::{os::unix::net::UnixStream, sync::{Arc, atomic::{AtomicBool, Ordering}}};

    #[test]
    fn worker_uses_private_binary_payloads_and_the_current_clock() {
        let (a,b)=UnixStream::pair().unwrap();
        let until=now_ns()+10_000_000_000;
        let server=std::thread::spawn(move||{
            let mut port=Port {io:Box::new(a), allowed:Box::new(||true), deadline:until};
            let hello=port.receive().unwrap();
            assert_eq!(hello["codec"],"media-v1");
            assert!(hello.get("instruction").is_none());
            port.send(&hello).unwrap();
            let settings=port.receive().unwrap();
            assert_eq!(settings["op"],"settings");
            let mut data=[0u8;16];
            port.read(&mut data).unwrap();
            assert_eq!(data[..4],[255,180,0,255]);
            port.send(&json!({"session":hello["session"],"schema":hello["schema"],"op":"ready"})).unwrap();
            let req=port.receive().unwrap();
            assert_eq!(req["key"]["first"],"0");
            let mut rgba=[0;16*16*4];
            let mut audio=[0;3200];
            port.read(&mut rgba).unwrap();
            port.read(&mut audio).unwrap();
            port.send(&json!({"op":"final","key":req["key"],"reply":{
                "kind":"frame","index":0,"score":0.5,"caption":"First"}})).unwrap();
            port.write(&rgba).unwrap();
            port.write(&audio).unwrap();
            // Losing the grant closes the session before another frame.
            let mut unexpected=[0;1];
            assert!(port.read(&mut unexpected).is_err());
        });
        let spec=Spec {source:Some("recording".into()),frames:2,size:[16,16],max_age_ms:500,..Spec::default()};
        let photo=spec.patch.photo();
        let activation=Activation {epoch:2,generation:7,origin_ns:now_ns(),calibration:3};
        let permit=Arc::new(AtomicBool::new(true));
        let allowed=permit.clone();
        let peer=MediaWorker::open(b,"fixture-v1",&spec,activation,&photo,until,
            move||allowed.load(Ordering::Acquire)).unwrap();
        let mut pipe=Pipeline::open(spec,activation,photo,Box::new(peer)).unwrap();
        let time=pipe.interval(0).unwrap().end_ns;
        let result=pipe.generate(0,||time).unwrap();
        assert_eq!(result.caption,"First");
        assert_eq!(result.score,0.5);
        drop(result);
        permit.store(false,Ordering::Release);
        let time=pipe.interval(1).unwrap().end_ns;
        assert!(pipe.generate(1,||time).is_err());
        drop(pipe);
        server.join().unwrap();
    }
}
