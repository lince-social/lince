//! Read-only module discovery shared by Karma and the Assembly. The wired
//! path only reads the kernel's device descriptions. The network path reads
//! sightings which already passed the local receiver's authorization.
use engine::{
    Engine,
    ailuros::modules::{Device, Inventory, Link},
};
use std::{collections::BTreeSet, fs, path::Path};

fn label(path: &Path) -> Option<String> {
    let value = fs::read_to_string(path).ok()?;
    let value = value.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    (engine::ailuros::modules::identifier(value)
        && !matches!(value, "unknown" | "none" | "0" | "Default" | "None"))
    .then(|| value.to_owned())
}
fn driver(dir: &Path) -> Option<String> {
    Some(
        fs::read_link(dir.join("driver"))
            .ok()?
            .file_name()?
            .to_str()?
            .to_owned(),
    )
}
fn loaded(dir: &Path) -> BTreeSet<String> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            engine::ailuros::modules::identifier(&name).then_some(name)
        })
        .collect()
}
fn local(sys: &Path) -> Device {
    let identity = [
        "firmware/devicetree/base/serial-number",
        "class/dmi/id/product_serial",
        "class/dmi/id/board_serial",
    ]
    .iter()
    .find_map(|path| label(&sys.join(path)));
    Device {
        identity,
        port: "host".into(),
        link: Link::BuiltIn,
        capabilities: [
            "host".into(),
            "compute".into(),
            std::env::consts::ARCH.into(),
        ]
        .into(),
        drivers: loaded(&sys.join("module")),
        kbps: None,
        running: Default::default(),
    }
}
fn usb(bus: &Path) -> std::io::Result<Vec<Device>> {
    let mut devices = vec![];
    for entry in fs::read_dir(bus)? {
        let entry = entry?;
        let dir = entry.path();
        let name = entry.file_name();
        let Some(port) = name.to_str() else { continue };
        // One row per physical peripheral, not a row for each USB interface.
        if !port.contains('-') || port.contains(':') || !dir.join("idVendor").is_file() {
            continue;
        }
        let mut drivers = BTreeSet::new();
        let mut functions: BTreeSet<String> = ["usb".into()].into();
        for interface in fs::read_dir(&dir)? {
            let item = interface?;
            if !item
                .file_name()
                .to_string_lossy()
                .starts_with(&format!("{port}:"))
            {
                continue;
            }
            let path = item.path();
            if let Some(driver) = driver(&path) {
                drivers.insert(driver);
            }
            for function in match label(&path.join("bInterfaceClass")).as_deref() {
                Some("0e" | "0E") => &["sensor", "frames"][..],
                Some("08") => &["storage"][..],
                Some("01") => &["audio"][..],
                Some("0a" | "0A" | "02") => &["uart"][..],
                _ => &[],
            } {
                functions.insert((*function).into());
            }
        }
        if drivers
            .iter()
            .any(|d| matches!(d.as_str(), "cp210x" | "ftdi_sio" | "ch341" | "cdc_acm"))
        {
            functions.insert("uart".into());
        }
        if dir.join("bDeviceClass").is_file()
            && label(&dir.join("bDeviceClass")).as_deref() == Some("09")
        {
            continue;
        }
        let kbps = label(&dir.join("speed"))
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.)
            .map(|v| (v * 1000.) as u64);
        devices.push(Device {
            identity: label(&dir.join("serial")),
            port: format!("usb:{port}"),
            link: Link::Wired,
            capabilities: functions,
            drivers,
            kbps,
            running: Default::default(),
        });
    }
    devices.sort_by(|a, b| a.port.cmp(&b.port));
    Ok(devices)
}
pub fn wired() -> Inventory {
    let sys = Path::new("/sys");
    let mut inventory = Inventory::default();
    inventory.devices.push(local(sys));
    match usb(&sys.join("bus/usb/devices")) {
        Ok(devices) => inventory.devices.extend(devices),
        Err(e) => inventory
            .unavailable
            .push(format!("USB inventory unavailable · {e}")),
    }
    inventory
}
pub async fn discover(
    engine: &Engine,
    network: bool,
    workspace: bool,
) -> Result<Inventory, String> {
    let mut inventory = tokio::task::spawn_blocking(wired)
        .await
        .map_err(|e| e.to_string())?;
    if let Some(host) = inventory
        .devices
        .iter_mut()
        .find(|d| d.link == Link::BuiltIn)
    {
        host.running.insert("Cell".into());
        if engine.signal_streams.active_media_inputs()>0 {
            host.running.insert("Media processing".into());
        }
        if workspace {
            host.running.insert("Workspace".into());
        }
        match engine.karma_device_execution().await {
            Ok(run) if engine.karma_supervisor_installed() && run.executing && run.runtime_failure.is_none() => {
                host.running.insert("Karma".into());
            }
            Ok(run) => inventory.unavailable.push(
                run.reason
                    .unwrap_or_else(|| "Karma execution unavailable".into()),
            ),
            Err(e) => inventory
                .unavailable
                .push(format!("Karma status unavailable · {e}")),
        }
    }
    if network {
        match engine.authorized_modules().await {
            Ok(devices) => inventory.devices.extend(devices),
            Err(e) => inventory
                .unavailable
                .push(format!("Authorized network unavailable · {e}")),
        }
    }
    Ok(inventory)
}
impl crate::CellRuntime {
    pub async fn module_inventory(&self, include_network: bool) -> Result<Inventory, String> {
        discover(&self.engine, include_network, false).await
    }
}
