//! Namespace choices made by the launcher, before it starts the shim.
//!
//! ngspice uses libc's tmpfile(), which can open /tmp itself even when TMPDIR
//! names a private directory. KiCad also writes its instance lock there.
//! Give these tools the same disposable, non-executable
//! staging folder under that name. A failed mount must stop the launch
//! before the shim can ever receive a writable rule for /tmp.

use std::ffi::{CStr, CString};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::ptr;

use rustix::thread::{CpuSet, sched_getaffinity, sched_setaffinity};

use super::{ToolJob, ToolRequest};
use crate::limits::Limits;

pub(super) enum Plan {
    Offline,
    Network,
    PrivateTemp {
        staging: CString,
        alias: &'static CStr,
        affinity: Option<CpuSet>,
    },
}

// KiCad sizes its pool from the CPUs it can see. cpu.max limits time, but
// leaves all those CPUs visible. On a wide host the pool alone can exhaust
// pids.max before KiCad reads the sheet. Keep both kernel limits in force.
fn kicad_affinity(allowed: &CpuSet) -> Result<CpuSet, String> {
    let mut cpus = CpuSet::new();
    for cpu in (0..CpuSet::MAX_CPU)
        .filter(|&cpu| allowed.is_set(cpu))
        .take(Limits::CAD_KERNEL.cores as usize)
    {
        cpus.set(cpu);
    }
    if cpus.count() == 0 {
        return Err("No CPU is available for the KiCad worker".into());
    }
    Ok(cpus)
}

impl Plan {
    /// Prepare all paths in the parent. In the private mount namespace the
    /// old /tmp is reachable under an unused mount point. Its contents get
    /// no new Landlock grants. Only existing, explicit inputs move with it.
    pub(super) fn tool(
        request: &mut ToolRequest,
        job: &mut ToolJob,
        shim: &mut PathBuf,
    ) -> Result<Self, String> {
        let kicad = crate::tool::adapter(&request.name)
            .is_some_and(|a| crate::tool::kicad::engine(a).is_some());
        if request.name != crate::tool::ngspice::BATCH.id && !kicad {
            return Ok(if request.needs_network {
                Self::Network
            } else {
                Self::Offline
            });
        }
        if request.needs_network || request.runs_what_it_writes {
            return Err("The tool requires offline, non-executable staging".into());
        }
        let alias = [c"/mnt", c"/var/tmp"]
            .into_iter()
            .find(|candidate| {
                let path = Path::new(std::ffi::OsStr::from_bytes(candidate.to_bytes()));
                path.is_dir()
                    && !path.is_symlink()
                    && !job.work.starts_with(path)
                    && !shim.starts_with(path)
                    && !job.program.starts_with(path)
                    && !request.readable.iter().any(|p| p.starts_with(path))
                    && !job.argv.iter().any(|a| Path::new(a).starts_with(path))
            })
            .ok_or("No unused mount point for the tool's private temporary directory")?;
        let root = Path::new(std::ffi::OsStr::from_bytes(alias.to_bytes()));
        let staging = CString::new(job.work.as_os_str().as_bytes())
            .map_err(|_| "Invalid tool staging path")?;
        *shim = input(shim, root)?;
        job.program = input(&job.program, root)?;
        for path in &mut request.readable {
            *path = input(path, root)?;
        }
        for arg in &mut job.argv {
            if Path::new(arg).is_absolute() {
                *arg = input(Path::new(arg), root)?.display().to_string();
            }
        }
        for (_, value) in &mut job.env {
            if let Ok(relative) = Path::new(value).strip_prefix(&job.work) {
                *value = Path::new("/tmp").join(relative).display().to_string();
            }
        }
        job.work = PathBuf::from("/tmp");
        job.check()?;
        let affinity = if kicad {
            let allowed = sched_getaffinity(None)
                .map_err(|e| format!("Cannot read the CPUs available to KiCad: {e}"))?;
            Some(kicad_affinity(&allowed)?)
        } else {
            None
        };
        Ok(Self::PrivateTemp {
            staging,
            alias,
            affinity,
        })
    }

