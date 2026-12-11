//! GDB pipe transport: target remote | lince-firmware-debug IMAGE.elf BLAKE3
//! GPIO3 defaults low. Pass "high" as the third argument to drive it high.
use lince_laboratory::firmware_mcu::{self as m, Request};
use std::io::{self, Read, Write};
use std::process::ExitCode;

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}
fn byte(r: &mut impl Read) -> io::Result<u8> {
    let mut b = [0];
    r.read_exact(&mut b)?;
    Ok(b[0])
}
fn serve(args: Vec<String>) -> Result<(), String> {
    if !(2..=3).contains(&args.len()) || args.get(2).is_some_and(|v| v != "high" && v != "low") {
        return Err("expected IMAGE.elf BLAKE3 [high|low]".into());
    }
    let f = std::fs::File::open(&args[0]).map_err(|e| e.to_string())?;
    let mut image = Vec::new();
    f.take(262145)
        .read_to_end(&mut image)
        .map_err(|e| e.to_string())?;
    if image.len() > 262144 || m::image_hash(&image) != args[1] {
        return Err("ELF bound or digest mismatch".into());
    }
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut q = Request {
        image_hash: args[1].clone(),
        pin3: args.get(2).is_some_and(|v| v == "high"),
        instructions: 0,
    };
    let mut cpu = m::capture(dir.path(), &image, &q)?;
    let mut stops = std::collections::BTreeSet::new();
    let mut stopped = false;
    let input = io::stdin();
    let mut r = input.lock();
    let output = io::stdout();
    let mut out = output.lock();
    loop {
        let lead = match byte(&mut r) {
            Ok(x) => x,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e.to_string()),
        };
        if lead != b'$' {
            continue;
        }
        let mut body = Vec::new();
        loop {
            let b = byte(&mut r).map_err(|e| e.to_string())?;
            if b == b'#' {
                break;
            }
            if body.len() >= 4096 {
                return Err("GDB frame bound".into());
            }
            body.push(b);
        }
        let mut check = [0; 2];
        r.read_exact(&mut check).map_err(|e| e.to_string())?;
        let sum = body.iter().copied().fold(0u8, u8::wrapping_add);
        if std::str::from_utf8(&check)
            .ok()
            .and_then(|v| u8::from_str_radix(v, 16).ok())
            != Some(sum)
        {
            out.write_all(b"-")
                .and_then(|_| out.flush())
                .map_err(|e| e.to_string())?;
            continue;
        }
        out.write_all(b"+").map_err(|e| e.to_string())?;
        let cmd = std::str::from_utf8(&body).map_err(|e| e.to_string())?;
        let value = match cmd {
            "?" => "S05".into(),
            "qAttached" => "1".into(),
            "qC" => "QC1".into(),
            "qfThreadInfo" => "m1".into(),
            "qsThreadInfo" => "l".into(),
            "D" => "OK".into(),
            "k" => break,
            "g" => cpu
                .registers
                .iter()
                .copied()
                .chain([cpu.pc])
                .map(|n| hex(&n.to_le_bytes()))
                .collect(),
            s if s.starts_with("Z0,") || s.starts_with("z0,") => {
                let address = s[3..].split_once(',').and_then(|(pc, kind)| {
                    (kind == "4")
                        .then(|| u32::from_str_radix(pc, 16).ok())
                        .flatten()
                });
                match address {
                    Some(pc) if pc % 4 == 0 && m::code_bytes(&image, pc, 4).is_ok() => {
                        if s.starts_with('z') {
                            stops.remove(&pc);
                            "OK".into()
                        } else if stops.len() < 32 || stops.contains(&pc) {
                            stops.insert(pc);
                            "OK".into()
                        } else {
                            "E02".into()
                        }
                    }
                    _ => "E01".into(),
                }
            }
            "s" | "c" | "R00" => {
                q.instructions = match cmd {
                    "s" => (cpu.retired + 1).min(4096),
                    "c" => 4096,
                    _ => 0,
                };
                cpu = if cmd == "c" {
                    m::debug_continue(
                        dir.path(),
                        &image,
                        q.pin3,
                        stops.iter().copied().collect(),
                        (cpu.retired + u32::from(stopped)).min(4096),
                    )?
                } else {
                    m::capture(dir.path(), &image, &q)?
                };
                stopped = !cpu.halted && stops.contains(&cpu.pc);
                if cmd == "c" && !cpu.halted && !stopped {
                    "S18".into()
                } else {
                    "S05".into()
                }
            }
            s if s.starts_with("qSupported") => "PacketSize=1000".into(),
            s if s.starts_with('H') => "OK".into(),
            s if s.starts_with('p') => usize::from_str_radix(&s[1..], 16)
                .ok()
                .and_then(|n| {
                    if n == 32 {
                        Some(cpu.pc)
                    } else {
                        cpu.registers.get(n).copied()
                    }
                })
                .map(|v| hex(&v.to_le_bytes()))
                .unwrap_or_else(|| "E01".into()),
            s if s.starts_with('m') => s[1..]
                .split_once(',')
                .and_then(|(a, n)| {
                    Some((
                        u32::from_str_radix(a, 16).ok()?,
                        usize::from_str_radix(n, 16).ok()?,
                    ))
                })
                .and_then(|(a, n)| m::code_bytes(&image, a, n).ok())
                .map(|v| hex(&v))
                .unwrap_or_else(|| "E01".into()),
            _ => String::new(),
        };
        let sum = value.bytes().fold(0u8, u8::wrapping_add);
        write!(out, "${value}#{sum:02x}")
            .and_then(|_| out.flush())
            .map_err(|e| e.to_string())?;
        if cmd == "D" {
            break;
        }
    }
    Ok(())
}
fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|s| s == "bounded-worker") {
        return lince_worker::child::main_with(lince_laboratory::METHODS);
    }
    match serve(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
