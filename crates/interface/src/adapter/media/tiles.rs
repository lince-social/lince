//! A call frame is copied to the Stage exchange on the media task. Content receives only
//! changes to the set of tiles and can reattach a released view to its latest picture.
use lince_content::media::MediaSource;
use lince_media::video::VideoFrame;
use lince_media_components::calls::Tile;
use lince_wire::{
    Wake,
    media::{Layout, MediaClock, PixelFormat, StreamWriter, stream},
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

struct Slot {
    tile: Tile,
    writer: Arc<Mutex<Option<(StreamWriter, Option<u64>)>>>,
    latest: VideoFrame,
    revision: u64,
}
#[derive(Default)]
pub(super) struct Tiles {
    slots: BTreeMap<String, Slot>,
    serial: u64,
}
impl Tiles {
    pub fn list(&self) -> Vec<Tile> {
        self.slots.values().map(|s| s.tile.clone()).collect()
    }

    pub fn retain(&mut self, visible: impl Fn(&str) -> bool) {
        self.slots.retain(|k, _| visible(k));
    }

    pub fn frame(&mut self, key: String, frame: VideoFrame) -> Result<(), String> {
        let size = [frame.width(), frame.height()];
        if let Some(slot) = self.slots.get_mut(&key)
            && slot.tile.source.size() == size
        {
            slot.latest = frame;
            slot.revision = slot.revision.wrapping_add(1);
            return Ok(());
        }
        let slot = Arc::new(Mutex::new(None));
        let writer = slot.clone();
        let wake = Wake::eventfd().map_err(|e| e.to_string())?;
        let source = MediaSource::new(size, move || {
            let (fresh, source) = stream(Arc::new(MediaClock::new()), wake.clone());
            *writer.lock().ok()? = Some((fresh, None));
            Some(source)
        });
        self.serial += 1;
        self.slots.insert(
            key.clone(),
            Slot {
                tile: Tile {
                    name: key,
                    source,
                    serial: self.serial,
                },
                latest: frame,
                revision: 1,
                writer: slot,
            },
        );
        Ok(())
    }

    pub fn paint(&self) {
        for slot in self.slots.values() {
            let frame = &slot.latest;
            let Some(layout) = Layout::new(frame.width(), frame.height(), PixelFormat::Rgbx8)
            else {
                continue;
            };
            let Ok(mut guard) = slot.writer.try_lock() else {
                continue;
            };
            if let Some((writer, sent)) = guard.as_mut() {
                if writer.consumer_gone() {
                    *guard = None;
                    continue;
                }
                if *sent == Some(slot.revision) {
                    continue;
                }
                writer.configure(layout);
                if let Some(mut buf) = writer.take() {
                    buf.bytes_mut()[..layout.bytes()].copy_from_slice(frame.rgba());
                    writer.publish(buf, 0, None);
                    *sent = Some(slot.revision);
                }
            }
        }
    }
}
