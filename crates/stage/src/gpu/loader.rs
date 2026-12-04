//! Which Vulkan drivers the Stage loads (render's DR-67): only the GPU's, handed to the loader
//! through its direct driver loading (`VK_LUNARG_direct_driver_loading`), instead of every driver
//! installed.
//!
//! The Vulkan loader reads every driver manifest it finds and loads each driver's library to ask
//! it for devices. On the reference machine inside the development shell that is 26 libraries (the
//! system's Mesa and the shell's, 13 each, lavapipe and LLVM among them): about 40 MiB of the
//! proof's 114 MiB resident and 25–150 ms of start-up, for drivers of hardware that is not there.
//!
//! **The choice.** The GPU in use is a DRM render node (the KMS host names its node; otherwise
//! every render node, the boot display's first). Its kernel driver (`device/driver` in sysfs: i915
//! or xe, amdgpu, nouveau, …) names the Mesa driver that serves it ([`library_for`]). The Stage
//! reads the manifests where the loader documents it looks (`$XDG_CONFIG_HOME`, `$XDG_CONFIG_DIRS`,
//! `/etc`, `$XDG_DATA_HOME`, `$XDG_DATA_DIRS`, with the loader's defaults for unset variables),
//! takes the first manifest whose library is that driver, loads the library and gives its
//! `vk_icdGetInstanceProcAddr` to the loader in exclusive mode. Layers still load (validation).
//!
//! **Never without a GPU.** The plain loader path stays, and is taken: when the environment names
//! drivers itself (`VK_DRIVER_FILES`, `VK_ICD_FILENAMES`, `VK_ADD_DRIVER_FILES`,
//! `VK_LOADER_DRIVERS_SELECT`, `VK_LOADER_DRIVERS_DISABLE`: lavapipe runs);
//! with `LINCE_STAGE_VULKAN_DRIVER=loader`; when no manifest matches (a loader whose built-in
//! directory holds the system's drivers, as NixOS's does outside a development shell, and an
//! environment that names none of them); and when the chosen driver gives no suitable device or
//! fails to create one ([`super::Gpu::new_on_node`] then starts again with every driver).
//! `LINCE_STAGE_VULKAN_DRIVER=<manifest or library>` loads that driver alone.

use ash::vk;
use std::path::{Path, PathBuf};

/// Environment variables with which the user picks the loader's drivers: any of them set, the
/// loader's own choice stands.
const LOADER_DRIVER_VARIABLES: [&str; 5] = [
    "VK_DRIVER_FILES",
    "VK_ICD_FILENAMES",
    "VK_ADD_DRIVER_FILES",
    "VK_LOADER_DRIVERS_SELECT",
    "VK_LOADER_DRIVERS_DISABLE",
];

/// The Mesa driver library that serves a kernel DRM driver, by the file name of the library its
/// manifest names. `None`: a driver the Stage does not know (the loader then chooses).
pub(crate) fn library_for(kernel_driver: &str) -> Option<&'static str> {
    Some(match kernel_driver {
        "i915" | "xe" => "libvulkan_intel.so",
        "amdgpu" | "radeon" => "libvulkan_radeon.so",
        "nouveau" => "libvulkan_nouveau.so",
        "msm" => "libvulkan_freedreno.so",
        "v3d" | "vc4" => "libvulkan_broadcom.so",
        "panfrost" | "panthor" => "libvulkan_panfrost.so",
        "asahi" => "libvulkan_asahi.so",
        "virtio_gpu" => "libvulkan_virtio.so",
        "powervr" => "libvulkan_powervr_mesa.so",
        "nvidia" | "nvidia-drm" => "libGLX_nvidia.so.0",
        _ => return None,
    })
}

/// Drivers loaded by the Stage itself, kept loaded as long as the instance that uses them.
pub(crate) struct DirectDrivers {
    pub libraries: Vec<libloading::Library>,
    pub entries: Vec<vk::PFN_vkGetInstanceProcAddr>,
    /// The libraries' paths, for the device's description.
    pub paths: Vec<PathBuf>,
}

impl std::fmt::Debug for DirectDrivers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectDrivers")
            .field("paths", &self.paths)
            .finish_non_exhaustive()
    }
}

