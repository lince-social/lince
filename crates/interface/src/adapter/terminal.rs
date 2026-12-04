//! A terminal session's program (`02c` §7.2 "Terminal", `02a` §1 "PTY reader"): the backend side
//! of Content's terminal.
//!
//! Content's [`SessionIo`] is the meeting point; no bus message is involved. [`start`] gives a
//! session its program — the user's shell, or a command it runs — on a pseudo-terminal of the
//! session's size (`transport::terminal::pty`, started without forking this process), and two
//! threads hold the other ends:
//!
//! - the **reader** gathers what the program writes (non-blocking reads, at most 64 KiB per hand-over)
//!   and hands it to the session's emulator with [`SessionIo::write_output`]. That call blocks
//!   while 256 KiB wait for the emulator, so a flood fills the pseudo-terminal's kernel buffer and
//!   the program itself waits: memory stays bounded and nothing is dropped. The reader also
//!   watches the program's end: it passes on the last output, reaps the program and reports its
//!   exit code ([`SessionIo::exited`]), then closes the session's input side so both threads end.
//! - the **writer** blocks in [`SessionIo::wait_input`] and wakes for keys and pastes (written to
//!   the terminal at once: no polling, no frame's delay), a size change (the terminal is told; its
//!   foreground programs get `SIGWINCH`) and close (the program is hung up, as closing a terminal
//!   does, and killed if it lingers).
//!
//! An idle terminal costs two threads blocked in the kernel and nothing else: no timer, no wake-up.
//! The one wait with a limit is a program that does not read its input while more is queued for
//! it: the writer then looks for a resize or close every 100 ms until the program reads or ends.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use lince_components::terminal::{MAX_INPUT, SessionEvent, SessionIo};
use transport::terminal::pty::{Pty, PtyCommand};

/// The most of the program's output one hand-over to the emulator carries: what the reader gathers
/// while the terminal has more (four of the emulator's 16 KiB pieces).
const READ_BYTES: usize = 64 * 1024;

/// How long the writer leaves a program that is not reading its input before it looks for a
/// resize or close again.
const STUCK_INPUT: Duration = Duration::from_millis(100);

/// How long a hung-up program has to end before it is killed.
const HANG_UP_GRACE: Duration = Duration::from_secs(2);

/// What a session runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Program {
    /// A command line, run by the user's shell (`$SHELL -c`); `None`: the user's shell itself.
    pub command: Option<String>,
    /// Where it starts; `None`: the home directory.
    pub cwd: Option<PathBuf>,
    /// The terminal's size in cells (the session's grid).
    pub cols: u16,
    pub rows: u16,
    /// Variables set for it over this process's environment (for example `WAYLAND_DISPLAY` naming
    /// Lince's own compositor, so the windows it opens open inside Lince).
    pub env: Vec<(String, String)>,
    /// The nice value of its two threads (`05n` §7 ranks pseudo-terminal readers normal);
    /// `None`: the caller's.
    pub nice: Option<i32>,
}

impl Program {
    fn command(&self) -> PtyCommand {
        self.command_without(&crate::launch::driver_vars())
    }

    /// The program's command, with the variables `drop` removed from what it inherits before the
    /// session's own are set (the Stage's GPU driver settings: render's DR-79, main's one-off for
    /// the Program).
    fn command_without(&self, drop: &[std::ffi::OsString]) -> PtyCommand {
        let mut command = match &self.command {
            Some(line) => PtyCommand::shell_command(line, self.cols, self.rows),
            None => PtyCommand::shell(self.cols, self.rows),
        };
        if let Some(cwd) = &self.cwd {
            command.cwd = Some(cwd.clone());
        }
        for name in drop {
            command.env.push((name.clone(), None));
        }
        for (name, value) in &self.env {
            command.set_env(name, value);
        }
        command
    }
}

