use crate::private;
use std::{
    fs::File,
    io::{self, Read},
    sync::Arc,
};

#[derive(Debug)]
pub struct Recordings(File);

impl Recordings {
    pub fn resume(dir: &File) -> io::Result<Option<Self>> {
        match private::subdir(dir, "recordings") {
            Ok(fd) => Ok(Some(Self(fd))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn name(path: &str) -> Option<&str> {
        let name = path.strip_prefix("recordings/")?;
        (!name.starts_with('.')
            && name.ends_with(".wav")
            && name.len() <= 128
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)))
        .then_some(name)
    }

    pub fn read(
        &self,
        path: &str,
        limit: u64,
        active: impl Fn() -> bool,
    ) -> Result<Arc<[u8]>, Arc<str>> {
        let read = || -> io::Result<Vec<u8>> {
            let name = Self::name(path)
                .ok_or_else(|| io::Error::other("Choose a WAV file in this sample's recordings"))?;
            let f = private::read(&self.0, name)?;
            let metadata = f.metadata()?;
            let limit = limit.min(64 << 20);
            if !metadata.is_file() || metadata.len() > limit {
                return Err(io::Error::other(
                    "Practice recording exceeds the file limit or is not a regular file",
                ));
            }
            let mut bytes = Vec::with_capacity(metadata.len() as usize);
            let mut input = f.take(limit + 1);
            let mut buffer = [0u8; 32 * 1024];
            while active() {
                let count = input.read(&mut buffer)?;
                if count == 0 {
                    break;
                }
                bytes.extend_from_slice(&buffer[..count]);
            }
            if !active() {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Recording read cancelled",
                ));
            }
            if bytes.len() as u64 > limit {
                return Err(io::Error::other(
                    "Practice recording exceeds the file limit",
                ));
            }
            Ok(bytes)
        };
        read().map(Into::into).map_err(|e| e.to_string().into())
    }

    #[cfg(unix)]
    pub fn list(&self) -> io::Result<Vec<String>> {
        let dir = rustix::fs::Dir::read_from(&self.0)?;
        let mut names = Vec::new();
        for entry in dir {
            let entry = entry?;
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            let path = format!("recordings/{name}");
            if Self::name(&path).is_some() && entry.file_type() == rustix::fs::FileType::RegularFile
            {
                names.push(path);
            }
        }
        names.sort_unstable();
        Ok(names)
    }
    #[cfg(windows)]
    pub fn list(&self) -> io::Result<Vec<String>> {
        let mut names = vec![];
        for entry in cap_primitives::fs::read_dir(&self.0, std::path::Path::new("."))? {
            let entry = entry?;
            let path = format!("recordings/{}", entry.file_name().to_string_lossy());
            if Self::name(&path).is_some() && entry.file_type()?.is_file() {
                names.push(path);
            }
        }
        names.sort_unstable();
        Ok(names)
    }
}

pub(super) const SAMPLE: &str = "recordings/instinct-demo.wav";

pub(super) async fn prepare(root: std::path::PathBuf) -> Result<(), String> {
    use crate::adapter::media::library::{Clip, Library};
    tokio::task::spawn_blocking(move || {
        let rate = 16_000;
        let duration = 20;
        let mut samples = Vec::with_capacity((rate * duration) as usize);
        for i in 0..rate * duration {
            let t = i as f32 / rate as f32;
            let phase = t % 2.;
            let envelope = (phase / 0.025).clamp(0., 1.) * ((0.3 - phase) / 0.08).clamp(0., 1.);
            samples.push(0.045 * envelope * (t * 440. * std::f32::consts::TAU).sin());
        }
        Library::open(&root)?.save_recording(SAMPLE, &Clip { rate, samples })
    })
    .await
    .map_err(|e| e.to_string())?
}
