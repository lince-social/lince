//! The worker's system-call filter: a classic BPF program installed with seccomp, which ends the
//! whole worker on a system call it has no use for (sockets, tracing, mounts, namespaces, kernel
//! modules, keyrings, io_uring, …) and on any call from another architecture's table. Forking
//! stays allowed — the process limit holds it — but not into a new namespace; `clone3`, whose
//! flags a filter cannot read, answers "not implemented", and the C library falls back to
//! `clone`.
//!
//! Written for x86_64 and aarch64; elsewhere the filter is reported missing. The `seccompiler`
//! crate is not in the tree: the program is the kernel's own format.

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod filter {
    #[repr(C)]
    #[allow(dead_code, reason = "the kernel reads the fields")]
    pub struct Instruction {
        code: u16,
        jt: u8,
        jf: u8,
        k: u32,
    }

    #[repr(C)]
    #[allow(dead_code, reason = "the kernel reads the fields")]
    struct Program {
        len: u16,
        filter: *const Instruction,
    }

    /// `BPF_LD | BPF_W | BPF_ABS`.
    const LOAD: u16 = 0x20;
    /// `BPF_JMP | BPF_JEQ | BPF_K`.
    const JUMP_EQUAL: u16 = 0x15;
    /// `BPF_JMP | BPF_JGE | BPF_K`.
    #[cfg(target_arch = "x86_64")]
    const JUMP_AT_LEAST: u16 = 0x35;
    /// `BPF_JMP | BPF_JSET | BPF_K`.
    const JUMP_ANY_BIT: u16 = 0x45;
    /// `BPF_RET | BPF_K`.
    const RETURN: u16 = 0x06;

    const KILL_PROCESS: u32 = 0x8000_0000;
    const ALLOW: u32 = 0x7fff_0000;
    const ERRNO: u32 = 0x0005_0000;

    /// Offsets in `struct seccomp_data`.
    const NUMBER: u32 = 0;
    const ARCH: u32 = 4;
    /// The low half of the first argument (little-endian).
    const FIRST_ARGUMENT: u32 = 16;

    #[cfg(target_arch = "x86_64")]
    const AUDIT_ARCH: u32 = 0xC000_003E;
    #[cfg(target_arch = "aarch64")]
    const AUDIT_ARCH: u32 = 0xC000_00B7;
    /// The x32 table's numbers on x86_64.
    #[cfg(target_arch = "x86_64")]
    const X32_BIT: u32 = 0x4000_0000;

    /// `CLONE_NEWNS | CLONE_NEWCGROUP | CLONE_NEWUTS | CLONE_NEWIPC | CLONE_NEWUSER | CLONE_NEWPID
    /// | CLONE_NEWNET | CLONE_NEWTIME`.
    const NEW_NAMESPACES: u32 = 0x7E02_0080;

    /// The system calls that end the worker.
    pub const REFUSED: &[libc::c_long] = &[
        libc::SYS_socket,
        libc::SYS_connect,
        libc::SYS_bind,
        libc::SYS_listen,
        libc::SYS_accept,
        libc::SYS_accept4,
        libc::SYS_ptrace,
        libc::SYS_process_vm_readv,
        libc::SYS_process_vm_writev,
        libc::SYS_pidfd_getfd,
        libc::SYS_process_madvise,
        libc::SYS_mount,
        libc::SYS_umount2,
        libc::SYS_pivot_root,
        libc::SYS_chroot,
        libc::SYS_open_tree,
        libc::SYS_move_mount,
        libc::SYS_fsopen,
        libc::SYS_fsconfig,
        libc::SYS_fsmount,
        libc::SYS_fspick,
        libc::SYS_mount_setattr,
        libc::SYS_unshare,
        libc::SYS_setns,
        libc::SYS_kexec_load,
        libc::SYS_init_module,
        libc::SYS_finit_module,
        libc::SYS_delete_module,
        libc::SYS_bpf,
        libc::SYS_perf_event_open,
        libc::SYS_keyctl,
        libc::SYS_add_key,
        libc::SYS_request_key,
        libc::SYS_userfaultfd,
        libc::SYS_io_uring_setup,
        libc::SYS_io_uring_enter,
        libc::SYS_io_uring_register,
        libc::SYS_name_to_handle_at,
        libc::SYS_open_by_handle_at,
        libc::SYS_reboot,
        libc::SYS_swapon,
        libc::SYS_swapoff,
        libc::SYS_acct,
        libc::SYS_quotactl,
        libc::SYS_quotactl_fd,
        libc::SYS_syslog,
        libc::SYS_vhangup,
        libc::SYS_settimeofday,
        libc::SYS_clock_settime,
        libc::SYS_adjtimex,
        libc::SYS_sethostname,
        libc::SYS_setdomainname,
    ];

    fn statement(code: u16, k: u32) -> Instruction {
        Instruction {
            code,
            jt: 0,
            jf: 0,
            k,
        }
    }

    fn jump(code: u16, k: u32, jt: u8, jf: u8) -> Instruction {
        Instruction { code, jt, jf, k }
    }

    /// A system-call number as the filter compares it.
    fn number(nr: libc::c_long) -> u32 {
        u32::try_from(nr).unwrap_or(u32::MAX)
    }

    /// The program.
    pub fn program() -> Vec<Instruction> {
        let mut p = vec![
            statement(LOAD, ARCH),
            jump(JUMP_EQUAL, AUDIT_ARCH, 1, 0),
            statement(RETURN, KILL_PROCESS),
            statement(LOAD, NUMBER),
        ];
        #[cfg(target_arch = "x86_64")]
        {
            p.push(jump(JUMP_AT_LEAST, X32_BIT, 0, 1));
            p.push(statement(RETURN, KILL_PROCESS));
        }
        for &nr in REFUSED {
            p.push(jump(JUMP_EQUAL, number(nr), 0, 1));
            p.push(statement(RETURN, KILL_PROCESS));
        }
        p.push(jump(JUMP_EQUAL, number(libc::SYS_clone3), 0, 1));
        p.push(statement(
            RETURN,
            ERRNO | number(libc::c_long::from(libc::ENOSYS)),
        ));
        // clone: a namespace flag ends the worker; anything else (fork, threads) is allowed.
        p.push(jump(JUMP_EQUAL, number(libc::SYS_clone), 0, 3));
        p.push(statement(LOAD, FIRST_ARGUMENT));
        p.push(jump(JUMP_ANY_BIT, NEW_NAMESPACES, 0, 1));
        p.push(statement(RETURN, KILL_PROCESS));
        p.push(statement(RETURN, ALLOW));
        p
    }

    /// Installs the program on this process (no_new_privs first, as seccomp requires of an
    /// unprivileged process). Returns how many system calls it refuses.
    pub fn install() -> Result<usize, String> {
        let instructions = program();
        let len = u16::try_from(instructions.len()).map_err(|_| "the filter is too long")?;
        let program = Program {
            len,
            filter: instructions.as_ptr(),
        };
        rustix::thread::set_no_new_privs(true).map_err(|e| format!("no_new_privs: {e}"))?;
        // SAFETY: `program` points at `instructions`, both alive for the length of the call; the
        // kernel copies the filter.
        let installed = unsafe {
            libc::prctl(
                libc::PR_SET_SECCOMP,
                libc::c_ulong::from(libc::SECCOMP_MODE_FILTER),
                &program as *const Program,
            )
        };
        if installed != 0 {
            return Err(format!(
                "seccomp refused the filter: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(REFUSED.len() + 1)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_program_ends_in_allow_and_every_number_fits() {
            let p = program();
            let last = p.last().expect("an instruction");
            assert_eq!((last.code, last.k), (RETURN, ALLOW));
            assert!(u16::try_from(p.len()).is_ok());
            assert!(REFUSED.iter().all(|&nr| number(nr) != u32::MAX));
            assert!(!REFUSED.contains(&libc::SYS_clone));
            assert!(!REFUSED.contains(&libc::SYS_read));
        }
    }
}

/// Installs the worker's filter on this process; returns how many system calls it refuses.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub fn install() -> Result<usize, String> {
    filter::install()
}

/// No filter is written for this architecture: reported missing.
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
pub fn install() -> Result<usize, String> {
    Err("no system-call filter is written for this architecture".into())
}
