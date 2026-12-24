#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sockets {
    #[default]
    Refused,
    Admitted,
}

pub const NETWORK_CALLS: &[(&str, libc::c_long)] = &[
    ("socket", libc::SYS_socket),
    ("connect", libc::SYS_connect),
    ("bind", libc::SYS_bind),
];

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

    const LOAD: u16 = 0x20;
    const JUMP_EQUAL: u16 = 0x15;
    #[cfg(target_arch = "x86_64")]
    const JUMP_AT_LEAST: u16 = 0x35;
    const JUMP_ANY_BIT: u16 = 0x45;
    const RETURN: u16 = 0x06;

    const KILL_PROCESS: u32 = 0x8000_0000;
    const ALLOW: u32 = 0x7fff_0000;
    const ERRNO: u32 = 0x0005_0000;

    const NUMBER: u32 = 0;
    const ARCH: u32 = 4;
    const FIRST_ARGUMENT: u32 = 16;

    #[cfg(target_arch = "x86_64")]
    const AUDIT_ARCH: u32 = 0xC000_003E;
    #[cfg(target_arch = "aarch64")]
    const AUDIT_ARCH: u32 = 0xC000_00B7;
    #[cfg(target_arch = "x86_64")]
    const X32_BIT: u32 = 0x4000_0000;

    const NEW_NAMESPACES: u32 = 0x7E02_0080;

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

    fn number(nr: libc::c_long) -> u32 {
        u32::try_from(nr).unwrap_or(u32::MAX)
    }

    fn admitted(nr: libc::c_long, sockets: Sockets) -> bool {
        sockets == Sockets::Admitted && NETWORK_CALLS.iter().any(|(_, call)| *call == nr)
    }

    pub fn refused_kinds(sockets: Sockets) -> usize {
        REFUSED.len() + 1 - REFUSED.iter().filter(|&&nr| admitted(nr, sockets)).count()
    }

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

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub fn install() -> Result<usize, String> {
    install_with(Sockets::Refused)
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub fn install_with(sockets: Sockets) -> Result<usize, String> {
    filter::install(sockets)
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
pub fn install() -> Result<usize, String> {
    install_with(Sockets::Refused)
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
pub fn install_with(_sockets: Sockets) -> Result<usize, String> {
    Err("no system-call filter is written for this architecture".into())
}

pub fn offline_interface() -> Result<(), String> {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    return filter::offline_interface();
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    Err("This architecture has no offline interface filter.".into())
}
