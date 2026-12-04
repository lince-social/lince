//! The GPU's clock floor, read only (`05u` #41, H-26). In park mode a unit bound to the session
//! (the park module's `programs.lince-park.gpu.efficientFloor`, or the owner's own) raises the
//! GPU's lowest clock to its efficient one while the session runs and puts it back after. The host
//! never writes it; it reports, for the run record, whether the floor is in effect on the card
//! it drives: the lowest clock against the GPU's efficient one.
//!
//! - i915: `gt_min_freq_mhz` against `gt_RP1_freq_mhz` (and `gt_max_freq_mhz`), on the card;
//! - xe: `device/tile0/gt0/freq0/min_freq` against `rpe_freq` (and `max_freq`): the first GT,
//!   which renders.

use std::path::{Path, PathBuf};

/// The floor of one card, as read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Floor {
    /// The card's name in sysfs (`card1`).
    pub card: String,
    /// The kernel driver of its device (`i915`, `xe`, …).
    pub driver: String,
    /// The lowest clock the driver may pick, MHz.
    pub min_mhz: Option<u32>,
    /// The GPU's efficient clock (RP1 on i915, RPe on xe), MHz.
    pub efficient_mhz: Option<u32>,
    pub max_mhz: Option<u32>,
    /// This user may write the lowest clock (the session's permission, from the udev rule).
    pub writable: bool,
}

impl Floor {
    /// The lowest clock is at least the efficient one.
    pub fn active(&self) -> bool {
        matches!((self.min_mhz, self.efficient_mhz), (Some(min), Some(eff)) if eff > 0 && min >= eff)
    }

    /// The run record's view.
    pub fn record(&self) -> serde_json::Value {
        serde_json::json!({ "card": self.card, "driver": self.driver, "min_mhz": self.min_mhz, "efficient_mhz": self.efficient_mhz, "max_mhz": self.max_mhz, "writable": self.writable, "active": self.active() })
    }
}

/// The card directory of device node `(major, minor)` under the sysfs root `sys` (`/sys`).
pub fn card_dir(sys: &Path, node: (u32, u32)) -> Option<PathBuf> {
    std::fs::canonicalize(sys.join(format!("dev/char/{}:{}", node.0, node.1))).ok()
}

/// The floor of the card at `card` (a `/sys/class/drm/cardN` directory); `None` when it is no
/// card with a device.
pub fn read_card(card: &Path) -> Option<Floor> {
    let driver = std::fs::read_link(card.join("device/driver"))
        .ok()?
        .file_name()?
        .to_string_lossy()
        .into_owned();
    let name = card.file_name()?.to_string_lossy().into_owned();
    let files = match driver.as_str() {
        "i915" => Some([
            card.join("gt_min_freq_mhz"),
            card.join("gt_RP1_freq_mhz"),
            card.join("gt_max_freq_mhz"),
        ]),
        "xe" => {
            let gt = card.join("device/tile0/gt0/freq0");
            Some([
                gt.join("min_freq"),
                gt.join("rpe_freq"),
                gt.join("max_freq"),
            ])
        }
        _ => None,
    };
    let Some([min, efficient, max]) = files else {
        return Some(Floor {
            card: name,
            driver,
            ..Floor::default()
        });
    };
    let mhz = |p: &Path| {
        std::fs::read_to_string(p)
            .ok()
            .and_then(|s| s.trim().parse().ok())
    };
    Some(Floor {
        card: name,
        driver,
        min_mhz: mhz(&min),
        efficient_mhz: mhz(&efficient),
        max_mhz: mhz(&max),
        writable: rustix::fs::access(&min, rustix::fs::Access::WRITE_OK).is_ok(),
    })
}

/// The floor of the card behind device node `node`, under the sysfs root `sys`.
pub fn read(sys: &Path, node: (u32, u32)) -> Option<Floor> {
    read_card(&card_dir(sys, node)?)
}

