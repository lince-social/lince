//! The rig's and the bind's text form: one record per line, numbers in their shortest exact
//! form, so reading a text back gives the same bits and the same revision. Reading is bounded
//! before anything is allocated per line (the counts of [`super::bind`]); what it reads is
//! validated by the caller against a rig ([`super::Bind::validate`]).
//!
//! ```text
//! lince-rig 1
//! joint NAME PARENT|- tx ty tz qx qy qz qw
//!
//! lince-bind 1
//! rig REVISION
//! topology REVISION
//! v x y z
//! t a b c
//! ib tx ty tz qx qy qz qw          (one per joint, in joint order)
//! w joint:weight …                  (one per vertex, nonzero weights only)
//! morph NAME -|joint ax ay az full
//! d vertex dx dy dz                 (offsets of the morph above)
//! attach NAME joint radius tx ty tz qx qy qz qw
//! ```

use std::fmt::{self, Write};

use super::Revision;
use super::bind::{
    Attachment, Bind, Driver, Influence, Influences, MAX_ATTACHMENTS, MAX_INFLUENCES, MAX_MORPHS,
    MAX_TRIANGLES, MAX_VERTICES, Morph, Surface,
};
use super::rig::{Joint, MAX_JOINTS, Rig, Xform};
use crate::math::{Quat, Vec3};

/// The longest text read, in bytes.
pub const MAX_TEXT: usize = 256 << 20;
const RIG_HEAD: &str = "lince-rig 1";
const BIND_HEAD: &str = "lince-bind 1";

/// Why a text could not be read: its line (from 1) and the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextError {
    pub line: usize,
    pub why: &'static str,
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.why)
    }
}

impl std::error::Error for TextError {}

fn put(out: &mut String, xs: &[f32]) {
    for x in xs {
        let _ = write!(out, " {x}");
    }
}

fn put_xform(out: &mut String, x: &Xform) {
    let t = x.translation;
    let r = x.rotation;
    put(out, &[t.x, t.y, t.z, r.x, r.y, r.z, r.w]);
}

/// The rig as text.
pub fn rig(rig: &Rig) -> String {
    let mut out = String::from(RIG_HEAD);
    out.push('\n');
    for j in &rig.joints {
        let _ = write!(out, "joint {} ", j.name);
        match j.parent {
            Some(p) => {
                let _ = write!(out, "{p}");
            }
            None => out.push('-'),
        }
        put_xform(&mut out, &j.rest);
        out.push('\n');
    }
    out
}

/// The bind as text.
pub fn bind(bind: &Bind) -> String {
    let mut out = String::from(BIND_HEAD);
    out.push('\n');
    let _ = writeln!(out, "rig {}", bind.rig);
    let _ = writeln!(out, "topology {}", bind.topology);
    for p in &bind.reference.positions {
        out.push('v');
        put(&mut out, &[p.x, p.y, p.z]);
        out.push('\n');
    }
    for t in &bind.reference.triangles {
        let _ = writeln!(out, "t {} {} {}", t[0], t[1], t[2]);
    }
    for x in &bind.inverse_bind {
        out.push_str("ib");
        put_xform(&mut out, x);
        out.push('\n');
    }
    for inf in &bind.influences {
        out.push('w');
        for x in inf.iter().filter(|x| x.weight > 0.0) {
            let _ = write!(out, " {}:{}", x.joint, x.weight);
        }
        out.push('\n');
    }
    for m in &bind.morphs {
        let _ = write!(out, "morph {}", m.name);
        match &m.driver {
            None => out.push_str(" -"),
            Some(d) => {
                let _ = write!(out, " {}", d.joint);
                put(&mut out, &[d.axis.x, d.axis.y, d.axis.z, d.full_at]);
            }
        }
        out.push('\n');
        for (i, d) in &m.deltas {
            let _ = write!(out, "d {i}");
            put(&mut out, &[d.x, d.y, d.z]);
            out.push('\n');
        }
    }
    for a in &bind.attachments {
        let _ = write!(out, "attach {} {}", a.name, a.joint);
        put(&mut out, &[a.radius]);
        put_xform(&mut out, &a.offset);
        out.push('\n');
    }
    out
}

/// The words of one line, with its number for errors.
struct Line<'a> {
    n: usize,
    words: std::str::SplitWhitespace<'a>,
}

impl<'a> Line<'a> {
    fn err(&self, why: &'static str) -> TextError {
        TextError { line: self.n, why }
    }

    fn word(&mut self) -> Result<&'a str, TextError> {
        self.words.next().ok_or(TextError {
            line: self.n,
            why: "a field is missing",
        })
    }

    fn f32(&mut self) -> Result<f32, TextError> {
        let w = self.word()?;
        w.parse::<f32>()
            .map_err(|_| self.err("a number is not readable"))
    }

    fn u32(&mut self) -> Result<u32, TextError> {
        let w = self.word()?;
        w.parse::<u32>()
            .map_err(|_| self.err("an index is not readable"))
    }

    fn u16(&mut self) -> Result<u16, TextError> {
        let w = self.word()?;
        w.parse::<u16>()
            .map_err(|_| self.err("a joint is not readable"))
    }

    fn vec3(&mut self) -> Result<Vec3, TextError> {
        Ok(Vec3::new(self.f32()?, self.f32()?, self.f32()?))
    }

    fn xform(&mut self) -> Result<Xform, TextError> {
        let translation = self.vec3()?;
        let rotation = Quat::from_xyzw(self.f32()?, self.f32()?, self.f32()?, self.f32()?);
        Ok(Xform {
            translation,
            rotation,
        })
    }

    fn name(&mut self) -> Result<String, TextError> {
        let w = self.word()?;
        if super::rig::valid_name(w) {
            Ok(w.to_string())
        } else {
            Err(self.err("a name is not valid"))
        }
    }

    fn end(&mut self) -> Result<(), TextError> {
        match self.words.next() {
            None => Ok(()),
            Some(_) => Err(self.err("the line has more fields than its record")),
        }
    }
}

