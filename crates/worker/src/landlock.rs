//! Landlock for a worker's files: it reads only what it is given and writes only its staging
//! folder. Its inputs are descriptors opened before the rule set, which Landlock does not
//! restrict; every path is refused but those named here.
//!
//! The kernel's interface (`landlock_create_ruleset`, `landlock_add_rule`,
//! `landlock_restrict_self`, Linux 5.13 and later) is called directly: the `landlock` crate is
//! not in the tree. The access bits are the kernel's UAPI, by ABI version.

use std::fs::OpenOptions;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

const CREATE_RULESET_VERSION: libc::c_long = 1;
const RULE_PATH_BENEATH: libc::c_long = 1;
const NO_FLAGS: libc::c_long = 0;

const EXECUTE: u64 = 1 << 0;
const WRITE_FILE: u64 = 1 << 1;
const READ_FILE: u64 = 1 << 2;
const READ_DIR: u64 = 1 << 3;
const REMOVE_DIR: u64 = 1 << 4;
const REMOVE_FILE: u64 = 1 << 5;
const MAKE_DIR: u64 = 1 << 7;
const MAKE_REG: u64 = 1 << 8;
/// ABI 2.
const REFER: u64 = 1 << 13;
/// ABI 3.
const TRUNCATE: u64 = 1 << 14;
/// ABI 5.
const IOCTL_DEV: u64 = 1 << 15;
/// Every access of ABI 1: bits 0 to 12.
const ABI_1: u64 = (1 << 13) - 1;
/// The accesses that apply to a file (the others need a folder).
const FILE_ONLY: u64 = EXECUTE | WRITE_FILE | READ_FILE | TRUNCATE | IOCTL_DEV;

#[repr(C)]
#[allow(dead_code, reason = "the kernel reads the fields")]
struct RulesetAttr {
    handled_access_fs: u64,
}

#[repr(C, packed)]
#[allow(dead_code, reason = "the kernel reads the fields")]
struct PathBeneathAttr {
    allowed_access: u64,
    parent_fd: i32,
}

/// What a path may be used for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Read files, list folders.
    Read,
    /// Read, write, make and remove files and folders: the staging folder.
    ReadWrite,
    /// Run a program (and read it).
    Execute,
    /// Read, write **and execute** inside one tree: a toolchain that compiles a program and then
    /// runs it. Granted only to an adapter that declares it
    /// ([`Adapter::runs_what_it_writes`](crate::tool::Adapter::runs_what_it_writes)) and only over
    /// that job's own staging folder, which is made fresh and removed when the job ends. Every
    /// other limit is unchanged: no network, the same memory, CPU and process ceilings, and no
    /// path outside the staging tree and the job's declared read-only inputs.
    ReadWriteExecute,
}

/// The staging folder's accesses without execution: write, make and remove, read back, and move a
/// file from one of its folders to another.
///
/// `REFER` is that last one. Without it the kernel answers every rename or link across two
/// folders with `EXDEV`, as if they were on different file systems, and `rustc` — which writes
/// each crate's metadata in a temporary folder and renames it into `deps/` — fails on the first
/// crate. It reaches nothing new: Landlock admits such a move only when **both** folders are
/// beneath a rule that grants `REFER` and the file gains no access by moving, and the staging
/// folder is the one place any tool is given it.
const READ_WRITE: u64 = READ_FILE
    | READ_DIR
    | WRITE_FILE
    | MAKE_REG
    | MAKE_DIR
    | REMOVE_FILE
    | REMOVE_DIR
    | REFER
    | TRUNCATE;

impl Access {
    /// Public so a test can assert the exact bits of each access: the one place where widening a
    /// grant would be invisible otherwise.
    pub fn bits(self) -> u64 {
        match self {
            Access::Read => READ_FILE | READ_DIR,
            Access::ReadWrite => READ_WRITE,
            Access::Execute => EXECUTE | READ_FILE | READ_DIR,
            // Exactly `ReadWrite`, plus the one bit that lets a compiler run what it just wrote.
            // Nothing that does not ask for this variant can reach it.
            Access::ReadWriteExecute => READ_WRITE | EXECUTE,
        }
    }
}

/// The one bit that tells [`Access::ReadWriteExecute`] from [`Access::ReadWrite`], so a test can
/// name it rather than repeat a number.
pub const EXECUTE_BIT: u64 = EXECUTE;

/// The accesses ABI `abi` handles.
fn handled(abi: u32) -> u64 {
    let mut access = ABI_1;
    if abi >= 2 {
        access |= REFER;
    }
    if abi >= 3 {
        access |= TRUNCATE;
    }
    if abi >= 5 {
        access |= IOCTL_DEV;
    }
    access
}

fn failed(what: &str) -> String {
    format!("{what}: {}", io::Error::last_os_error())
}

/// The running kernel's Landlock ABI version.
pub fn abi() -> Result<u32, String> {
    // SAFETY: the version query passes no attribute (a null pointer and a size of 0), as the
    // kernel's interface defines it.
    let version = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<RulesetAttr>(),
            0usize,
            CREATE_RULESET_VERSION,
        )
    };
    if version < 0 {
        return Err(failed("Landlock is not available"));
    }
    u32::try_from(version).map_err(|_| "Landlock gave no version".to_string())
}