/// A sysfs tree as the kernel lays it out: `dev/char/226:1` → the card under its PCI device,
/// the card's `device` → the PCI device, whose `driver` → the driver.
#[cfg(test)]
pub(crate) fn fake_sysfs(driver: &str, files: &[(&str, &str)]) -> (PathBuf, PathBuf) {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("lince-floor-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let pci = root.join("devices/pci0000:00/0000:00:02.0");
    let card = pci.join("drm/card1");
    std::fs::create_dir_all(&card).expect("card");
    std::fs::create_dir_all(root.join("bus/pci/drivers").join(driver)).expect("driver");
    std::fs::create_dir_all(root.join("dev/char")).expect("dev/char");
    std::os::unix::fs::symlink(
        root.join("bus/pci/drivers").join(driver),
        pci.join("driver"),
    )
    .expect("driver link");
    std::os::unix::fs::symlink(&pci, card.join("device")).expect("device link");
    std::os::unix::fs::symlink(&card, root.join("dev/char/226:1")).expect("node link");
    for (path, text) in files {
        let f = card.join(path);
        std::fs::create_dir_all(f.parent().expect("a parent")).expect("dirs");
        std::fs::write(&f, text).expect("file");
    }
    (root, card)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn i915s_floor_is_its_lowest_clock_against_rp1() {
        let (root, _) = fake_sysfs(
            "i915",
            &[
                ("gt_min_freq_mhz", "350\n"),
                ("gt_RP1_freq_mhz", "350\n"),
                ("gt_max_freq_mhz", "1300\n"),
            ],
        );
        let f = read(&root, (226, 1)).expect("a card");
        assert_eq!(
            (
                f.card.as_str(),
                f.driver.as_str(),
                f.min_mhz,
                f.efficient_mhz,
                f.max_mhz
            ),
            ("card1", "i915", Some(350), Some(350), Some(1300))
        );
        assert!(
            f.active() && f.writable,
            "raised to RP1; the test's own file is writable"
        );
        assert_eq!(f.record()["active"], true);
        std::fs::write(
            root.join("devices/pci0000:00/0000:00:02.0/drm/card1/gt_min_freq_mhz"),
            "100\n",
        )
        .expect("lowered");
        assert!(
            !read(&root, (226, 1)).expect("a card").active(),
            "at the lowest clock"
        );
        assert!(read(&root, (226, 2)).is_none(), "no such node");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn xes_floor_is_its_first_gts_min_freq_against_rpe() {
        let (root, card) = fake_sysfs(
            "xe",
            &[
                ("device/tile0/gt0/freq0/min_freq", "400"),
                ("device/tile0/gt0/freq0/rpe_freq", "400"),
                ("device/tile0/gt0/freq0/max_freq", "2000"),
            ],
        );
        let f = read_card(&card).expect("a card");
        assert_eq!(
            (f.driver.as_str(), f.min_mhz, f.efficient_mhz, f.max_mhz),
            ("xe", Some(400), Some(400), Some(2000))
        );
        assert!(f.active());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn other_drivers_and_missing_files_report_no_floor() {
        let (root, card) = fake_sysfs("amdgpu", &[]);
        let f = read_card(&card).expect("a card");
        assert_eq!(
            (f.driver.as_str(), f.min_mhz, f.active(), f.writable),
            ("amdgpu", None, false, false)
        );
        let _ = std::fs::remove_dir_all(&root);
        let (root, card) = fake_sysfs("i915", &[("gt_RP1_freq_mhz", "350")]);
        let f = read_card(&card).expect("a card");
        assert_eq!(
            (f.min_mhz, f.efficient_mhz, f.active(), f.writable),
            (None, Some(350), false, false),
            "no lowest clock to read"
        );
        assert!(read_card(&root).is_none(), "not a card: no device");
        let _ = std::fs::remove_dir_all(&root);
    }
}