/// The lines of `text` after its head, numbered from 2; blank lines skipped.
fn lines<'a>(text: &'a str, head: &'static str) -> Result<Vec<Line<'a>>, TextError> {
    if text.len() > MAX_TEXT {
        return Err(TextError {
            line: 0,
            why: "the text is too long",
        });
    }
    let mut it = text.lines();
    if it.next().map(str::trim) != Some(head) {
        return Err(TextError {
            line: 1,
            why: "the text does not start with its format line",
        });
    }
    Ok(it
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
        .map(|(i, l)| Line {
            n: i + 2,
            words: l.split_whitespace(),
        })
        .collect())
}

/// Reads a rig's text.
pub fn read_rig(text: &str) -> Result<Rig, TextError> {
    let mut joints = Vec::new();
    for mut line in lines(text, RIG_HEAD)? {
        if line.word()? != "joint" {
            return Err(line.err("a rig holds only joints"));
        }
        if joints.len() >= MAX_JOINTS {
            return Err(line.err("too many joints"));
        }
        let name = line.name()?;
        let parent = match line.word()? {
            "-" => None,
            w => Some(
                w.parse::<u16>()
                    .map_err(|_| line.err("a parent is not readable"))?,
            ),
        };
        let rest = line.xform()?;
        line.end()?;
        joints.push(Joint { name, parent, rest });
    }
    Ok(Rig { joints })
}

/// Reads a bind's text.
pub fn read_bind(text: &str) -> Result<Bind, TextError> {
    let mut rig = None;
    let mut topology = None;
    let mut reference = Surface::default();
    let mut inverse_bind = Vec::new();
    let mut influences: Vec<Influences> = Vec::new();
    let mut morphs: Vec<Morph> = Vec::new();
    let mut attachments = Vec::new();
    for mut line in lines(text, BIND_HEAD)? {
        let tag = line.word()?;
        match tag {
            "rig" | "topology" => {
                let r =
                    Revision::parse(line.word()?).ok_or(line.err("a revision is not readable"))?;
                if tag == "rig" {
                    rig = Some(r);
                } else {
                    topology = Some(r);
                }
            }
            "v" => {
                if reference.positions.len() >= MAX_VERTICES {
                    return Err(line.err("too many vertices"));
                }
                reference.positions.push(line.vec3()?);
            }
            "t" => {
                if reference.triangles.len() >= MAX_TRIANGLES {
                    return Err(line.err("too many triangles"));
                }
                reference
                    .triangles
                    .push([line.u32()?, line.u32()?, line.u32()?]);
            }
            "ib" => {
                if inverse_bind.len() >= MAX_JOINTS {
                    return Err(line.err("too many bind frames"));
                }
                inverse_bind.push(line.xform()?);
            }
            "w" => {
                if influences.len() >= MAX_VERTICES {
                    return Err(line.err("too many influence lines"));
                }
                let words: Vec<&str> = line.words.by_ref().collect();
                if words.len() > MAX_INFLUENCES {
                    return Err(line.err("more than four influences"));
                }
                let mut inf = Influences::default();
                for (slot, word) in inf.iter_mut().zip(words) {
                    let (j, w) = word
                        .split_once(':')
                        .ok_or(line.err("an influence is joint:weight"))?;
                    *slot = Influence {
                        joint: j.parse().map_err(|_| line.err("a joint is not readable"))?,
                        weight: w
                            .parse()
                            .map_err(|_| line.err("a weight is not readable"))?,
                    };
                }
                influences.push(inf);
            }
            "morph" => {
                if morphs.len() >= MAX_MORPHS {
                    return Err(line.err("too many morphs"));
                }
                let name = line.name()?;
                let driver = match line.word()? {
                    "-" => None,
                    j => Some(Driver {
                        joint: j.parse().map_err(|_| line.err("a joint is not readable"))?,
                        axis: line.vec3()?,
                        full_at: line.f32()?,
                    }),
                };
                morphs.push(Morph {
                    name,
                    deltas: Vec::new(),
                    driver,
                });
            }
            "d" => {
                let i = line.u32()?;
                let d = line.vec3()?;
                let Some(m) = morphs.last_mut() else {
                    return Err(line.err("an offset comes before its morph"));
                };
                if m.deltas.len() >= MAX_VERTICES {
                    return Err(line.err("too many offsets"));
                }
                m.deltas.push((i, d));
            }
            "attach" => {
                if attachments.len() >= MAX_ATTACHMENTS {
                    return Err(line.err("too many attachments"));
                }
                let name = line.name()?;
                let joint = line.u16()?;
                let radius = line.f32()?;
                let offset = line.xform()?;
                attachments.push(Attachment {
                    name,
                    joint,
                    offset,
                    radius,
                });
            }
            _ => return Err(line.err("an unknown record")),
        }
        line.end()?;
    }
    let (Some(rig), Some(topology)) = (rig, topology) else {
        return Err(TextError {
            line: 0,
            why: "a bind names its rig and topology revisions",
        });
    };
    Ok(Bind {
        rig,
        topology,
        reference,
        inverse_bind,
        influences,
        morphs,
        attachments,
    })
}
