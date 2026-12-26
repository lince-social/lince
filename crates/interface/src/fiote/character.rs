#[cfg(unix)]
use std::fs::File;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
mod model;
mod raster;
mod render;
use lince_content::{
    image::{ImageFit, ImageKey},
    jobs::Poster,
    reactive::RtExt,
    rows::NodeIdx,
    style::{LayoutStyle, Sizing, Visual},
    world::World,
};
use lince_fiote_castle::character::{Character, Palette, Portrait, Preferences};
use lince_wire::Wake;
use serde::de::DeserializeOwned;
use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, mpsc},
};

const PNG: &[u8] = include_bytes!("../../../../institute/assets/characters/fiote/fiote-seated.png");

enum Job {
    Save(Preferences, Option<Palette>),
    Stream(Palette, bool, lince_wire::media::StreamWriter),
    End,
}

struct Host {
    tx: mpsc::Sender<Job>,
    wake: Arc<Wake>,
    default: ImageKey,
    working: bool,
}
impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Fiote portraits")
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.tx.send(Job::End);
        self.wake.notify();
    }
}

pub fn install(w: &mut World, data: &Path) {
    let (tx, rx) = mpsc::channel();
    let wake = Wake::parked();
    let poster = w.poster();
    let base = data.to_owned();
    let worker_wake = wake.clone();
    let start = std::thread::Builder::new()
        .name("fiote-portrait".into())
        .spawn(move || run(base, poster, rx, worker_wake));
    let host = Rc::new(Host {
        tx,
        wake,
        default: w.image_from_bytes(Arc::from(PNG)),
        working: start.is_ok(),
    });
    w.set_ext(host.clone());
    Character::install(
        w,
        host,
        Preferences::default(),
        None,
        start.err().map(|e| e.to_string()),
    );
}
fn read<T: Default + DeserializeOwned>(path: &Path) -> io::Result<T> {
    #[cfg(windows)]
    let fd = {
        let parent = crate::private::root(
            path.parent()
                .ok_or_else(|| io::Error::other("Missing appearance folder"))?,
        )?;
        match crate::private::read(
            &parent,
            path.file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| io::Error::other("Invalid appearance filename"))?,
        ) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(T::default()),
            other => other?,
        }
    };
    #[cfg(unix)]
    let fd = match rustix::fs::open(
        path,
        rustix::fs::OFlags::RDONLY
            | rustix::fs::OFlags::NOFOLLOW
            | rustix::fs::OFlags::CLOEXEC
            | rustix::fs::OFlags::NONBLOCK,
        rustix::fs::Mode::empty(),
    ) {
        Ok(fd) => File::from(fd),
        Err(rustix::io::Errno::NOENT) => return Ok(T::default()),
        Err(e) => return Err(e.into()),
    };
    if !fd.metadata()?.is_file() {
        return Err(io::Error::other(
            "Appearance settings must be an ordinary file",
        ));
    }
    let mut bytes = Vec::new();
    fd.take(4097).read_to_end(&mut bytes)?;
    if bytes.len() > 4096 {
        return Err(io::Error::other("Appearance settings exceed 4 KiB"));
    }
    Ok(serde_json::from_slice(&bytes)?)
}
fn save(path: &Path, value: &impl serde::Serialize) -> io::Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", lince_scene::Pid::generate()));
    let mut options = std::fs::OpenOptions::new();
    #[cfg(unix)]
    options.mode(0o600);
    let mut fd = options.create_new(true).write(true).open(&tmp)?;
    let res = (|| {
        serde_json::to_writer_pretty(&mut fd, value)?;
        fd.write_all(b"\n")?;
        fd.sync_all()?;
        std::fs::rename(&tmp, path)?;
        #[cfg(unix)]
        {
            File::open(
                path.parent()
                    .ok_or_else(|| io::Error::other("Missing settings directory"))?,
            )?
            .sync_all()
        }
        #[cfg(windows)]
        {
            Ok(())
        }
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    res
}
fn pixmap(palette: Palette, edge: u32) -> Result<resvg::tiny_skia::Pixmap, String> {
    let tree = resvg::usvg::Tree::from_str(&palette.svg(), &Default::default())
        .map_err(|e| e.to_string())?;
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(edge, edge).ok_or("Invalid Fiote portrait size")?;
    let transform = resvg::tiny_skia::Transform::from_scale(
        edge as f32 / tree.size().width(),
        edge as f32 / tree.size().height(),
    );
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Ok(pixmap)
}
fn still(palette: Palette, edge: u32) -> Option<Vec<u8>> {
    if let Ok(image) = pixmap(palette, edge) {
        return Some(image.take());
    }
    let mut image = image::load_from_memory(PNG)
        .ok()?
        .resize_exact(edge, edge, image::imageops::FilterType::Triangle)
        .into_rgba8();
    for p in image.pixels_mut() {
        let a = u16::from(p[3]);
        for c in &mut p.0[..3] {
            *c = ((u16::from(*c) * a + 127) / 255) as u8;
        }
    }
    Some(image.into_raw())
}
fn run(base: PathBuf, poster: Poster, rx: mpsc::Receiver<Job>, wake: Arc<Wake>) {
    let path = base.join("fiote-appearance.json");
    let colors = base.join("fiote-colors.json");
    let prefs = read::<Preferences>(&path);
    let palette = read::<Option<Palette>>(&colors);
    poster.post(move |w| {
        if let Some(c) = w.ext::<Character>() {
            match (prefs, palette) {
                (Ok(p), Ok(colors)) => {
                    w.set(c.preferences, p);
                    w.set(c.palette, colors);
                }
                (Err(e), _) | (_, Err(e)) => {
                    w.set(c.status, format!("Could not load appearance: {e}").into())
                }
            }
        }
    });
    let mut scenes = render::Scenes::default();
    loop {
        wake.arm();
        while let Ok(job) = rx.try_recv() {
            match job {
                Job::End => return,
                Job::Save(p, colorset) => {
                    let result = save(&path, &p).and_then(|_| save(&colors, &colorset));
                    poster.post(move|w|if let Some(c)=w.ext::<Character>(){
                w.set(c.status,result.map(|_|Arc::<str>::from("Fiote appearance saved")).unwrap_or_else(|e|format!("Appearance changed for this session. Saving failed: {e}").into()));
            });
                }
                Job::Stream(p, animate, writer) => scenes.add(p, animate, writer),
            }
        }
        let delay = scenes.draw(&poster);
        if let Some(delay) = delay {
            std::thread::park_timeout(delay);
        } else {
            std::thread::park();
        }
        wake.disarm();
    }
}
impl Portrait for Host {
    fn draw(&self, w: &mut World, parent: NodeIdx, palette: Palette, animated: bool) -> NodeIdx {
        let size = LayoutStyle::default()
            .w(Sizing::Fixed(56.))
            .h(Sizing::Fixed(56.));
        let scale = w
            .building
            .and_then(|i| w.items.get(&i))
            .map_or(1., |i| i.scale);
        let edge = ((56. * scale).ceil() as u32)
            .clamp(64, 512)
            .next_power_of_two();
        if !self.working {
            return w.image(parent, size, Visual::NONE, self.default, ImageFit::Contain);
        }
        let tx = self.tx.clone();
        let wake = self.wake.clone();
        let source = lince_content::media::MediaSource::new([edge, edge], move || {
            let clock = Arc::new(lince_wire::media::MediaClock::new());
            let (writer, source) = lince_wire::media::stream(clock, wake.clone());
            tx.send(Job::Stream(palette, animated, writer)).ok()?;
            wake.notify();
            Some(source)
        })
        .transparent();
        w.media(parent, size, Visual::NONE, &source, ImageFit::Contain)
    }

    fn save_color(&self, w: &mut World, item: lince_wire::ItemId, palette: Option<Palette>) {
        let Some(adder) = w
            .ext::<crate::store::Placing>()
            .and_then(|p| p.adder.clone())
        else {
            return;
        };
        let value = palette
            .and_then(|p| serde_json::to_string(&p).ok())
            .map(|s| lince_scene::Value::Text(s.into()));
        let save = adder.clone();
        adder.pids(
            vec![item],
            Box::new(move |ids| {
                if let Some(Some(pid)) = ids.first() {
                    save.save(vec![lince_scene::SceneOp::Setting {
                        pid: *pid,
                        key: "fiote.colors".into(),
                        value,
                    }]);
                }
            }),
        );
    }

    fn save(&self, w: &mut World, p: Preferences, palette: Option<Palette>) {
        if self.tx.send(Job::Save(p, palette)).is_err()
            && let Some(c) = w.ext::<Character>()
        {
            w.set(c.status, "Appearance worker stopped".into());
        }
        self.wake.notify();
    }
}
