//! Native content dragged out of the canvas into programs (the mirror of a drop on the canvas,
//! `05d` §11; stage DS-43): a card's text, a file. Content decides that a press became such a drag
//! and offers what programs may take; the Stage turns the press into a drag the pointer drives as
//! it drives a program's (DS-14); the Program hands the offer to the Compositor, whose program
//! under the pointer may take it.
//!
//! A file goes as a grant's source: only the Program can turn it into a `file://` URI, on a drop
//! the user makes onto a program, outside the component sandbox. The path never returns to any
//! component.

use crate::event::ItemId;
use std::sync::Arc;

/// One kind of data the drag offers.
#[derive(Clone, Debug, PartialEq)]
pub struct DragData {
    /// The MIME type (`text/plain;charset=utf-8`, `text/uri-list`, `image/png`).
    pub mime: Box<str>,
    pub data: DragBytes,
}

/// The data of one kind.
#[derive(Clone, Debug, PartialEq)]
pub enum DragBytes {
    /// The bytes themselves.
    Bytes(Arc<[u8]>),
    /// A file grant's source (`file:<token>[/<path>]`): the Program offers its `file://` URI.
    Grant(Box<str>),
}

/// What the drag allows its target to do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DragActions {
    pub copy: bool,
    /// The target may take the content away (Content removes it at a move's end).
    pub move_: bool,
}

/// What the program under a drag of native content would do with it, or did (the Compositor's
/// `CanvasDragTarget` and `CanvasDragFinished`, through the glue's `Stage::canvas_drag_target` and
/// `Stage::canvas_drag_finished`; stage DS-65). A program's "ask" resolves to one of the two
/// before it finishes; a refusal, or a drop no type matched, is `None` where this is optional.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DropAction {
    Copy,
    /// The program took the content away: Content removes what moved, as at a move's end.
    Move,
}

/// Where a drag that left no program ended: on the canvas or an element of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropAt {
    /// The topmost element under the release, if any.
    pub over_item: Option<ItemId>,
    /// The point in the world of the canvas view of `output`.
    pub world: [f64; 2],
    pub output: u8,
}

/// The live preview a move between previews is over (`crate::ShellRequest::PreviewDrag`;
/// Overview's cards, OV24–OV32; stage DS-81): preview `key` of element `owner`
/// (`crate::ShellRequest::Preview`), which shows the Stage's workspace `workspace`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PreviewAt {
    pub owner: ItemId,
    pub key: u32,
    pub workspace: u8,
}