/// Why the plain loader path is taken, or the drivers to load directly.
pub(crate) enum Choice {
    Loader(String),
    Direct(DirectDrivers),
}

/// Decides how the instance gets its drivers. `drm_node`: the (major, minor) of the node a KMS host
/// drives, else every render node counts. `loader_has_extension`: the loader offers direct driver
/// loading.
pub(crate) fn choose(drm_node: Option<(i64, i64)>, loader_has_extension: bool) -> Choice {
    let forced = std::env::var_os("LINCE_STAGE_VULKAN_DRIVER").filter(|v| !v.is_empty());
    if forced.as_deref().is_some_and(|v| v == "loader") {
        return Choice::Loader("LINCE_STAGE_VULKAN_DRIVER=loader".into());
    }
    if let Some(var) = LOADER_DRIVER_VARIABLES
        .iter()
        .find(|v| std::env::var_os(v).is_some_and(|x| !x.is_empty()))
    {
        return Choice::Loader(format!("{var} is set"));
    }
    if !loader_has_extension {
        return Choice::Loader("the loader has no direct driver loading".into());
    }
    let libraries: Vec<PathBuf> = match forced {
        Some(path) => {
            let path = PathBuf::from(path);
            if path.extension().is_some_and(|e| e == "json") {
                manifest_library(&path).into_iter().collect()
            } else {
                vec![path]
            }
        }
        None => {
            let drivers = kernel_drivers(drm_node);
            let wanted: Vec<&'static str> = drivers.iter().filter_map(|d| library_for(d)).collect();
            if wanted.is_empty() {
                return Choice::Loader(format!(
                    "no known Vulkan driver for the kernel's {drivers:?}"
                ));
            }
            let manifests = manifests_in(&search_dirs());
            let mut found = Vec::new();
            for want in wanted {
                for m in &manifests {
                    if let Some(lib) = manifest_library(m)
                        && lib.file_name().is_some_and(|n| n == want)
                    {
                        found.push(lib);
                    }
                }
            }
            found
        }
    };
    if libraries.is_empty() {
        return Choice::Loader(
            "no manifest of the GPU's driver where the loader documents it looks".into(),
        );
    }
    let mut direct = DirectDrivers {
        libraries: Vec::new(),
        entries: Vec::new(),
        paths: Vec::new(),
    };
    for path in libraries {
        if direct
            .paths
            .iter()
            .any(|p| p.file_name() == path.file_name())
        {
            continue;
        }
        // SAFETY: loading a Vulkan driver runs its initialisers, as the loader itself would when
        // it loads the same library from the same manifest.
        let Ok(lib) = (unsafe { libloading::Library::new(&path) }) else {
            continue;
        };
        // SAFETY: `vk_icdGetInstanceProcAddr` is the entry point every driver of loader interface
        // 7 and later exports, with this signature; the library stays loaded while it is used.
        let entry =
            unsafe { lib.get::<vk::PFN_vkGetInstanceProcAddr>(b"vk_icdGetInstanceProcAddr\0") }
                .ok()
                .map(|s| *s);
        if let Some(entry) = entry {
            direct.entries.push(entry);
            direct.libraries.push(lib);
            direct.paths.push(path);
        }
    }
    if direct.entries.is_empty() {
        Choice::Loader("the GPU's driver library did not load".into())
    } else {
        Choice::Direct(direct)
    }
}

/// The kernel drivers of the render nodes in use: the KMS host's node, else every render node,
/// the boot display's first, then by node number.
fn kernel_drivers(drm_node: Option<(i64, i64)>) -> Vec<String> {
    let driver_of = |dev: &Path| {
        std::fs::read_link(dev.join("driver"))
            .ok()
            .and_then(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_owned))
    };
    if let Some((major, minor)) = drm_node {
        return driver_of(Path::new(&format!("/sys/dev/char/{major}:{minor}/device")))
            .into_iter()
            .collect();
    }
    let Ok(dir) = std::fs::read_dir("/sys/class/drm") else {
        return Vec::new();
    };
    let mut nodes: Vec<(bool, u32, String)> = dir
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_owned();
            let n: u32 = name.strip_prefix("renderD")?.parse().ok()?;
            let dev = e.path().join("device");
            let boot = std::fs::read_to_string(dev.join("boot_vga")).is_ok_and(|v| v.trim() == "1");
            Some((!boot, n, driver_of(&dev)?))
        })
        .collect();
    nodes.sort();
    let mut out: Vec<String> = Vec::new();
    for (_, _, d) in nodes {
        if !out.contains(&d) {
            out.push(d);
        }
    }
    out
}

