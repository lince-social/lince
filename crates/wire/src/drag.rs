use crate::event::ItemId;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct DragData {
    pub mime: Box<str>,
    pub data: DragBytes,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DragBytes {
    Bytes(Arc<[u8]>),
    Grant(Box<str>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DragActions {
    pub copy: bool,
    pub move_: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DropAction {
    Copy,
    Move,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropAt {
    pub over_item: Option<ItemId>,
    pub world: [f64; 2],
    pub output: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PreviewAt {
    pub owner: ItemId,
    pub key: u32,
    pub workspace: u8,
}
