//! A one-shot render of approved native roots on the first output.
use super::*;
use base64::{Engine, prelude::BASE64_STANDARD};

fn encode([width, height]: [u32; 2], rgba: Vec<u8>) -> Result<String, String> {
    let image = image::RgbaImage::from_raw(width, height, rgba).ok_or("Incomplete sketch frame")?;
    if !image.pixels().any(|p| p[3] != 0) {
        return Err("No sketch pixels on the current output. Checked controls only.".into());
    }
    let mut out = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    if out.get_ref().len() > 4 * 1024 * 1024 {
        return Err("Frame exceeds the attachment limit. Checked controls only.".into());
    }
    Ok(BASE64_STANDARD.encode(out.into_inner()))
}

/// A tab switch and a draft keystroke do not necessarily change the journal.
/// Check the mounted controls on either side of a subject capture as well.
fn subject_state(host: &mut Host, ws: Pid, pid: Pid, poster: &Poster) -> Answer {
    let (send, receive) = std::sync::mpsc::channel();
    poster.post(move |w| {
        let state = (|| -> Answer {
            if w.gated() || crate::workspace::active(w) != Some(ws) {
                return Err("The workspace is unavailable".into());
            }
            let id = w
                .ext::<crate::areas::Placed>()
                .and_then(|m| m.item_of(pid))
                .ok_or("The source is no longer mounted")?;
            let private = w.fields.iter().any(|(&n, field)| {
                w.rows.item[n as usize] == id
                    && (field.field.secret
                        || w.rows.semantics.get(&n).is_some_and(|s| s.secret)
                        || (w
                            .rows
                            .part_keys
                            .get(&n)
                            .is_some_and(|key| &**key == "organ-pairing-code")
                            && w.field_text(n).is_some_and(|s| !s.is_empty())))
            });
            if private {
                return Err("Protected fields on this page. Checked controls only.".into());
            }
            crate::geist::control::workspace_controls(w, id, None)
        })();
        let _ = send.send(state);
    });
    host.await_reply(receive)?
}

impl Session {
    pub(super) fn view(
        &self,
        host: &mut Host,
        work: &Work,
        scene: &Scene,
        poster: &Poster,
    ) -> Answer {
        let permitted = || work.live() && self.grant.images.load(Ordering::Acquire);
        if !permitted() {
            return Err(
                "Controls only. The operator can choose Share sketch view in this thread.".into(),
            );
        }
        let revision = self.revision(scene);
        if work.call.request["revision"] != revision {
            return Err("Inspect again for the current sketch revision".into());
        }
        let mut shared = Vec::new();
        let mut ids = Vec::new();
        for (alias, &id) in &self.pieces.ids {
            let Some(p) = scene.placements.get(&id) else {
                continue;
            };
            if p.workspace != self.grant.ws || snapshot::protected(scene, p) {
                continue;
            }
            if Some(id) == self.grant.subject || self.grant.existing.ids.values().any(|p| *p == id)
            {
                if !p.flags.has(lince_scene::PlacementFlags::CAPTURE_OK) {
                    continue;
                }
            } else if !matches!(kind(p), Some(sands::SQUARE | sands::TEXT | sands::EDITABLE)) {
                continue;
            }
            ids.push(id);
            shared.push(alias);
        }
        if ids.is_empty() {
            return Err(
                "Controls only. No visible sketch pieces or capture-enabled subject.".into(),
            );
        }
        let subject = self.grant.subject.filter(|id| ids.contains(id));
        let before = subject
            .map(|pid| subject_state(host, self.grant.ws, pid, poster))
            .transpose()?;
        let frame = (1u64 << 60) | (Pid::generate().0 as u64 & ((1u64 << 60) - 1));
        let answer = host
            .adder
            .sketch_view(frame, ids)
            .ok_or("Renderer is unavailable")?;
        let pixels = host.await_reply(answer);
        host.adder.end_sketch(frame);
        let (size, pixels) = pixels
            .map_err(|_| "The renderer could not supply a sketch frame. Checked controls only.")?;
        let data = encode(size, pixels)?;
        let (view, _, now) = host.read()?;
        if !permitted()
            || view.active != Some(self.grant.ws)
            || self.revision(&now) != revision
            || subject
                .map(|pid| subject_state(host, self.grant.ws, pid, poster))
                .transpose()?
                != before
            || !permitted()
        {
            return Err("The view changed. Discarded the frame.".into());
        }
        Ok(
            json!({"status":format!("Shared {} sketch pieces",shared.len()),"shared":shared,"output_pixels":size,
            "revision":revision,"sketch_png":data,"scope":"Agreed native roots at working scale. Other windows and unrelated overlays are excluded."}),
        )
    }
}
