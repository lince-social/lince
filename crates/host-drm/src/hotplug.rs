use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::path::PathBuf;

pub trait HotplugSource {
    fn fd(&self) -> BorrowedFd<'_>;
    fn drain(&mut self) -> bool;
}

pub struct UdevHotplug {
    socket: udev::MonitorSocket,
    devnum: u64,
}

impl std::fmt::Debug for UdevHotplug {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UdevHotplug")
            .field("devnum", &self.devnum)
            .finish()
    }
}

pub fn makedev(major: u32, minor: u32) -> u64 {
    let (ma, mi) = (u64::from(major), u64::from(minor));
    ((ma & 0xffff_f000) << 32) | ((ma & 0xfff) << 8) | ((mi & 0xffff_ff00) << 12) | (mi & 0xff)
}

impl UdevHotplug {
    pub fn new(node: (u32, u32)) -> io::Result<UdevHotplug> {
        let socket = udev::MonitorBuilder::new()?
            .match_subsystem("drm")?
            .listen()?;
        Ok(UdevHotplug {
            socket,
            devnum: makedev(node.0, node.1),
        })
    }
}

impl HotplugSource for UdevHotplug {
    fn fd(&self) -> BorrowedFd<'_> {
        self.socket.as_fd()
    }

    fn drain(&mut self) -> bool {
        let mut ours = false;
        for event in self.socket.iter() {
            let dev = event.device();
            if dev.devnum() == Some(self.devnum) && event.event_type() == udev::EventType::Change {
                ours = true;
            }
        }
        ours
    }
}

pub fn primary_gpu(seat: &str) -> Option<PathBuf> {
    let mut e = udev::Enumerator::new().ok()?;
    e.match_subsystem("drm").ok()?;
    e.match_sysname("card[0-9]*").ok()?;
    let mut cards: Vec<(bool, bool, PathBuf)> = Vec::new();
    for dev in e.scan_devices().ok()? {
        let dev_seat = dev
            .property_value("ID_SEAT")
            .and_then(|s| s.to_str())
            .unwrap_or("seat0");
        if dev_seat != seat {
            continue;
        }
        let Some(node) = dev.devnode().map(|p| p.to_path_buf()) else {
            continue;
        };
        let boot_vga = dev
            .parent_with_subsystem("pci")
            .ok()
            .flatten()
            .and_then(|p| p.attribute_value("boot_vga").map(|v| v == "1"))
            .unwrap_or(false);
        let has_connectors = std::fs::read_dir(dev.syspath())
            .map(|d| {
                d.filter_map(Result::ok)
                    .any(|e| e.file_name().to_string_lossy().contains('-'))
            })
            .unwrap_or(false);
        cards.push((boot_vga, has_connectors, node));
    }
    cards.sort_by(|a, b| (!a.0, !a.1, &a.2).cmp(&(!b.0, !b.1, &b.2)));
    cards.into_iter().next().map(|c| c.2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_numbers_match_glibc() {
        assert_eq!(makedev(226, 1), (226 << 8) | 1);
        assert_eq!(makedev(226, 128), (226 << 8) | 128);
        assert_eq!(makedev(1, 0x1234), 0x0120_0134);
    }
}