    /// Called between fork and exec, using only preallocated strings and
    /// system calls. The existing offline worker still reports an unavailable
    /// network namespace on kernels that do not allow one.
    pub(super) fn enter(&self) -> io::Result<()> {
        let flags = match self {
            Self::Network => libc::CLONE_NEWUSER,
            Self::Offline => libc::CLONE_NEWUSER | libc::CLONE_NEWNET,
            Self::PrivateTemp { .. } => {
                libc::CLONE_NEWUSER | libc::CLONE_NEWNET | libc::CLONE_NEWNS
            }
        };
        // SAFETY: this is the single-threaded child, before exec.
        if unsafe { libc::unshare(flags) } != 0 {
            match self {
                Self::PrivateTemp { .. } => return Err(io::Error::last_os_error()),
                Self::Network => (),
                Self::Offline => {
                    // SAFETY: as above, a privileged process may unshare just the network.
                    let _ = unsafe { libc::unshare(libc::CLONE_NEWNET) };
                }
            }
        }
        if let Self::PrivateTemp {
            staging,
            alias,
            affinity,
        } = self
        {
            // Only the forked child and its descendants inherit this mask.
            if let Some(cpus) = affinity {
                sched_setaffinity(None, cpus)?;
            }
            // Disable propagation before making either bind mount. Both
            // bindings disappear when this job's processes exit.
            mount(None, c"/", libc::MS_REC | libc::MS_PRIVATE)?;
            mount(Some(c"/tmp"), alias, libc::MS_BIND)?;
            mount(Some(staging), c"/tmp", libc::MS_BIND)?;
        }
        Ok(())
    }
}

fn input(path: &Path, root: &Path) -> Result<PathBuf, String> {
    if path.components().any(|p| p == Component::ParentDir) || path == Path::new("/tmp") {
        return Err(format!(
            "The solver requires a specific input path: {}",
            path.display()
        ));
    }
    Ok(match path.strip_prefix("/tmp") {
        Ok(relative) => root.join(relative),
        Err(_) => path.to_owned(),
    })
}

fn mount(source: Option<&CStr>, target: &CStr, flags: libc::c_ulong) -> io::Result<()> {
    // SAFETY: the two terminated paths live for the call. These mount operations
    // use neither filesystem type nor filesystem-specific data.
    let rc = unsafe {
        libc::mount(
            source.map_or(ptr::null(), CStr::as_ptr),
            target.as_ptr(),
            ptr::null(),
            flags,
            ptr::null(),
        )
    };
    if rc != 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kicad_sees_only_its_budget_even_on_wide_or_sparse_hosts() {
        assert!(kicad_affinity(&CpuSet::new()).is_err());
        for count in [1, 6, 7, 8, 64] {
            let mut available = CpuSet::new();
            for index in 0..count {
                available.set(3 + index * 2);
            }
            let cpus = kicad_affinity(&available).unwrap();
            assert_eq!(cpus.count(), 1);
            assert!(cpus.is_set(3));
            assert_eq!(available.count() as usize, count);
        }
        assert_eq!(Limits::CAD_KERNEL.processes, 8);
    }

    #[test]
    fn the_batch_solver_can_read_only_its_declared_inputs_from_the_old_tmp() {
        let root = Path::new("/mnt");
        let names = |path: &str| input(Path::new(path), root).unwrap();
        assert_eq!(names("/tmp/case/input"), Path::new("/mnt/case/input"));
        assert_eq!(names("/tmp2/tool"), Path::new("/tmp2/tool"));
        assert_eq!(names("/usr/bin/ngspice"), Path::new("/usr/bin/ngspice"));
        assert!(input(Path::new("/tmp"), root).is_err());
        assert!(input(Path::new("/tmp/../etc"), root).is_err());
    }
}
