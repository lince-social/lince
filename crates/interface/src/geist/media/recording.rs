//! File input is an immutable, bounded pair of byte strings. Playback uses
//! the same media deadlines and processor as live input. No player, decoder
//! subprocess, file path, sound device or screen is required.
use super::{AUDIO_RATE,Block,Pipeline,RATE,ResultFrame,Session,Spec,WINDOW};
use lince_av::gif::{Gif,MAX_FILE_BYTES};
use std::io::Cursor;
use hound::{SampleFormat,WavReader};

type Bytes=Cursor<Vec<u8>>;
pub(super) const MAX_WAVE:u64=24<<20;

/// GIF frames hold for their declared duration. Optional WAV is 48 kHz PCM16
/// or f32, mono or stereo. An omitted track is explicit black or silence.
pub struct Recording {
    video:Option<Gif<Bytes>>,
    audio:Option<WavReader<Bytes>>,
    spec:Spec,
    bytes:usize,
}

impl Recording {
    pub fn new(settings:&Spec,video:Option<Vec<u8>>,audio:Option<Vec<u8>>)->Result<Self,String> {
        settings.validate()?;
        if settings.source.is_none() || video.is_none() && audio.is_none() {
            return Err("Select a recording and its authorized source role".into());
        }
        let bytes=video.as_ref().map_or(0,Vec::len).saturating_add(audio.as_ref().map_or(0,Vec::len));
        let end=RATE.interval(1,u64::from(settings.frames-1),0).ok_or("Invalid file interval")?.end_ns;
        let video=if let Some(data)=video {
            if data.len() as u64>MAX_FILE_BYTES {return Err("The GIF exceeds 32 MiB".into());}
            let gif=Gif::open(Cursor::new(data)).map_err(|_|"Invalid GIF")?;
            if gif.timeline().size!=settings.size || gif.timeline().duration<end as i64 {
                return Err("Match the GIF resolution and shorten the requested duration".into());
            }
            Some(gif)
        } else {None};
        let audio=if let Some(data)=audio {
            if data.len() as u64>MAX_WAVE {return Err("The WAV exceeds 24 MiB".into());}
            let reader=WavReader::new(Cursor::new(data)).map_err(|_|"Invalid WAV")?;
            let f=reader.spec();
            if !(1..=2).contains(&f.channels) || f.sample_rate!=AUDIO_RATE
                || !matches!((f.sample_format,f.bits_per_sample),(SampleFormat::Int,16)|(SampleFormat::Float,32))
                || reader.duration()<settings.frames*WINDOW {
                return Err("Use mono or stereo 48 kHz PCM16 or float WAV covering the requested duration".into());
            }
            Some(reader)
        } else {None};
        Ok(Self {video,audio,spec:settings.clone(),bytes})
    }

    pub fn bytes(&self)->usize {self.bytes}

    pub fn attach(self,pipeline:Pipeline)->Result<Recorded,String> {
        if pipeline.settings()!=&self.spec {return Err("The recording settings changed".into());}
        Ok(Recorded{source:self,pipeline,next:0})
    }
}

pub struct Recorded {
    source:Recording,
    pipeline:Pipeline,
    next:u32,
}

fn sound(reader:&mut WavReader<Bytes>,out:&mut [u8])->Result<(),String> {
    let format=reader.spec();
    let mut sample=||->Result<i16,String>{
        match format.sample_format {
            SampleFormat::Int=>reader.samples::<i16>().next().and_then(Result::ok)
                .ok_or_else(||"Incomplete PCM".into()),
            SampleFormat::Float=>{
                let v=reader.samples::<f32>().next().and_then(Result::ok)
                    .filter(|v|v.is_finite() && v.abs()<=1.).ok_or("Invalid WAV sample")?;
                Ok((v*32767.).round() as i16)
            }
        }
    };
    for frame in out.chunks_exact_mut(4) {
        let left=sample()?;
        let right=if format.channels==2 {sample()?} else {left};
        frame[..2].copy_from_slice(&left.to_le_bytes());
        frame[2..].copy_from_slice(&right.to_le_bytes());
    }
    Ok(())
}

impl Recorded {
    pub fn window(&mut self,index:u32,now:impl Fn()->u64)->Result<ResultFrame,String> {
        if index!=self.next || index>=self.source.spec.frames {
            return Err("Read recording windows once in order".into());
        }
        self.next+=1;
        let activation=self.pipeline.activation();
        let time=self.pipeline.interval(index).ok_or("Invalid playback time")?;
        let sample=Block {activation,index,video:time,audio:time,
            samples:RATE.span(u64::from(index),AUDIO_RATE).ok_or("Invalid audio rate")?};
        let Recording { video,audio,.. }=&mut self.source;
        let result=self.pipeline.submit(sample,|out|{
            if let Some(gif)=video {
                let pos=(time.start_ns-activation.origin_ns) as i64;
                let frame=gif.timeline().frame_at(pos);
                while gif.next_index()<=frame {
                    gif.advance().map_err(|_|"GIF decode failed")?.ok_or("Incomplete GIF")?;
                }
                if gif.canvas().len()!=out.len() {return Err("Invalid GIF size".into());}
                out.copy_from_slice(gif.canvas());
            } else {
                for pixel in out.chunks_exact_mut(4) {pixel.copy_from_slice(&[0,0,0,255]);}
            }
            Ok(0)
        },|out|{
            if let Some(wav)=audio {sound(wav,out)?;} else {out.fill(0);}
            Ok(())
        },now);
        // The audio cursor may have advanced partway on failure. Fail the
        // session as a unit, never attach those bytes to another window.
        if result.is_err() {self.pipeline.revoke();}
        result
    }
}

impl Session for Recorded {
    fn pipeline(&mut self)->&mut Pipeline {&mut self.pipeline}
    fn next(&mut self,index:u32)->Result<ResultFrame,String>{self.window(index,lince_wire::now_ns)}
}

