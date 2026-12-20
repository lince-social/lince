//! Icarus and native captures. Preserve hierarchy, aliases, four-state
//! buses and the declared tick. Never truncate picoseconds to kernel time.
use super::VcdLimits;
use crate::hdl::sv::{
    Word,
    pixels::{Report, Track},
};
use std::collections::BTreeMap;

#[derive(Debug, Default)]
pub struct Capture {
    pub tick_fs: u64,
    pub until: u64,
    pub tracks: BTreeMap<String, Vec<(u64, Word)>>,
}
impl Capture {
    /// Last delta at or before the exact integer-nanosecond query.
    pub fn at(&self, path: &str, ns: u64) -> Option<Word> {
        let events = self.tracks.get(path)?;
        let i = events.partition_point(|(at, _)| {
            u128::from(*at) * u128::from(self.tick_fs) <= u128::from(ns) * 1_000_000
        });
        events.get(i.checked_sub(1)?).map(|(_, v)| *v)
    }
    pub fn at_tick(&self, path: &str, tick: u64) -> Option<Word> {
        let events = self.tracks.get(path)?;
        events
            .get(events.partition_point(|(t, _)| *t <= tick).checked_sub(1)?)
            .map(|(_, v)| *v)
    }
}
fn scale(text: &str) -> Result<u64, String> {
    let i = text
        .find(|c: char| !c.is_ascii_digit())
        .ok_or("No VCD time unit.")?;
    let n = match &text[..i] {
        "1" => 1,
        "10" => 10,
        "100" => 100,
        _ => return Err("Invalid VCD tick multiple.".into()),
    };
    let fs: u64 = match &text[i..] {
        "fs" => 1,
        "ps" => 1_000,
        "ns" => 1_000_000,
        "us" => 1_000_000_000,
        "ms" => 1_000_000_000_000,
        "s" => 1_000_000_000_000_000,
        _ => return Err("Unsupported VCD timescale.".into()),
    };
    Ok(fs * n)
}
fn bus(digits: &str, n: u8) -> Result<Word, String> {
    if digits.is_empty()
        || digits.len() > n as usize
        || !digits.bytes().all(|b| b"01xXzZ".contains(&b))
    {
        return Err("Invalid VCD bus width or digit.".into());
    }
    let mut w = Word::unsigned(n, 0);
    if matches!(digits.as_bytes()[0], b'x' | b'X') {
        w.x = u64::MAX
    }
    if matches!(digits.as_bytes()[0], b'z' | b'Z') {
        w.z = u64::MAX
    }
    for b in digits.as_bytes() {
        w.bits = (w.bits << 1) | u64::from(*b == b'1');
        w.x = (w.x << 1) | u64::from(matches!(*b, b'x' | b'X'));
        w.z = (w.z << 1) | u64::from(matches!(*b, b'z' | b'Z'))
    }
    Ok(w.resized(n))
}
pub fn read(bytes: &[u8], limit: VcdLimits) -> Result<Capture, String> {
    if bytes.len() > limit.max_bytes {
        return Err("VCD exceeds the byte budget.".into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "VCD must be UTF-8.")?;
    let mut words = text.split_ascii_whitespace();
    let mut c = Capture::default();
    let mut ids = BTreeMap::<&str, (u8, Vec<String>)>::new();
    let mut path: Vec<&str> = Vec::new();
    let mut count = 0;
    let mut ready = false;
    let mut dump = false;
    while let Some(t) = words.next() {
        if t.starts_with('$') {
            if t == "$end" && dump {
                dump = false;
                continue;
            }
            if matches!(t, "$dumpvars" | "$dumpall" | "$dumpon" | "$dumpoff") && ready && !dump {
                dump = true;
                continue;
            }
            let mut args = Vec::new();
            loop {
                let arg = words.next().ok_or("Unterminated VCD declaration.")?;
                if arg == "$end" {
                    break;
                }
                if args.len() > 1024 || arg.len() > 4096 {
                    return Err("VCD declaration too long.".into());
                }
                args.push(arg)
            }
            match t {
                "$version" | "$comment" | "$date" => (),
                "$timescale" if !ready && c.tick_fs == 0 => c.tick_fs = scale(&args.concat())?,
                "$scope"
                    if !ready && path.len() < 32 && args.len() == 2 && args[1].len() <= 256 =>
                {
                    path.push(args[1])
                }
                "$upscope" if !ready && args.is_empty() => {
                    path.pop().ok_or("Unbalanced VCD scope.")?;
                }
                "$var" if !ready && (4..=5).contains(&args.len()) => {
                    if !matches!(
                        args[0],
                        "reg"
                            | "wire"
                            | "logic"
                            | "integer"
                            | "tri"
                            | "parameter"
                            | "supply0"
                            | "supply1"
                            | "time"
                    ) {
                        return Err(format!("Unsupported VCD type {}.", args[0]));
                    }
                    let n = args[1]
                        .parse::<u8>()
                        .ok()
                        .filter(|n| (1..=64).contains(n))
                        .ok_or("Use 1–64 bits per VCD variable.")?;
                    let name = path
                        .iter()
                        .copied()
                        .chain([args[3].strip_prefix('\\').unwrap_or(args[3])])
                        .collect::<Vec<_>>()
                        .join(".");
                    if name.len() > 512
                        || c.tracks.len() >= limit.max_signals
                        || c.tracks.insert(name.clone(), vec![]).is_some()
                    {
                        return Err(format!("Duplicate or excessive VCD declaration {name}."));
                    }
                    let (width, names) = ids.entry(args[2]).or_insert((n, vec![]));
                    if *width != n {
                        return Err("VCD aliases have different bus widths.".into());
                    }
                    names.push(name)
                }
                "$enddefinitions"
                    if !ready && path.is_empty() && c.tick_fs > 0 && !ids.is_empty() =>
                {
                    ready = true
                }
                _ => return Err(format!("Unsupported or misplaced VCD declaration {t}.")),
            }
            continue;
        }
        if !ready {
            return Err("VCD value before complete declarations.".into());
        }
        if let Some(at) = t.strip_prefix('#') {
            if dump {
                return Err("Unclosed VCD dump.".into());
            }
            c.until = at
                .parse::<u64>()
                .ok()
                .filter(|n| *n >= c.until)
                .ok_or("Invalid or decreasing VCD timestamp.")?;
            continue;
        }
        let (digits, id) = match t.as_bytes()[0] {
            b'b' | b'B' => (&t[1..], words.next().ok_or("Missing bus code.")?),
            b'0' | b'1' | b'x' | b'X' | b'z' | b'Z' => (
                &t[..1],
                if t.len() > 1 {
                    &t[1..]
                } else {
                    words.next().ok_or("Missing bit code.")?
                },
            ),
            _ => return Err(format!("Unsupported VCD value {t}.")),
        };
        let (width, names) = ids
            .get(id)
            .ok_or_else(|| format!("Undeclared VCD identifier {id}."))?;
        let value = bus(digits, *width)?;
        count += names.len();
        if count > limit.max_changes {
            return Err("VCD exceeds the change budget.".into());
        }
        for name in names {
            c.tracks
                .get_mut(name)
                .ok_or("Missing VCD variable.")?
                .push((c.until, value))
        }
    }
    if !ready || dump || count == 0 {
        return Err("Incomplete VCD capture.".into());
    }
    Ok(c)
}
pub fn write(report: &Report, scope: &str) -> Result<Vec<u8>, String> {
    write_tracks(
        &report.tracks,
        &report.vectors.iter().map(|v| v.ns).collect::<Vec<_>>(),
        scope,
    )
}
pub fn write_tracks(tracks: &[Track], times: &[u64], scope: &str) -> Result<Vec<u8>, String> {
    use crate::hdl::sv::identifier;
    use std::fmt::Write;
    if !identifier(scope)
        || tracks.is_empty()
        || times.is_empty()
        || times.windows(2).any(|t| t[0] >= t[1])
    {
        return Err("Choose a module scope with distinct increasing sample times.".into());
    }
    let mut out = format!("$timescale 1ns $end\n$scope module {scope} $end\n");
    let mut names = BTreeMap::new();
    for (i, t) in tracks.iter().enumerate() {
        let mut path = t.signal.name.split('.').collect::<Vec<_>>();
        let local = path.pop().ok_or("Missing VCD name.")?;
        let memory = local.split_once('[').is_some_and(|(n, index)| {
            identifier(n)
                && index
                    .strip_suffix(']')
                    .is_some_and(|s| s.parse::<u16>().is_ok())
        });
        if (!identifier(local) && !memory)
            || path.iter().any(|p| !identifier(p))
            || !(1..=64).contains(&t.signal.width)
            || names
                .insert((path, local), (i, t.signal.width, memory))
                .is_some()
        {
            return Err("Invalid or duplicate VCD name or width.".into());
        }
    }
    let mut prior: Vec<&str> = vec![];
    for ((path, local), (i, width, memory)) in names {
        let same = prior.iter().zip(&path).take_while(|(a, b)| a == b).count();
        for _ in same..prior.len() {
            out.push_str("$upscope $end\n")
        }
        for part in &path[same..] {
            let _ = writeln!(out, "$scope module {part} $end");
        }
        let escape = if memory { "\\" } else { "" };
        let _ = writeln!(out, "$var wire {width} t{i} {escape}{local} $end");
        prior = path;
    }
    for _ in prior {
        out.push_str("$upscope $end\n")
    }
    out.push_str("$upscope $end\n$enddefinitions $end\n");
    for (i, ns) in times.iter().enumerate() {
        let _ = writeln!(out, "#{ns}");
        for (j, t) in tracks.iter().enumerate() {
            let value = t.sample(i).ok_or("Missing native sample.")?;
            if !value.bytes().all(|b| b"01xz".contains(&b)) {
                return Err("Invalid native sample.".into());
            }
            if i > 0 && t.sample(i - 1) == Some(value) {
                continue;
            }
            if t.signal.width == 1 {
                let _ = writeln!(out, "{value}t{j}");
            } else {
                let _ = writeln!(out, "b{value} t{j}");
            }
        }
        if out.len() > 32 * 1024 * 1024 {
            return Err("Reduce the native capture to 32 MiB.".into());
        }
    }
    Ok(out.into_bytes())
}
