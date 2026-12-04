//! Publish the offline overview before fetching detail. A source revision wakes the
//! visible map even when its settings were changed in another placement.
use super::{Cancel, Maps, Outcome, Progress, Reply, RunCtx};
use futures::{StreamExt, stream};
use lince_map::{
    Camera, TileStore,
    raster::{Frame, Palette},
};
use lince_spaces::map::castle::{Answer, Picture, Task};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

fn palette(colours: [u32; 3]) -> Palette {
    fn straight(value: u32) -> [u8; 4] {
        let [r, g, b, a] = value.to_le_bytes();
        if a == 0 {
            return [0; 4];
        }
        let full = |x: u8| ((u16::from(x) * 255 + u16::from(a) / 2) / u16::from(a)).min(255) as u8;
        [full(r), full(g), full(b), a]
    }
    let [land, ink, accent] = colours.map(straight);
    fn linear(c: u8) -> f64 {
        let c = f64::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    fn encoded(l: f64) -> u8 {
        let c = if l <= 0.003_130_8 {
            l * 12.92
        } else {
            1.055 * l.powf(1.0 / 2.4) - 0.055
        };
        (c.clamp(0.0, 1.0) * 255.0).round() as u8
    }
    let mix = |b: [u8; 4], t: u16| {
        let t = f64::from(t) / 100.0;
        std::array::from_fn(|i| {
            if i == 3 {
                255
            } else {
                encoded(linear(land[i]) * (1.0 - t) + linear(b[i]) * t)
            }
        })
    };
    Palette {
        land,
        ink,
        water: mix(accent, 35),
        roads: mix(ink, 70),
        nature: mix(accent, 15),
    }
}

fn send(frame: &Frame, note: String, since: Instant, ctx: &RunCtx) -> Result<(), String> {
    let png = frame.png()?.into();
    let labels = frame
        .labels
        .iter()
        .map(|l| (l.name.clone(), l.at))
        .collect();
    let elapsed_us = since.elapsed().as_micros().min(u128::from(u64::MAX)) as u64;
    let (tasks, rgba_bytes) = frame.statistics();
    let partial = Some(Reply::new(Answer::Picture(Arc::new(Picture {
        png,
        labels,
        note,
        elapsed_us,
        tasks,
        rgba_bytes,
    }))));
    ctx.progress(Progress {
        partial,
        ..Default::default()
    });
    Ok(())
}

impl Maps {
    async fn render<F, T>(&self, f: F) -> Result<T, Arc<str>>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, String> + Send + 'static,
    {
        let turn = self
            .renderers
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| "Map renderer closed")?;
        tokio::task::spawn_blocking(move || {
            let _turn = turn;
            f()
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(Into::into)
    }
    pub(super) async fn store(&self) -> Result<Arc<TileStore>, Arc<str>> {
        self.loaded()
            .await?
            .as_ref()
            .map(|s| s.store.clone())
            .ok_or_else(|| "Map storage unavailable".into())
    }
    async fn paint(
        &self,
        camera: Camera,
        size: [u32; 2],
        colours: [u32; 3],
        route: Arc<Vec<lince_map::Coordinate>>,
        store: Arc<TileStore>,
        ctx: RunCtx,
    ) -> Result<(), Arc<str>> {
        let tiles: Vec<_> = camera
            .visible_tiles(size.map(f64::from), store.settings().max_zoom)
            .into_iter()
            .filter(|t| t.z >= 3)
            .collect();
        let since = Instant::now();
        let initial = lince_map::source::progress_caption(&store.progress(&tiles), 0);
        let output = ctx.clone();
        let mut frame = self
            .render(move || {
                let mut frame = Frame::new(camera, size, palette(colours))?;
                frame.route(&route);
                send(&frame, initial, since, &output)?;
                Ok(frame)
            })
            .await?;
        let mut loading = stream::iter(tiles.iter().copied())
            .map(|t| {
                let store = store.clone();
                async move { (t, store.load(t).await) }
            })
            .buffer_unordered(4);
        let mut last = Instant::now();
        let mut count = 0;
        let mut error = None;
        while let Some((tile, data)) = loading.next().await {
            count += 1;
            let publish = count == tiles.len() || last.elapsed() >= Duration::from_millis(160);
            let progress = store.progress(&tiles);
            let ctx = ctx.clone();
            (frame, error) = self
                .render(move || {
                    let mut error = error;
                    match data.and_then(|bytes| frame.tile(tile, bytes)) {
                        Ok(()) => (),
                        Err(e) => {
                            error.get_or_insert(e);
                        }
                    }
                    if publish {
                        let note = error.clone().unwrap_or_else(|| {
                            lince_map::source::progress_caption(&progress, count)
                        });
                        send(&frame, note, since, &ctx)?;
                    }
                    Ok((frame, error))
                })
                .await?;
            if publish {
                last = Instant::now();
            }
        }
        Ok(())
    }
    pub(super) async fn view(
        &self,
        engine: Arc<engine::Engine>,
        task: Task,
        device: bool,
        ctx: RunCtx,
    ) -> Outcome {
        let answer = match task {
            Task::Feed(scope) => return super::feed::watch(engine, scope, ctx).await,
            Task::Paint {
                camera,
                size,
                colours,
                route,
            } => {
                if route.len() > 50_000 || !route.iter().all(|p| p.valid()) {
                    return Err("Invalid route overlay".into());
                }
                let route = Arc::new(route);
                if !camera.valid() || size.iter().any(|&v| v == 0 || v > 2048) {
                    return Err("Invalid map viewport".into());
                }
                let mut rev = self.revision.subscribe();
                tokio::time::sleep(Duration::from_millis(45)).await;
                loop {
                    let _ = *rev.borrow_and_update();
                    let store = self.store().await?;
                    tokio::select! {res=self.paint(camera,size,colours,route.clone(),store,ctx.clone())=>{
                        res?;rev.changed().await.map_err(|_|"Map closed")?;
                    },res=rev.changed()=>{res.map_err(|_|"Map closed")?;}}
                }
            }
            Task::Download { area, camera } => {
                if !area.valid() || !camera.valid() {
                    return Err("Invalid offline area".into());
                }
                let store = self.store().await?;
                let tiles: Vec<_> = area
                    .pyramid(camera.data_zoom(store.settings().max_zoom))?
                    .into_iter()
                    .filter(|t| t.z >= 3)
                    .collect();
                let cancel = Cancel(Default::default());
                let download = store.clone().download(tiles.clone(), cancel.0.clone());
                tokio::pin!(download);
                let mut tick = tokio::time::interval(Duration::from_millis(150));
                let mut i = 0;
                let result = loop {
                    tokio::select! {r=&mut download=>break r,_=tick.tick()=>{let p=store.progress(&tiles);ctx.progress(Progress{done:p.completed as u64,total:p.total as u64,note:Some(lince_map::source::progress_caption(&p,i).into()),partial:None});i+=1;}}
                };
                Answer::Note(lince_map::source::progress_caption(&result, i))
            }
            Task::SavePoint { record, point } => {
                if !point.valid() || !nucleus::valid_uid(&record, "r") {
                    return Err("Invalid Record location".into());
                }
                engine
                    .act(
                        engine::actions::Action::SetPlace {
                            target: record,
                            lat: point.latitude,
                            lon: point.longitude,
                            address: None,
                        },
                        None,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                Answer::Note("Record location saved".into())
            }
            Task::Locate => {
                if !device {
                    return Err("Device location is unavailable in a practice Cell".into());
                }
                let point = tokio::time::timeout(Duration::from_secs(120), super::locate::once())
                    .await
                    .map_err(|_| "Device location request timed out")??;
                Answer::Point(point)
            }
        };
        Ok(Some(Reply::new(answer)))
    }
}