/// The directories the loader documents for driver manifests on Linux, in its order: each
/// variable's directories, or the loader's default when it is unset.
pub(crate) fn search_dirs() -> Vec<PathBuf> {
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let home = var("HOME").map(PathBuf::from);
    let list = |k: &str, default: &str| {
        var(k)
            .unwrap_or_else(|| default.to_owned())
            .split(':')
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .collect::<Vec<_>>()
    };
    let mut bases: Vec<PathBuf> = Vec::new();
    bases.extend(
        var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(".config"))),
    );
    bases.extend(list("XDG_CONFIG_DIRS", "/etc/xdg"));
    bases.push(PathBuf::from("/etc"));
    bases.extend(
        var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(".local/share"))),
    );
    bases.extend(list("XDG_DATA_DIRS", "/usr/local/share:/usr/share"));
    bases
        .into_iter()
        .map(|b| b.join("vulkan").join("icd.d"))
        .collect()
}

/// The manifests of `dirs`, in order, each directory's sorted by name.
fn manifests_in(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else {
            continue;
        };
        let mut here: Vec<PathBuf> = rd
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        here.sort();
        out.extend(here);
    }
    out
}

/// The library a driver manifest names: `ICD.library_path`, relative to the manifest when it is a
/// relative path, as the loader reads it.
pub(crate) fn manifest_library(manifest: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(manifest).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let lib = v.get("ICD")?.get("library_path")?.as_str()?;
    let p = PathBuf::from(lib);
    Some(if p.is_relative() && lib.contains('/') {
        manifest.parent().map_or(p.clone(), |d| d.join(&p))
    } else {
        p
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_kernel_drivers_and_reads_manifests() {
        assert_eq!(library_for("i915"), Some("libvulkan_intel.so"));
        assert_eq!(library_for("xe"), Some("libvulkan_intel.so"));
        assert_eq!(library_for("amdgpu"), Some("libvulkan_radeon.so"));
        assert_eq!(library_for("vgem"), None);
        let dir = std::env::temp_dir().join(format!("lince-loader-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let abs = dir.join("intel_icd.x86_64.json");
        std::fs::write(&abs, r#"{"file_format_version":"1.0.1","ICD":{"library_path":"/opt/mesa/lib/libvulkan_intel.so","api_version":"1.4.348"}}"#).expect("write");
        let rel = dir.join("radeon_icd.x86_64.json");
        std::fs::write(&rel, r#"{"file_format_version":"1.0.1","ICD":{"library_path":"../lib/libvulkan_radeon.so"}}"#).expect("write");
        let bare = dir.join("nvidia_icd.json");
        std::fs::write(
            &bare,
            r#"{"file_format_version":"1.0.0","ICD":{"library_path":"libGLX_nvidia.so.0"}}"#,
        )
        .expect("write");
        std::fs::write(dir.join("broken.json"), "{").expect("write");
        assert_eq!(
            manifest_library(&abs),
            Some(PathBuf::from("/opt/mesa/lib/libvulkan_intel.so"))
        );
        assert_eq!(
            manifest_library(&rel),
            Some(dir.join("../lib/libvulkan_radeon.so"))
        );
        assert_eq!(
            manifest_library(&bare),
            Some(PathBuf::from("libGLX_nvidia.so.0")),
            "a bare name is found by the dynamic loader"
        );
        assert_eq!(manifest_library(&dir.join("broken.json")), None);
        let all = manifests_in(std::slice::from_ref(&dir));
        assert_eq!(all.len(), 4);
        assert!(
            all.windows(2).all(|w| w[0] <= w[1]),
            "sorted within a directory"
        );
        let _ = std::fs::remove_dir_all(&dir);
        let dirs = search_dirs();
        assert!(dirs.iter().all(|d| d.ends_with("vulkan/icd.d")));
        assert!(dirs.iter().any(|d| d == Path::new("/etc/vulkan/icd.d")));
    }
}
