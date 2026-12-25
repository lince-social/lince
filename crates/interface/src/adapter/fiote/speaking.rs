use super::audio::{Voice, ensure_active, note};
use crate::adapter::runs::RunCtx;
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use cell::{
    fiote_communication::speech::voice,
    speech::{Host, Request, Service},
};
use lince_fiote_castle::session::voice::Feedback;
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
pub(in crate::adapter) fn chunks(markdown: &str) -> Result<VecDeque<String>, String> {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};
    if markdown.len() > 262_144 {
        return Err(
            "This reply is too long to read aloud. Ask for a shorter spoken summary.".into(),
        );
    }
    let mut plain = String::new();
    let mut skip = 0usize;
    for event in Parser::new(markdown) {
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock | Tag::Image { .. }) => skip += 1,
            Event::End(TagEnd::CodeBlock | TagEnd::HtmlBlock | TagEnd::Image) => {
                skip = skip.saturating_sub(1);
                plain.push(' ');
            }
            Event::Text(text) if skip == 0 => {
                plain.push_str(&text);
                plain.push(' ');
            }
            Event::SoftBreak
            | Event::HardBreak
            | Event::End(TagEnd::Paragraph | TagEnd::Heading(_))
                if skip == 0 =>
            {
                plain.push(' ')
            }
            _ => {}
        }
    }
    if plain.chars().count() > 12_000 {
        return Err(
            "This reply is too long to read aloud. Ask for a shorter spoken summary.".into(),
        );
    }
    let mut chunks = VecDeque::new();
    let mut chunk = String::new();
    for word in plain.split_whitespace() {
        if word.chars().count() > 300 {
            return Err(
                "The reply contains a word too long for speech. Ask for a spoken summary.".into(),
            );
        }
        if chunk.chars().count() + word.chars().count() + 1 > 300 {
            chunks.push_back(std::mem::take(&mut chunk));
        }
        if !chunk.is_empty() {
            chunk.push(' ');
        }
        chunk.push_str(word);
    }
    if !chunk.is_empty() {
        chunks.push_back(chunk);
    }
    if chunks.is_empty() {
        return Err("This reply contains no user-facing text to speak.".into());
    }
    Ok(chunks)
}

fn clip(audio: &cell::FioteSecret) -> Result<lince_av::audio::Clip, String> {
    if audio.0.len() > 3_000_000 {
        return Err("Spoken audio exceeds its limit.".into());
    }
    let bytes = BASE64.decode(&audio.0).map_err(|error| error.to_string())?;
    let reader =
        hound::WavReader::new(std::io::Cursor::new(bytes)).map_err(|error| error.to_string())?;
    let spec = reader.spec();
    if spec.channels != 1
        || spec.sample_rate != 24_000
        || spec.bits_per_sample != 16
        || spec.sample_format != hound::SampleFormat::Int
        || reader.duration() == 0
        || reader.duration() > 24_000 * 45
    {
        return Err("The English voice returned an unsupported audio format.".into());
    }
    let samples = reader
        .into_samples::<i16>()
        .map(|sample| sample.map(|sample| f32::from(sample) / 32768.0))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    Ok(lince_av::audio::Clip {
        samples: samples.into(),
        rate: 24_000,
    })
}

struct Job {
    host: Arc<Host>,
    id: Option<String>,
}
impl Drop for Job {
    fn drop(&mut self) {
        if let Some(job) = self.id.take()
            && let Ok(h) = tokio::runtime::Handle::try_current()
        {
            let host = self.host.clone();
            h.spawn(async move {
                let _ = host
                    .handle(Request::Voice {
                        request: voice::Request::Cancel { job },
                    })
                    .await;
            });
        }
    }
}
struct Sound(lince_av::audio::ClipHandle);
impl Drop for Sound {
    fn drop(&mut self) {
        self.0.stop();
    }
}
struct Speaking<'a>(&'a AtomicBool);
impl Drop for Speaking<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
pub(super) async fn read(
    service: &Voice,
    host: Arc<Host>,
    ctx: &RunCtx,
    text: String,
    output: Option<String>,
    voice: String,
    volume: u8,
) -> Result<Feedback, String> {
    if volume == 0 {
        return Ok(Feedback::Note("Muted".into()));
    }
    let chunks = chunks(&text)?;
    let total = chunks.len();
    let _exclusive = service
        .output()
        .try_lock()
        .map_err(|_| "Stop the current spoken reply first")?;
    service.speaking().store(true, Ordering::Release);
    let _speaking = Speaking(service.speaking());
    let audio = service.device()?;
    audio.set_output(output);
    for (index, text) in chunks.into_iter().enumerate() {
        ensure_active(ctx)?;
        note(
            ctx,
            &format!("Preparing spoken reply · {} of {total}", index + 1),
        );
        let clip = synthesize_with(&host, text, voice.clone()).await?;
        let duration = Duration::from_secs_f64(clip.samples.len() as f64 / clip.rate as f64);
        let (tx, rx) = tokio::sync::oneshot::channel();
        ensure_active(ctx)?;
        let _sound = Sound(
            audio
                .mixer()
                .play(
                    clip,
                    f32::from(volume.min(100)) / 100.,
                    Some(Box::new(move |whole| {
                        let _ = tx.send(whole);
                    })),
                )
                .map_err(|e| e.to_string())?,
        );
        note(ctx, &format!("Reading reply · {} of {total}", index + 1));
        let whole = tokio::time::timeout(duration + Duration::from_secs(3), rx)
            .await
            .map_err(|_| {
                service
                    .speaker_error()
                    .unwrap_or_else(|| "Speaker did not finish playback".into())
            })?
            .map_err(|_| "Spoken reply stopped")?;
        if !whole {
            return Err("Spoken reply stopped".into());
        }
        if let Some(e) = service.speaker_error() {
            return Err(e);
        }
    }
    Ok(Feedback::Note("Finished reading the reply".into()))
}

pub(in crate::adapter) async fn synthesize(
    host: &Arc<Host>,
    text: String,
) -> Result<lince_av::audio::Clip, String> {
    synthesize_with(host, text, String::new()).await
}

async fn synthesize_with(
    host: &Arc<Host>,
    text: String,
    voice: String,
) -> Result<lince_av::audio::Clip, String> {
    let id = nucleus::new_uid("speech");
    let mut job = Job {
        host: host.clone(),
        id: Some(id.clone()),
    };
    let mut s = host
        .handle(Request::Voice {
            request: voice::Request::Speak {
                voice,
                job: id.clone(),
                text,
            },
        })
        .await?;
    let clip = loop {
        if let Some(j) = &s.voice.job
            && j.id == id
            && !j.pending
        {
            if let Some(e) = &j.error {
                return Err(e.clone());
            }
            break clip(j.audio.as_ref().ok_or("Voice returned no audio")?)?;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
        s = host
            .handle(Request::Voice {
                request: voice::Request::Poll { job: id.clone() },
            })
            .await?;
    };
    job.id = None;
    Ok(clip)
}
