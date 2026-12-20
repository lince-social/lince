//! The worker's system-call filter: a classic BPF program installed with seccomp, which ends the
//! whole worker on a system call it has no use for (sockets, tracing, mounts, namespaces, kernel
//! modules, keyrings, io_uring, …) and on any call from another architecture's table. Forking
//! stays allowed — the process limit holds it — but not into a new namespace; `clone3`, whose
//! flags a filter cannot read, answers "not implemented", and the C library falls back to
//! `clone`.
//!
//! # The one exception, and why it is two-sided
//!
//! A capability that declares the network grant ([`crate::tool::NEEDS_NETWORK`] — today
//! `cargo.vendor`, a dependency fetch) is given **two** things, both declared by that same
//! capability and by nothing else:
//!
//! - **a namespace with interfaces.** The launcher unshares the user namespace alone for that
//!   job, so the child keeps this program's network namespace instead of being given one of its
//!   own with no interfaces. There is then something to reach;
//! - **a filter that admits sockets.** [`install_with`] with [`Sockets::Admitted`] builds the
//!   program without the kill rules for [`NETWORK_CALLS`], so the job may open a socket and
//!   connect it.
//!
//! Either half alone leaves the job **unable to fetch**, and neither half alone leaves it quietly
//! unconfined: with the namespace but not this exception a vendor job reaches the network and is
//! ended by the filter on its first `socket`; with this exception but not the namespace it opens
//! a socket in a namespace with no interfaces and connects to nothing. A missing half is a failed
//! fetch, never a widened job.
//!
//! The exception is sockets and nothing more: every other refusal in `REFUSED` is emitted for the
//! network job exactly as it is for every other process, and the server side of a socket
//! (`listen`, `accept`, `accept4`) stays refused — a dependency fetch is a client.
//!
//! Written for x86_64 and aarch64; elsewhere the filter is reported missing. The `seccompiler`
//! crate is not in the tree: the program is the kernel's own format.

/// Whether the filter being built admits the socket calls of [`NETWORK_CALLS`].
///
/// A worker is always [`Sockets::Refused`] and has no way to ask for anything else: the method
/// path takes no grant, and a registered method is a pure function that must not need a socket.
/// Only the confining shim's tool path reads the launcher's `--network` word from its own
/// argument list and passes [`Sockets::Admitted`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sockets {
    /// Refused, as `REFUSED` lists them: every worker, and every reviewed tool but the one
    /// capability that declares the network grant.
    #[default]
    Refused,
    /// Admitted — exactly the calls of [`NETWORK_CALLS`], and no other entry of `REFUSED`.
    Admitted,
}

/// The reviewed exception: the system calls a dependency fetch cannot work without, each with the
/// name a reviewer reads and the number the filter compares.
///
/// It is one explicit set here, beside the refused list it is carved out of, for the same reason
/// the grant itself is one list in [`crate::tool::NEEDS_NETWORK`]: a reviewer asking "what may a
/// network job call that nothing else may?" reads three lines instead of a filter program.
///
/// **How the set was chosen.** It is exactly the entries of `REFUSED` a TLS fetch cannot avoid.
/// `socket` makes the endpoint, `connect` reaches the host, and `bind` is what a client does when
/// it is given a local address to leave from. Everything else such a fetch performs —
/// `getsockname`, `getsockopt`, `setsockopt`, `sendto`, `recvfrom`, `sendmsg`, `recvmsg`, `poll`,
/// `ppoll`, `read`, `write` — is **not in `REFUSED` at all** and so is already permitted by the
/// program's `ALLOW` tail; nothing is added here for it. The three socket calls that stay refused
/// are the ones that accept an inbound connection (`listen`, `accept`, `accept4`): a fetch does
/// not serve.
pub const NETWORK_CALLS: &[(&str, libc::c_long)] = &[
    ("socket", libc::SYS_socket),
    ("connect", libc::SYS_connect),
    ("bind", libc::SYS_bind),
];

