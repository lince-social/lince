//! The shader block of a rendered body: a fenced code block whose language is `wgsl` becomes a
//! live shader preview in the description's flow (the old `description/shader*`; stage DR-94).
//!
//! The block is a frame titled "Shader preview" with the effect's picture across its width, 280
//! px high, and one line under it that says what the Stage's check found: "Compiling WGSL…" until
//! it answers, nothing when the program passed, else each finding with its line in the fence.
//! The picture is a node of Content's that the Stage draws an effect into
//! (`World::effect_preview`): its size on the GPU, its rate under pressure and a program that
//! never reads its time drawn once are the Stage's effect rules, and nothing here runs per frame.
//!
//! **Where previews are not available** — the Stage draws them only behind its gate of
//! unvalidated GPU paths — [`build`] builds nothing and the fence shows as its source, as before.
//! A text the Stage cannot draw as a preview (a mesh program, or a volume where volumes do not
//! run) shows its source inside the frame with a line that says so.

use lince_content::effect_preview::{self, Preview};
use lince_content::markdown::MdLook;
use lince_content::reactive::{Host as _, RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::vocab::EffectDiagnostic;
use lince_content::world::{ShellEvent, World};
use std::rc::Rc;
use std::sync::Arc;

/// The frame's title, and its name for assistive technology.
pub const TITLE: &str = "Shader preview";
/// The status line until the Stage's check answers.
pub const COMPILING: &str = "Compiling WGSL…";
/// The line under a source the Stage cannot draw as a preview.
pub const NO_PREVIEW: &str = "This shader cannot be previewed here.";
/// The picture's height, logical px (the product's).
pub const HEIGHT: f32 = 280.0;
/// The picture's width when the item's is not known, and the widest box asked of the Stage.
pub const WIDTH: f32 = 640.0;
pub const WIDTH_MAX: f32 = 1024.0;
/// The most lines of a source shown in place of a picture.
pub const SOURCE_LINES_MOST: usize = 2048;
/// The most findings listed under a preview.
pub const FINDINGS_MOST: usize = 8;

/// The id a block's check comes back with: the block's own, in a range no Record's id reaches
/// (an effect editor's reports carry Record ids).
pub fn effect_id(block: u64) -> u64 {
    (1 << 63) | (block >> 1)
}

/// One finding as its line under the preview: "Line 3, column 9: …", "Line 3: …", or the message.
pub fn finding(d: &EffectDiagnostic) -> String {
    match (d.line, d.column) {
        (Some(line), Some(column)) => format!("Line {line}, column {column}: {}", d.message),
        (Some(line), None) => format!("Line {line}: {}", d.message),
        _ => d.message.to_string(),
    }
}

fn line(w: &mut World, parent: NodeIdx, style: TextStyle, text: &str) -> NodeIdx {
    let n = w.label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        style,
        text,
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(text.into()),
            ..Default::default()
        },
    );
    n
}

/// The block hook's part for a `wgsl` fence: `true` when the block was built here, `false` to
/// leave the fence to Content (its source), which is what happens wherever previews are not
/// available. `block` is the block's id, `source` the fence's text.
pub fn build(w: &mut World, row: NodeIdx, block: u64, source: &Arc<str>, look: &MdLook) -> bool {
    if !effect_preview::available() {
        return false;
    }
    let frame = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).pad(6.0).gap(4.0),
        Visual {
            border: 1.0,
            border_colour: look.rule,
            radius: 4.0,
            ..Visual::NONE
        },
    );
    w.semantics(
        frame,
        Semantics {
            role: Role::Group,
            name: Some(TITLE.into()),
            ..Default::default()
        },
    );
    let small = TextStyle {
        size: (look.body.size * 0.85).round(),
        colour: look.muted,
        ..look.body
    };
    line(w, frame, small, TITLE);
    let item = w.rows.item[row as usize];
    let width = w.items.get(&item).map_or(WIDTH, |it| it.size[0]);
    let width = if width.is_finite() && width >= 1.0 {
        width.min(WIDTH_MAX)
    } else {
        WIDTH
    };
    let preview = Preview {
        text: source.clone(),
        size: [width.round() as u32, HEIGHT as u32],
        frozen: false,
        effect: effect_id(block),
    };
    let report = preview.report();
    let shown = w.effect_preview(
        frame,
        LayoutStyle::default()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(HEIGHT)),
        Visual {
            radius: 2.0,
            ..Visual::NONE
        },
        &preview,
    );
    let Some(picture) = shown else {
        if let Some(mesh) = w.ext::<effect_preview::MeshPreview>()
            && (mesh.0)(w, frame, source, preview.size).is_some()
        {
            return true;
        }
        for text in source.split('\n').take(SOURCE_LINES_MOST) {
            let t = w.mono_label(frame, LayoutStyle::default(), look.mono, text);
            w.semantics(
                t,
                Semantics {
                    role: Role::Label,
                    ..Default::default()
                },
            );
        }
        line(w, frame, small, NO_PREVIEW);
        return true;
    };
    w.semantics(
        picture,
        Semantics {
            role: Role::Image,
            name: Some(TITLE.into()),
            ..Default::default()
        },
    );
    let found: Signal<Option<Arc<[EffectDiagnostic]>>> = w.signal(None);
    w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| {
        if let ShellEvent::EffectChecked {
            effect,
            revision,
            diagnostics,
        } = ev
            && (*effect, *revision) == report
            && w.rt_ref().signal_alive(found.id)
        {
            w.set(found, Some(Arc::from(diagnostics.as_slice())));
        }
    }));
    let warn = TextStyle {
        colour: look.strong,
        ..small
    };
    w.effect(move |w| {
        let state = w.get(found);
        w.untrack(|w| match state {
            None => {
                line(w, frame, small, COMPILING);
            }
            Some(findings) => {
                for d in findings.iter().take(FINDINGS_MOST) {
                    line(w, frame, warn, &finding(d));
                }
                if findings.len() > FINDINGS_MOST {
                    line(
                        w,
                        frame,
                        small,
                        &format!("{} more.", findings.len() - FINDINGS_MOST),
                    );
                }
            }
        });
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finding_reads_with_its_place_in_the_fence() {
        let d = |line, column| EffectDiagnostic {
            line,
            column,
            message: "unknown identifier `foo`".into(),
        };
        assert_eq!(
            finding(&d(Some(3), Some(9))),
            "Line 3, column 9: unknown identifier `foo`"
        );
        assert_eq!(
            finding(&d(Some(3), None)),
            "Line 3: unknown identifier `foo`"
        );
        assert_eq!(finding(&d(None, None)), "unknown identifier `foo`");
    }

    #[test]
    fn a_blocks_effect_id_is_outside_the_records_range() {
        assert!(effect_id(0) >= 1 << 63 && effect_id(u64::MAX) >= 1 << 63);
        assert_ne!(effect_id(2), effect_id(4));
    }
}
