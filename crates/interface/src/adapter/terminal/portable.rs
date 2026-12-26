use super::{Program, SessionEvent, SessionIo};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::io::{self, Read, Write};
use std::sync::Arc;

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        cols,
        rows,
        ..Default::default()
    }
}

pub(super) fn run(io: Arc<SessionIo>, program: Program) -> Option<i32> {
    let result = launch(io.clone(), program);
    let code = result.unwrap_or_else(|e| {
        let _ = io.write_output(format!("Could not start terminal: {e}\r\n").as_bytes());
        126
    });
    io.exited(code);
    io.close();
    Some(code)
}

fn launch(io: Arc<SessionIo>, program: Program) -> io::Result<i32> {
    #[cfg(windows)]
    let (shell, flag) = (
        std::env::var_os("COMSPEC").unwrap_or_else(|| "cmd.exe".into()),
        "/C",
    );
    #[cfg(unix)]
    let (shell, flag) = (
        std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into()),
        "-c",
    );
    let mut cmd = CommandBuilder::new(shell);
    if let Some(line) = program.command {
        cmd.args([flag, &line]);
    }
    if let Some(dir) = program.cwd {
        cmd.cwd(dir);
    }
    cmd.env("TERM", "xterm-256color");
    for (name, value) in program.env {
        cmd.env(name, value);
    }
    let pair = native_pty_system()
        .openpty(size(program.cols, program.rows))
        .map_err(io::Error::other)?;
    let mut reader = pair.master.try_clone_reader().map_err(io::Error::other)?;
    let mut writer = pair.master.take_writer().map_err(io::Error::other)?;
    let mut child = pair.slave.spawn_command(cmd).map_err(io::Error::other)?;
    drop(pair.slave);
    let mut killer = child.clone_killer();
    let input = io.clone();
    let master = pair.master;
    if let Err(e) = std::thread::Builder::new()
        .name("term-writer".into())
        .spawn(move || {
            loop {
                match input.wait_input(None) {
                    SessionEvent::Input(bytes) => {
                        if writer.write_all(&bytes).is_err() {
                            break;
                        }
                    }
                    SessionEvent::Resize { cols, rows } => {
                        let _ = master.resize(size(cols, rows));
                    }
                    SessionEvent::Close => break,
                    SessionEvent::Timeout => {}
                }
            }
            let _ = killer.kill();
        })
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }
    let mut bytes = vec![0; 65536];
    while let Ok(n @ 1..) = reader.read(&mut bytes) {
        if !io.write_output(&bytes[..n]) {
            let _ = child.kill();
            break;
        }
    }
    Ok(child.wait()?.exit_code() as i32)
}