/// The admitted calls as a reviewer reads them: `` `socket`, `connect`, `bind` ``. The `system
/// calls` hold of a job that declared the grant carries this, so one job's enforcement says what
/// its filter was built with.
pub fn admitted_calls() -> String {
    NETWORK_CALLS
        .iter()
        .map(|(name, _)| format!("`{name}`"))
        .collect::<Vec<String>>()
        .join(", ")
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod filter {
    use super::{NETWORK_CALLS, Sockets};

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

    /// Whether this one call is left to the program's `ALLOW` tail instead of being given a kill
    /// rule: a member of [`NETWORK_CALLS`], and only for a job that declared the grant.
    fn admitted(nr: libc::c_long, sockets: Sockets) -> bool {
        sockets == Sockets::Admitted && NETWORK_CALLS.iter().any(|(_, call)| *call == nr)
    }

    /// How many kinds of call the program ends the process on: the refused list, less whatever the
    /// declared exception admits, plus `clone` into a new namespace. (`clone3` is not counted: it
    /// answers "not implemented" instead of ending anything.)
    pub fn refused_kinds(sockets: Sockets) -> usize {
        REFUSED.len() + 1 - REFUSED.iter().filter(|&&nr| admitted(nr, sockets)).count()
    }

    /// The program. `sockets` decides one thing and nothing else: whether the kill rules for
    /// [`NETWORK_CALLS`] are in it. Every other entry of [`REFUSED`], the architecture check, the
    /// x32 check, the `clone3` answer and the namespace check are emitted either way.
    pub fn program(sockets: Sockets) -> Vec<Instruction> {
        let mut p = native_table();
        for &nr in REFUSED {
            if admitted(nr, sockets) {
                continue;
            }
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

    fn native_table() -> Vec<Instruction> {
        #[allow(unused_mut)]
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
        p
    }

    // The installed interface uses local IPC for its display and input.
    // Simulate a machine without network sockets for an offline trial.
    // This never replaces the separate confinement of worker jobs.
    fn local_ipc() -> Vec<Instruction> {
        let mut p = native_table();
        for nr in [libc::SYS_io_uring_setup, libc::SYS_io_uring_enter, libc::SYS_io_uring_register] {
            p.push(jump(JUMP_EQUAL, number(nr), 0, 1));
            p.push(statement(RETURN, ERRNO | libc::ENOSYS as u32));
        }
        for nr in [libc::SYS_socket, libc::SYS_socketpair] {
            p.push(jump(JUMP_EQUAL, number(nr), 0, 4));
            p.push(statement(LOAD, FIRST_ARGUMENT));
            p.push(jump(JUMP_EQUAL, libc::AF_UNIX as u32, 0, 1));
            p.push(statement(RETURN, ALLOW));
            // A non-local family is always refused. The next comparison
            // must see the syscall number if the current one didn't match.
            p.push(statement(RETURN, ERRNO | libc::EAFNOSUPPORT as u32));
        }
        p.push(statement(RETURN, ALLOW));
        p
    }

    pub(super) fn offline_interface() -> Result<(), String> {
        let instructions = local_ipc();
        let program = Program {
            len: u16::try_from(instructions.len()).map_err(|_| "the filter is too long")?,
            filter: instructions.as_ptr(),
        };
        rustix::thread::set_no_new_privs(true).map_err(|e| format!("no_new_privs: {e}"))?;
        // linux/seccomp.h. The driver may already have started threads.
        const SET_MODE_FILTER: libc::c_ulong = 1;
        const FILTER_FLAG_TSYNC: libc::c_ulong = 1;
        // SAFETY: both the program and its instructions remain alive for
        // the syscall. The kernel copies them before returning.
        let result = unsafe {
            libc::syscall(libc::SYS_seccomp, SET_MODE_FILTER, FILTER_FLAG_TSYNC, &program as *const Program)
        };
        match result {
            0 => Ok(()),
            -1 => Err(format!("Could not run offline · {}", std::io::Error::last_os_error())),
            tid => Err(format!("Cannot apply offline mode to thread {tid}")),
        }
    }

    /// Installs the program on this process (no_new_privs first, as seccomp requires of an
    /// unprivileged process). Returns how many system calls it refuses.
    pub fn install(sockets: Sockets) -> Result<usize, String> {
        let instructions = program(sockets);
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
        Ok(refused_kinds(sockets))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// What the program answers for one call, by the kernel's own evaluation: a tiny
        /// interpreter of the four codes this file emits, over a `seccomp_data` of this
        /// architecture holding `nr` and `first_argument`. The filter is read as the kernel reads
        /// it, instead of its instructions being counted.
        fn verdict(p: &[Instruction], nr: libc::c_long, first_argument: u32) -> u32 {
            let mut accumulator = 0u32;
            let mut at = 0usize;
            loop {
                let instruction = &p[at];
                match instruction.code {
                    LOAD => {
                        accumulator = match instruction.k {
                            NUMBER => number(nr),
                            ARCH => AUDIT_ARCH,
                            FIRST_ARGUMENT => first_argument,
                            other => panic!("the program loads offset {other}"),
                        };
                        at += 1;
                    }
                    RETURN => return instruction.k,
                    code => {
                        let taken = match code {
                            JUMP_EQUAL => accumulator == instruction.k,
                            JUMP_ANY_BIT => (accumulator & instruction.k) != 0,
                            #[cfg(target_arch = "x86_64")]
                            JUMP_AT_LEAST => accumulator >= instruction.k,
                            other => panic!("the program holds code {other:#x}"),
                        };
                        let step = if taken {
                            instruction.jt
                        } else {
                            instruction.jf
                        };
                        at += 1 + usize::from(step);
                    }
                }
            }
        }

        #[test]
        fn an_offline_interface_retains_local_ipc() {
            let p = local_ipc();
            for nr in [libc::SYS_socket, libc::SYS_socketpair] {
                assert_eq!(verdict(&p, nr, libc::AF_UNIX as u32), ALLOW);
                for family in [libc::AF_INET, libc::AF_INET6, libc::AF_PACKET] {
                    assert_eq!(verdict(&p, nr, family as u32), ERRNO | libc::EAFNOSUPPORT as u32);
                }
            }
            assert_eq!(answer(&p, libc::SYS_read), ALLOW);
            assert_eq!(answer(&p, libc::SYS_io_uring_setup), ERRNO | libc::ENOSYS as u32);
        }

        /// The verdict for an ordinary call, with no namespace flag in the first argument.
        fn answer(p: &[Instruction], nr: libc::c_long) -> u32 {
            verdict(p, nr, 0)
        }

        #[test]
        fn the_program_ends_in_allow_and_every_number_fits() {
            for sockets in [Sockets::Refused, Sockets::Admitted] {
                let p = program(sockets);
                let last = p.last().expect("an instruction");
                assert_eq!((last.code, last.k), (RETURN, ALLOW));
                assert!(u16::try_from(p.len()).is_ok());
            }
            assert!(REFUSED.iter().all(|&nr| number(nr) != u32::MAX));
            assert!(!REFUSED.contains(&libc::SYS_clone));
            assert!(!REFUSED.contains(&libc::SYS_read));
        }

        /// The exception is carved out of the refused list, and out of nothing else: a call that
        /// is not refused needs no exception, and the calls a fetch needs besides these three are
        /// already allowed.
        #[test]
        fn the_exception_is_a_subset_of_the_refused_list_and_serves_nothing() {
            for (name, nr) in NETWORK_CALLS {
                assert!(
                    REFUSED.contains(nr),
                    "{name} is not refused, so admitting it means nothing"
                );
            }
            assert_eq!(NETWORK_CALLS.len(), 3);
            for served in [libc::SYS_listen, libc::SYS_accept, libc::SYS_accept4] {
                assert!(REFUSED.contains(&served));
                assert!(
                    !NETWORK_CALLS.iter().any(|(_, nr)| *nr == served),
                    "a dependency fetch is a client and never accepts a connection"
                );
            }
            assert_eq!(
                refused_kinds(Sockets::Refused) - refused_kinds(Sockets::Admitted),
                NETWORK_CALLS.len(),
                "the exception admits exactly what it names"
            );
        }

        /// Without the grant the filter refuses the three socket calls, as it always did.
        #[test]
        fn the_filter_built_without_the_grant_still_refuses_every_socket_call() {
            let p = program(Sockets::Refused);
            for nr in [libc::SYS_socket, libc::SYS_connect, libc::SYS_bind] {
                assert_eq!(answer(&p, nr), KILL_PROCESS);
            }
            for &nr in REFUSED {
                assert_eq!(answer(&p, nr), KILL_PROCESS, "call {nr} must end it");
            }
            assert_eq!(program(Sockets::default()).len(), p.len());
        }

        /// With the grant it admits exactly those three and keeps every other refusal, the
        /// architecture check and the namespace check included.
        #[test]
        fn the_filter_built_with_the_grant_admits_exactly_the_socket_calls_it_names() {
            let p = program(Sockets::Admitted);
            for (name, nr) in NETWORK_CALLS {
                assert_eq!(answer(&p, *nr), ALLOW, "{name} is the declared exception");
            }
            for &nr in REFUSED {
                if NETWORK_CALLS.iter().any(|(_, call)| *call == nr) {
                    continue;
                }
                assert_eq!(
                    answer(&p, nr),
                    KILL_PROCESS,
                    "call {nr} is refused for a network job too: the exception is sockets, \
                     not a blanket"
                );
            }
            // Ordinary work is allowed and the rest of the program is the same program.
            assert_eq!(answer(&p, libc::SYS_read), ALLOW);
            assert_eq!(answer(&p, libc::SYS_write), ALLOW);
            assert_eq!(
                answer(&p, libc::SYS_clone3),
                ERRNO | number(libc::c_long::from(libc::ENOSYS))
            );
            assert_eq!(answer(&p, libc::SYS_clone), ALLOW, "fork stays allowed");
            assert_eq!(
                verdict(&p, libc::SYS_clone, NEW_NAMESPACES),
                KILL_PROCESS,
                "a namespace of its own is still refused to a network job"
            );
        }
    }
}

/// Installs the worker's filter on this process; returns how many system calls it refuses.
///
/// This is the filter with no exception at all — every worker, and every reviewed tool but the one
/// capability that declares the network grant. Sockets are refused.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub fn install() -> Result<usize, String> {
    install_with(Sockets::Refused)
}

/// Installs the filter built for `sockets`, and returns how many system calls it refuses.
///
/// [`Sockets::Admitted`] is the reviewed exception of [`NETWORK_CALLS`] and nothing besides: see
/// the module header for why that half of the grant is useless without the namespace half, and
/// the namespace half useless without this one.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub fn install_with(sockets: Sockets) -> Result<usize, String> {
    filter::install(sockets)
}

/// No filter is written for this architecture: reported missing.
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
pub fn install() -> Result<usize, String> {
    install_with(Sockets::Refused)
}

/// No filter is written for this architecture: reported missing, grant or no grant. A declared
/// network job is then a job with a missing hold, and a reviewed tool has no degraded mode.
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
pub fn install_with(_sockets: Sockets) -> Result<usize, String> {
    Err("no system-call filter is written for this architecture".into())
}

/// For an isolated installed-interface trial only, before launching the
/// display or loading a project. The restriction is irreversible and covers
/// all threads. Worker processes continue to add their own confinement.
pub fn offline_interface() -> Result<(), String> {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    return filter::offline_interface();
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    Err("This architecture has no offline interface filter.".into())
}
