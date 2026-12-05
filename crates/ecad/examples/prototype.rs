//! Line-oriented stage 115 native bench. Its input and output are the current
//! streams; the program creates no files. The JSON command form uses the same
//! transaction as numeric terminal entry.
use lince_ecad::prototype::{Command, Jumper, Layout, Prototype, Seat, Tip, Undo, demo_document};
use lince_ecad::{Document, Id, Pin, Point, Result};
use std::io::{self, BufRead, Write};

const HELP: &str =
    "holes | nets | pin INSTANCE TERMINAL | seat INSTANCE TERMINAL HOLE QUARTER_TURNS
unseat INSTANCE | wire ID START END | move ID start|end HOLE | unplug ID
bend ID RRGGBB [X_NM Y_NM ...] | solder HOLE HOLE | desolder HOLE HOLE
json COMMAND_JSON | accept | cancel | undo | save | load SAVED_JSON | quit";

fn id(v: &str) -> Result<Id> {
    v.parse().map_err(|_| format!("invalid ID {v}"))
}
fn parse(line: &str) -> Result<Command> {
    if let Some(json) = line.strip_prefix("json ") {
        return serde_json::from_str(json).map_err(|e| e.to_string());
    }
    let tokens: Vec<_> = line.split_whitespace().collect();
    Ok(match tokens.as_slice() {
        ["seat", i, t, h, q] => Command::Seat {
            instance: id(i)?,
            pose: Seat {
                anchor_terminal: id(t)?,
                anchor_hole: h.to_string(),
                quarter_turns: q.parse().map_err(|_| "invalid quarter turns")?,
            },
        },
        ["unseat", i] => Command::Unseat { instance: id(i)? },
        ["wire", i, a, b] => Command::Attach {
            id: id(i)?,
            wire: Jumper {
                ends: [a.to_string(), b.to_string()],
                bends: vec![],
                rgb: [50, 100, 200],
            },
        },
        ["unplug", i] => Command::Detach { id: id(i)? },
        ["move", i, tip, h] => Command::Reconnect {
            id: id(i)?,
            tip: match *tip {
                "start" => Tip::Start,
                "end" => Tip::End,
                _ => return Err("select start or end".into()),
            },
            hole: h.to_string(),
        },
        ["solder" | "desolder", a, b] => Command::Solder {
            ends: [a.to_string(), b.to_string()],
            connected: tokens[0] == "solder",
        },
        ["bend", i, rgb, coords @ ..] => {
            if rgb.len() != 6
                || !rgb.bytes().all(|x| x.is_ascii_hexdigit())
                || coords.len() % 2 != 0
                || coords.len() > 256
            {
                return Err("expected RRGGBB and up to 128 coordinate pairs".into());
            }
            let rgb =
                std::array::from_fn(|n| u8::from_str_radix(&rgb[n * 2..n * 2 + 2], 16).unwrap());
            let mut bends = Vec::<Point>::new();
            for xy in coords.chunks_exact(2) {
                bends.push([
                    xy[0].parse().map_err(|_| "invalid x")?,
                    xy[1].parse().map_err(|_| "invalid y")?,
                ]);
            }
            Command::Reshape {
                id: id(i)?,
                bends,
                rgb,
            }
        }
        _ => return Err(HELP.into()),
    })
}
struct Bench {
    source: Document,
    prototype: Prototype,
    pending: Option<(u64, Command)>,
    undo: Option<Undo>,
}
impl Bench {
    fn line(&mut self, line: &str) -> Result<()> {
        let s = &self.source;
        match line {
            "help" => println!("{HELP}"),
            "holes" => {
                for (name, h) in Layout::bench().holes() {
                    println!("{name}  {}  {:?} nm", h.group, h.at);
                }
            }
            "nets" => {
                let t = self.prototype.topology(s)?;
                for (id, n) in t.nets {
                    let holes: Vec<_> = t
                        .hole_net
                        .iter()
                        .filter_map(|(h, &net)| (net == id).then_some(h.as_str()))
                        .collect();
                    println!("{}  {}  {:?}  {:?}", id, n.name, holes, n.pins);
                }
                for (id, w) in self.prototype.jumpers() {
                    println!(
                        "jumper {id}  {:?}  {:?} nm  RGB {:?}",
                        w.ends, w.bends, w.rgb
                    );
                }
            }
            "cancel" => {
                self.pending = None;
                println!("Draft discarded");
            }
            "accept" => {
                let (rev, cmd) = self.pending.as_ref().ok_or("no pending edit")?;
                self.undo = Some(self.prototype.accept(s, *rev, cmd)?);
                self.pending = None;
                println!("Accepted revision {}", self.prototype.revision());
            }
            "undo" => {
                self.prototype
                    .undo(s, self.undo.as_ref().ok_or("no edit to undo")?)?;
                self.pending = None;
                self.undo = None;
                println!("Restored at revision {}", self.prototype.revision());
            }
            "save" => println!(
                "{}",
                String::from_utf8(self.prototype.save()?).map_err(|e| e.to_string())?
            ),
            _ if line.starts_with("load ") => {
                self.prototype = Prototype::reopen(s, line[5..].as_bytes())?;
                self.pending = None;
                self.undo = None;
                println!("Opened revision {}", self.prototype.revision());
            }
            _ if line.starts_with("pin ") => {
                let fields: Vec<_> = line.split_whitespace().collect();
                let ["pin", i, t] = fields.as_slice() else {
                    return Err("pin INSTANCE TERMINAL".into());
                };
                let pin = Pin {
                    instance: id(i)?,
                    terminal: id(t)?,
                };
                let selected = s.design().select(pin).ok_or("unknown terminal")?;
                let topology = self.prototype.topology(s)?;
                let hole = topology.pin_hole.get(&pin);
                println!(
                    "Symbol {} · terminal {} · occurrence {} · pad {} · model {:?} · intended net {:?} · hole {:?} · realized net {:?}",
                    selected.symbol_pin,
                    pin.terminal,
                    pin.instance,
                    selected.footprint_pad,
                    selected.model_pin,
                    selected.net,
                    hole,
                    hole.map(|h| topology.hole_net[h])
                );
            }
            _ => {
                self.pending = None;
                let cmd = parse(line)?;
                let rev = self.prototype.revision();
                self.pending = Some((rev, cmd));
                let cmd = &self.pending.as_ref().unwrap().1;
                let preview = self.prototype.preview(s, rev, cmd)?;
                println!(
                    "Preview {cmd:?} · revision {} · {} realized nets",
                    preview.topology.revision,
                    preview.topology.nets.len()
                );
                for (pin, old, new) in preview.changes {
                    println!("{}:{}  {:?} → {:?}", pin.instance, pin.terminal, old, new);
                }
                println!("Enter accept or cancel");
            }
        }
        Ok(())
    }
}
fn main() -> Result<()> {
    let source = demo_document()?;
    let prototype = Prototype::new(1, &source);
    let mut bench = Bench {
        source,
        prototype,
        pending: None,
        undo: None,
    };
    println!("Prototype bench · two DIP4 packages (instances 1, 2; terminals 11–14)\n{HELP}");
    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        let line = line.trim();
        if line == "quit" {
            break;
        }
        if line.is_empty() {
            continue;
        }
        if let Err(e) = bench.line(line) {
            println!("Edit or query refused: {e}")
        }
        io::stdout().flush().map_err(|e| e.to_string())?;
    }
    Ok(())
}