/// Gives the session whose meeting point is `io` its program. Returns at once: the program starts
/// on the reader thread, so the caller (Content's thread, perhaps) never waits for it. A program
/// that cannot start says why in the terminal and ends the session with exit code 127 (not found)
/// or 126. The handle is the reader's: joining it waits until the program has ended and been
/// reaped (its exit code as a shell reports it); dropping it leaves both threads to end with the
/// program or the session.
///
/// # Errors
/// The reader thread could not be created.
pub fn start(io: Arc<SessionIo>, program: Program) -> io::Result<JoinHandle<Option<i32>>> {
    std::thread::Builder::new()
        .name("term-reader".into())
        .stack_size(256 * 1024)
        .spawn(move || run(io, program))
}

fn run(io: Arc<SessionIo>, program: Program) -> Option<i32> {
    if let Some(nice) = program.nice {
        let _ = rustix::process::setpriority_process(None, nice);
    }
    let command = program.command();
    let pty = match Pty::spawn(&command) {
        Ok(pty) => Arc::new(pty),
        Err(error) => {
            let code = if error.kind() == io::ErrorKind::NotFound {
                127
            } else {
                126
            };
            let mut what = command.program.to_string_lossy().into_owned();
            if let Some(cwd) = &command.cwd {
                what = format!("{what} in {}", cwd.display());
            }
            let _ = io.write_output(
                format!("\x1b[31m[could not start {what}: {error}]\x1b[0m").as_bytes(),
            );
            io.exited(code);
            io.close();
            return Some(code);
        }
    };
    let writer = {
        let (io, pty) = (io.clone(), pty.clone());
        std::thread::Builder::new()
            .name("term-writer".into())
            .stack_size(64 * 1024)
            .spawn(move || write_input(&io, &pty))
    };
    if writer.is_err() {
        io.close();
        pty.cancel();
    }
    read_output(&io, &pty)
}

/// What a hand-over of output found.
enum Flow {
    /// The terminal has nothing more for now.
    Drained,
    /// No process has the terminal open any more.
    HungUp,
    /// The session is closed.
    Closed,
}

/// The reader: the program's output to the emulator until the program ends or the session closes.
fn read_output(io: &SessionIo, pty: &Pty) -> Option<i32> {
    let mut buf = vec![0u8; READ_BYTES];
    let mut open = true;
    loop {
        let Ok(ready) = pty.wait(open) else {
            return end(io, pty);
        };
        if ready.output {
            match pass_output(io, pty, &mut buf) {
                Flow::Closed => return end(io, pty),
                Flow::HungUp => open = false,
                Flow::Drained => {}
            }
        }
        if ready.cancelled {
            return end(io, pty);
        }
        if ready.exited {
            if open && matches!(pass_output(io, pty, &mut buf), Flow::Closed) {
                return end(io, pty);
            }
            let code = pty.try_wait().ok().flatten().unwrap_or(-1);
            io.exited(code);
            io.close();
            return Some(code);
        }
    }
}

/// Hands what the program wrote to the emulator, gathering up to [`READ_BYTES`] per hand-over
/// while the terminal has more. Blocks while the emulator is behind (the backpressure).
fn pass_output(io: &SessionIo, pty: &Pty, buf: &mut [u8]) -> Flow {
    loop {
        let mut filled = 0;
        let mut flow = None;
        while filled < buf.len() {
            match pty.read(&mut buf[filled..]) {
                Ok(0) => {
                    flow = Some(Flow::HungUp);
                    break;
                }
                Ok(n) => filled += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    flow = Some(Flow::Drained);
                    break;
                }
                Err(_) => {
                    flow = Some(Flow::HungUp);
                    break;
                }
            }
        }
        if filled > 0 && !io.write_output(&buf[..filled]) {
            return Flow::Closed;
        }
        if let Some(flow) = flow {
            return flow;
        }
    }
}

/// The session closed: the program is hung up, killed if it lingers, and reaped.
fn end(io: &SessionIo, pty: &Pty) -> Option<i32> {
    io.close();
    pty.hang_up();
    let code = match pty.wait_exit(HANG_UP_GRACE) {
        Ok(Some(code)) => Some(code),
        _ => {
            pty.kill();
            pty.wait_exit(Duration::from_secs(5)).ok().flatten()
        }
    };
    if let Some(code) = code {
        io.exited(code);
    }
    code
}

