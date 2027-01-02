use lince_stage::gpu::{DeviceConfig, Gpu};
use lince_stage::host::Host;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{Stage, StageConfig, StageLinks, StageStatus};
use lince_stage::sync::{ThreadStats, mailbox};
use std::io;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

fn draw(gpu: Gpu, host: impl Host) -> io::Result<()> {
    println!("{} (Vulkan {})", gpu.info().name, gpu.info().api_version);
    let (ends, _content, _dynamics) = lince_wire::channels()?;
    let (requests, _requests_rx) = mailbox(64, None);
    let (_done, done_rx) = mailbox(64, Some(ends.wake.clone()));
    let (mut ctl, ctl_rx) = mailbox(32, Some(ends.wake.clone()));
    let links = StageLinks::new(ends, requests, done_rx, ctl_rx);
    let status = Arc::new(StageStatus::default());
    let (mut stage, _grants) = Stage::new(
        gpu,
        host,
        links,
        StageConfig::default(),
        ThreadStats::new(),
        status.clone(),
    )
    .map_err(io::Error::other)?;
    let ws = stage.add_workspace();
    stage.add_view(0, ws);
    stage
        .add_item(
            ws,
            Pose::flat(0., 0.),
            [160., 80., 0.],
            0xff42b883,
            Authority::Authored,
        )
        .ok_or_else(|| io::Error::other("could not place the test item"))?;
    thread::scope(|scope| {
        let status = &status;
        scope.spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(15);
            while status.shown[0].load(Ordering::Relaxed) == 0
                && !status.fatal.load(Ordering::Relaxed)
                && Instant::now() < deadline
            {
                thread::sleep(Duration::from_millis(10));
            }
            ctl.send(StageCtl::Stop);
        });
        stage.run();
    });
    if status.fatal.load(Ordering::Relaxed) || status.shown[0].load(Ordering::Relaxed) == 0 {
        return Err(io::Error::other("Stage did not present a frame"));
    }
    println!("Stage presented a frame");
    Ok(())
}

fn device(wsi: bool) -> io::Result<Gpu> {
    Gpu::new(DeviceConfig {
        wsi,
        validation: false,
        world_msaa: None,
    })
    .map_err(io::Error::other)
}

#[cfg(target_os = "linux")]
fn main() -> io::Result<()> {
    use lince_stage::host::headless::{HeadlessHost, HeadlessOutput};
    use lince_stage::host::nested::{NestedHost, NestedOptions};
    if std::env::args_os().any(|a| a == "--headless") {
        let gpu = device(false)?;
        let host =
            HeadlessHost::new(&gpu, &[HeadlessOutput::reference_e()]).map_err(io::Error::other)?;
        return draw(gpu, host);
    }
    let gpu = device(true)?;
    let host = NestedHost::new(
        &gpu,
        NestedOptions {
            size: (640, 360),
            ..Default::default()
        },
    )
    .map_err(io::Error::other)?;
    draw(gpu, host)
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn main() -> io::Result<()> {
    use lince_stage::host::native::{self, NativeHost};
    native::run((640, 360), false, |connection| {
        if std::env::args_os().any(|a| a == "--window-only") {
            return Ok(());
        }
        let gpu = device(true)?;
        let host = NativeHost::new(&gpu, connection).map_err(io::Error::other)?;
        draw(gpu, host)
    })
}