/// Restricts this thread, and every process it starts, to `rules`; returns the ABI version.
/// Sets no_new_privs, which Landlock requires of an unprivileged process.
pub fn restrict(rules: &[(&Path, Access)]) -> Result<u32, String> {
    let abi = abi()?;
    let handled = handled(abi);
    let attr = RulesetAttr {
        handled_access_fs: handled,
    };
    // SAFETY: `attr` is a live rule-set attribute of the size passed, for the length of the call.
    let raw = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &attr as *const RulesetAttr,
            std::mem::size_of::<RulesetAttr>(),
            NO_FLAGS,
        )
    };
    if raw < 0 {
        return Err(failed("the Landlock rule set was refused"));
    }
    let raw = i32::try_from(raw).map_err(|_| "the Landlock rule set has no descriptor")?;
    // SAFETY: the kernel returned a new descriptor that nothing else owns.
    let ruleset = unsafe { OwnedFd::from_raw_fd(raw) };
    for (path, access) in rules {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_CLOEXEC)
            .open(path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let is_dir = file.metadata().is_ok_and(|m| m.is_dir());
        let mut allowed = access.bits() & handled;
        if !is_dir {
            allowed &= FILE_ONLY;
        }
        let rule = PathBeneathAttr {
            allowed_access: allowed,
            parent_fd: file.as_raw_fd(),
        };
        // SAFETY: `rule` is a live path-beneath attribute and both descriptors are open for the
        // length of the call.
        let added = unsafe {
            libc::syscall(
                libc::SYS_landlock_add_rule,
                libc::c_long::from(ruleset.as_raw_fd()),
                RULE_PATH_BENEATH,
                &rule as *const PathBeneathAttr,
                NO_FLAGS,
            )
        };
        if added < 0 {
            return Err(failed(&format!("the Landlock rule for {}", path.display())));
        }
    }
    rustix::thread::set_no_new_privs(true).map_err(|e| format!("no_new_privs: {e}"))?;
    // SAFETY: the rule set descriptor is open; the call restricts only this thread.
    let restricted = unsafe {
        libc::syscall(
            libc::SYS_landlock_restrict_self,
            libc::c_long::from(ruleset.as_raw_fd()),
            NO_FLAGS,
        )
    };
    if restricted < 0 {
        return Err(failed("Landlock refused to restrict the worker"));
    }
    Ok(abi)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_abi_handles_what_it_knows() {
        assert_eq!(handled(1), ABI_1);
        assert_eq!(handled(2), ABI_1 | REFER);
        assert_eq!(handled(4), ABI_1 | REFER | TRUNCATE);
        assert_eq!(handled(6), ABI_1 | REFER | TRUNCATE | IOCTL_DEV);
        assert_eq!(std::mem::size_of::<PathBeneathAttr>(), 12);
        assert_eq!(Access::Read.bits() & !FILE_ONLY, READ_DIR);
    }

    #[test]
    fn only_the_declared_access_can_write_and_execute_one_tree() {
        // The three older accesses are exactly what they were.
        assert_eq!(Access::Read.bits(), READ_FILE | READ_DIR);
        assert_eq!(Access::Execute.bits(), EXECUTE | READ_FILE | READ_DIR);
        assert_eq!(
            Access::ReadWrite.bits(),
            READ_FILE
                | READ_DIR
                | WRITE_FILE
                | MAKE_REG
                | MAKE_DIR
                | REMOVE_FILE
                | REMOVE_DIR
                | REFER
                | TRUNCATE
        );
        // Moving a file between two folders is a staging grant alone: no read-only or executable
        // path carries it, so nothing can be moved out of or into a declared path.
        assert_eq!(Access::Read.bits() & REFER, 0);
        assert_eq!(Access::Execute.bits() & REFER, 0);
        // Neither of the two a tool is given otherwise can write and execute the same tree.
        assert_eq!(Access::ReadWrite.bits() & EXECUTE, 0);
        assert_eq!(Access::Execute.bits() & WRITE_FILE, 0);
        // The fourth is that set and one further bit, and nothing else.
        assert_eq!(
            Access::ReadWriteExecute.bits(),
            Access::ReadWrite.bits() | EXECUTE
        );
        assert_eq!(
            Access::ReadWriteExecute.bits() & !Access::ReadWrite.bits(),
            EXECUTE_BIT
        );
        // ABI 1 handles all of it but REFER (ABI 2) and TRUNCATE (ABI 3); from 3 on the whole
        // grant is handled, so it is never silently widened by a bit the kernel does not know.
        assert_eq!(
            Access::ReadWriteExecute.bits() & handled(1),
            Access::ReadWriteExecute.bits() & !(REFER | TRUNCATE)
        );
        assert_eq!(
            Access::ReadWriteExecute.bits() & handled(3),
            Access::ReadWriteExecute.bits()
        );
    }
}