/// The writer: keys, pastes and size changes to the terminal until the session closes.
fn write_input(io: &SessionIo, pty: &Pty) {
    let mut pending: Vec<u8> = Vec::new();
    let mut at = 0;
    loop {
        let wait = if at < pending.len() {
            Some(Duration::ZERO)
        } else {
            None
        };
        match io.wait_input(wait) {
            SessionEvent::Input(bytes) => {
                if at == pending.len() {
                    pending = bytes;
                    at = 0;
                } else {
                    let room = MAX_INPUT.saturating_sub(pending.len() - at);
                    pending.extend_from_slice(&bytes[..bytes.len().min(room)]);
                }
            }
            SessionEvent::Resize { cols, rows } => {
                let _ = pty.resize(cols, rows);
            }
            SessionEvent::Close => {
                pty.cancel();
                return;
            }
            SessionEvent::Timeout => {}
        }
        while at < pending.len() {
            match pty.write(&pending[at..]) {
                Ok(n) => at += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    let _ = pty.wait_writable(STUCK_INPUT);
                    break;
                }
                Err(_) => at = pending.len(),
            }
        }
        if at == pending.len() && pending.capacity() > 64 * 1024 {
            pending = Vec::new();
            at = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Program, start};
    use lince_components::terminal::Session;
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    /// The program's exit code, once it has ended and its reader is done.
    fn ended(reader: JoinHandle<Option<i32>>) -> Option<i32> {
        reader.join().ok().flatten()
    }

    /// The grid's rows, trimmed.
    fn screen(session: &Session) -> Vec<String> {
        session.shared.read(|g| {
            (0..g.rows())
                .map(|r| {
                    g.row(r)
                        .iter()
                        .map(|c| c.ch)
                        .collect::<String>()
                        .trim_end()
                        .to_string()
                })
                .collect()
        })
    }

    /// Waits (at most 10 s) until the grid shows `text`.
    fn shows(session: &Session, text: &str) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if screen(session).iter().any(|row| row.contains(text)) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    fn sh(command: &str, cols: u16, rows: u16) -> Program {
        Program {
            command: Some(command.into()),
            cols,
            rows,
            ..Program::default()
        }
    }

    #[test]
    fn a_program_writes_the_grid_and_its_exit_is_shown_after_its_output() {
        let session = Session::new(60, 6);
        let running = start(
            session.io(),
            sh("printf 'hello from %s\\n' \"$X\"; exit 3", 60, 6),
        )
        .expect("start");
        assert_eq!(ended(running), Some(3));
        assert_eq!(session.exit_code(), Some(3));
        assert!(
            shows(&session, "[process exited with code 3]"),
            "{:?}",
            screen(&session)
        );
        let rows = screen(&session);
        let hello = rows
            .iter()
            .position(|r| r.contains("hello from"))
            .expect("the output");
        let notice = rows
            .iter()
            .position(|r| r.contains("[process exited"))
            .expect("the notice");
        assert!(hello < notice, "{rows:?}");
    }

    #[test]
    fn variables_and_the_directory_reach_the_program() {
        let session = Session::new(80, 6);
        let dir = tempfile::tempdir().expect("dir");
        let mut program = sh("echo \"$X in $(pwd)\"", 80, 6);
        program.env = vec![("X".into(), "x1".into())];
        program.cwd = Some(dir.path().to_path_buf());
        assert_eq!(ended(start(session.io(), program).expect("start")), Some(0));
        let expected = format!("x1 in {}", dir.path().display());
        assert!(shows(&session, &expected), "{:?}", screen(&session));
    }

    /// The Stage's GPU driver settings never reach a session's program (render's DR-79, main's
    /// one-off): a variable dropped is unset for the program although this process has it
    /// (`HOME` stands in for `ANV_DEBUG`, which a test binary cannot set while its threads run),
    /// and one the session sets itself still wins.
    #[test]
    fn the_stages_driver_variables_stay_out_of_a_sessions_program() {
        use transport::terminal::pty::Pty;
        assert!(
            std::env::var_os("HOME").is_some(),
            "the test process has HOME"
        );
        let output = |program: &Program| -> String {
            let pty = Pty::spawn(&program.command_without(&["HOME".into()]))
                .expect("a program on a pseudo-terminal");
            assert_eq!(
                pty.wait_exit(Duration::from_secs(10)).expect("waited"),
                Some(0)
            );
            let (mut out, mut buf) = (Vec::new(), [0u8; 4096]);
            while let Ok(n @ 1..) = pty.read(&mut buf) {
                out.extend_from_slice(&buf[..n]);
            }
            String::from_utf8_lossy(&out).into_owned()
        };
        let seen = output(&sh("echo \"home:${HOME-unset}\"", 80, 4));
        assert!(seen.contains("home:unset"), "{seen:?}");
        let mut own = sh("echo \"home:${HOME-unset}\"", 80, 4);
        own.env = vec![("HOME".into(), "/session".into())];
        let seen = output(&own);
        assert!(seen.contains("home:/session"), "{seen:?}");
    }

    #[test]
    fn a_resize_reaches_the_program() {
        let session = Session::new(40, 5);
        let running = start(session.io(), sh("sleep 0.5; stty size", 40, 5)).expect("start");
        session.resize(50, 7);
        assert_eq!(ended(running), Some(0));
        assert!(shows(&session, "7 50"), "{:?}", screen(&session));
    }

    #[test]
    fn closing_the_session_hangs_up_its_program() {
        let session = Session::new(40, 5);
        let running = start(session.io(), sh("echo started; sleep 30", 40, 5)).expect("start");
        assert!(shows(&session, "started"));
        let closed = Instant::now();
        drop(session);
        assert_eq!(ended(running), Some(128 + 1), "SIGHUP ends it");
        assert!(
            closed.elapsed() < Duration::from_secs(2),
            "{:?}",
            closed.elapsed()
        );
    }

    #[test]
    fn a_program_that_cannot_start_says_why() {
        let session = Session::new(80, 5);
        let program = Program {
            cwd: Some("/nonexistent/lince-dir".into()),
            cols: 80,
            rows: 5,
            ..Program::default()
        };
        assert_eq!(
            ended(start(session.io(), program).expect("start")),
            Some(127)
        );
        assert!(
            shows(&session, "[could not start"),
            "{:?}",
            screen(&session)
        );
        assert!(
            shows(&session, "[process exited with code 127]"),
            "{:?}",
            screen(&session)
        );
    }

    #[test]
    fn keys_reach_the_program_and_its_echo_the_grid() {
        let session = Session::new(60, 6);
        let running =
            start(session.io(), sh("read line; echo \"got $line\"", 60, 6)).expect("start");
        session.send(b"typed\r");
        assert_eq!(ended(running), Some(0));
        assert!(shows(&session, "got typed"), "{:?}", screen(&session));
    }

    /// A figure from the environment, or `default`.
    #[cfg(feature = "measure")]
    fn knob(name: &str, default: usize) -> usize {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    }

    #[cfg(feature = "measure")]
    fn cursor(session: &Session) -> (u16, u16) {
        session.shared.read(|g| g.cursor)
    }

    /// Polls `f` (yielding between polls) until it holds or `limit` passes.
    #[cfg(feature = "measure")]
    fn poll_until(mut f: impl FnMut() -> bool, limit: Duration) -> bool {
        let started = Instant::now();
        while started.elapsed() < limit {
            if f() {
                return true;
            }
            std::thread::yield_now();
        }
        false
    }

    /// p50, p95, max, mean in ms.
    #[cfg(feature = "measure")]
    fn summary(samples: &mut [Duration]) -> (f64, f64, f64, f64) {
        samples.sort_unstable();
        let ms = |d: Duration| d.as_secs_f64() * 1e3;
        let at = |q: f64| ms(samples[((samples.len() - 1) as f64 * q).round() as usize]);
        let mean = samples.iter().map(|d| ms(*d)).sum::<f64>() / samples.len() as f64;
        (at(0.5), at(0.95), ms(samples[samples.len() - 1]), mean)
    }

    /// A field of /proc/self/status, in KiB.
    #[cfg(feature = "measure")]
    fn status_kib(field: &str) -> u64 {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with(field))
                    .and_then(|l| l.split_whitespace().nth(1))
                    .and_then(|v| v.parse().ok())
            })
            .unwrap_or(0)
    }

    /// The latency from a key to its echo in the grid: the key enters through the session's input
    /// path (`Session::send`, the key handler's), the writer wakes and writes it to the terminal,
    /// the terminal echoes it (`cat` in canonical mode: the line discipline echoes), the reader
    /// hands it to the emulator, which writes the grid; the measuring thread polls the grid's
    /// cursor. Paced at 33 ms (fast typing) and back to back. Run:
    /// `lince-interface-<hash> --ignored --nocapture --test-threads=1 adapter::terminal::tests::key_to_echo`.
    #[cfg(feature = "measure")]
    #[test]
    #[ignore = "a measurement (`--features measure`)"]
    fn key_to_echo_latency() {
        let (rounds, keys) = (knob("LINCE_TERM_ROUNDS", 3), knob("LINCE_TERM_KEYS", 300));
        for round in 1..=rounds {
            let session = Session::new(200, 50);
            let running = start(session.io(), sh("exec cat", 200, 50)).expect("start");
            std::thread::sleep(Duration::from_millis(300));
            for (mode, gap) in [
                ("paced 33 ms", Duration::from_millis(33)),
                ("back to back", Duration::ZERO),
            ] {
                let mut samples = Vec::with_capacity(keys);
                for i in 0..keys {
                    if i % 150 == 149 {
                        let row = cursor(&session).0;
                        session.send(b"\r");
                        assert!(
                            poll_until(|| cursor(&session).0 != row, Duration::from_secs(2)),
                            "no new line"
                        );
                        std::thread::sleep(Duration::from_millis(50));
                        continue;
                    }
                    let before = cursor(&session);
                    let sent = Instant::now();
                    session.send(&[b'a' + (i % 26) as u8]);
                    assert!(
                        poll_until(|| cursor(&session) != before, Duration::from_secs(2)),
                        "no echo"
                    );
                    samples.push(sent.elapsed());
                    if !gap.is_zero() {
                        std::thread::sleep(gap);
                    }
                }
                let (p50, p95, max, mean) = summary(&mut samples);
                println!(
                    "echo round {round} {mode:12}: {} keys, p50 {p50:.3} ms, p95 {p95:.3} ms, max {max:.3} ms, mean {mean:.3} ms",
                    samples.len()
                );
            }
            drop(session);
            let _ = ended(running);
        }
    }

    /// `seq 1 1000000` (6.9 MB; 7.9 MB through the terminal, each line ending in CR LF) from the
    /// program to a parsed grid: the time until the program has ended with all its output handed
    /// over, until the grid shows the exit notice (everything parsed), and the process's peak
    /// resident memory over the flood against its resident memory before (`VmHWM` reset through
    /// `clear_refs`). Run alone (`--test-threads=1`): other tests' memory would count.
    #[cfg(feature = "measure")]
    #[test]
    #[ignore = "a measurement (`--features measure`)"]
    fn flood_throughput_and_bounded_memory() {
        const BYTES: f64 = 7_888_896.0;
        for round in 1..=knob("LINCE_TERM_ROUNDS", 3) {
            let session = Session::new(80, 24);
            std::thread::sleep(Duration::from_millis(100));
            let _ = std::fs::write("/proc/self/clear_refs", "5");
            let before = status_kib("VmRSS");
            let started = Instant::now();
            let running = start(session.io(), sh("seq 1 1000000", 80, 24)).expect("start");
            assert_eq!(ended(running), Some(0));
            let handed = started.elapsed();
            let shown = poll_until(
                || {
                    screen(&session)
                        .iter()
                        .any(|r| r.contains("[process exited with code 0]"))
                },
                Duration::from_secs(60),
            );
            let parsed = started.elapsed();
            assert!(shown, "{:?}", screen(&session));
            let peak = status_kib("VmHWM").saturating_sub(before);
            let rows = screen(&session);
            assert!(rows.iter().any(|r| r == "1000000"), "{rows:?}");
            println!(
                "flood round {round}: program ended and handed over {:.1} ms, all parsed {:.1} ms = {:.1} MB/s ({:.2} M lines/s); peak resident growth {peak} KiB",
                handed.as_secs_f64() * 1e3,
                parsed.as_secs_f64() * 1e3,
                BYTES / parsed.as_secs_f64() / 1e6,
                1.0 / parsed.as_secs_f64(),
            );
        }
    }

    /// One thread's (or process's) context switches and time on a CPU (ns).
    #[cfg(feature = "measure")]
    fn switches_and_cpu(dir: &str) -> (u64, u64) {
        let status = std::fs::read_to_string(format!("{dir}/status")).unwrap_or_default();
        let field = |name: &str| {
            status
                .lines()
                .find(|l| l.starts_with(name))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0)
        };
        let cpu = std::fs::read_to_string(format!("{dir}/schedstat"))
            .ok()
            .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse().ok()))
            .unwrap_or(0);
        (
            field("voluntary_ctxt_switches:") + field("nonvoluntary_ctxt_switches:"),
            cpu,
        )
    }

    /// Per kind: (count, context switches, CPU ns) of this process's threads by name, and of its
    /// child processes (the shells).
    #[cfg(feature = "measure")]
    fn idle_sample() -> std::collections::BTreeMap<String, (usize, u64, u64)> {
        let mut out: std::collections::BTreeMap<String, (usize, u64, u64)> =
            std::collections::BTreeMap::new();
        for (tid, name, _) in crate::priority::threads() {
            if matches!(
                name.as_str(),
                "term-reader" | "term-writer" | "terminal-emulat"
            ) {
                let (s, c) = switches_and_cpu(&format!("/proc/self/task/{tid}"));
                let e = out.entry(name).or_default();
                *e = (e.0 + 1, e.1 + s, e.2 + c);
            }
        }
        let me = std::process::id().to_string();
        for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let path = entry.path();
            let stat = std::fs::read_to_string(path.join("stat")).unwrap_or_default();
            let Some(after) = stat.rfind(')').map(|b| &stat[b + 1..]) else {
                continue;
            };
            if after.split_whitespace().nth(1) == Some(me.as_str()) {
                let (s, c) = switches_and_cpu(&path.to_string_lossy());
                let e = out.entry("shells".into()).or_default();
                *e = (e.0 + 1, e.1 + s, e.2 + c);
            }
        }
        out
    }

    /// Ten terminals with the user's interactive shell at its prompt: wake-ups per second and CPU
    /// of the adapter's threads, Content's emulator threads and the shells themselves, over a
    /// window after they settle.
    #[cfg(feature = "measure")]
    #[test]
    #[ignore = "a measurement (`--features measure`)"]
    fn idle_terminals_do_not_wake() {
        let (count, secs) = (
            knob("LINCE_TERM_IDLE", 10),
            knob("LINCE_TERM_IDLE_SECS", 10) as u64,
        );
        let sessions: Vec<Session> = (0..count).map(|_| Session::new(80, 24)).collect();
        let running: Vec<_> = sessions
            .iter()
            .map(|s| {
                start(
                    s.io(),
                    Program {
                        cols: 80,
                        rows: 24,
                        ..Program::default()
                    },
                )
                .expect("start")
            })
            .collect();
        for s in &sessions {
            assert!(
                poll_until(
                    || screen(s).iter().any(|r| !r.is_empty()),
                    Duration::from_secs(10)
                ),
                "a prompt"
            );
        }
        std::thread::sleep(Duration::from_secs(3));
        let a = idle_sample();
        std::thread::sleep(Duration::from_secs(secs));
        let b = idle_sample();
        for (kind, (n, s1, c1)) in &b {
            let (_, s0, c0) = a.get(kind).copied().unwrap_or_default();
            println!(
                "idle {count} terminals, {secs} s: {kind:16} ×{n:2}: {:.2} wake-ups/s in all, CPU {:.4} % of one core",
                s1.saturating_sub(s0) as f64 / secs as f64,
                c1.saturating_sub(c0) as f64 / (secs as f64 * 1e9) * 100.0,
            );
        }
        drop(sessions);
        for r in running {
            let _ = ended(r);
        }
    }
}
