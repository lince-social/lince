use super::*;
use base64::{Engine, prelude::BASE64_STANDARD};
pub(super) fn dimensions([w, h]: [u32; 2]) -> Result<(), String> {
    if w == 0 || h == 0 || w > 1920 || h > 1920 || u64::from(w) * u64::from(h) > 2_073_600 {
        return Err("Camera evidence exceeds the calibrated capture size.".into());
    }
    Ok(())
}
pub(super) fn prepare(size: [u32; 2], rgb: &[u8]) -> Result<nucleus::message::MessagePart, String> {
    dimensions(size)?;
    if rgb.len() != size[0] as usize * size[1] as usize * 3 {
        return Err("Incomplete camera frame.".into());
    }
    let mut bytes = vec![];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 75)
        .encode(rgb, size[0], size[1], image::ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err("Encoded camera evidence exceeds 2 MiB.".into());
    }
    Ok(nucleus::message::MessagePart::Attachment {
        name: "Requested camera observation.jpg".into(),
        mime_type: "image/jpeg".into(),
        data: BASE64_STANDARD.encode(bytes),
    })
}
pub(super) fn store(
    s: &mut Session,
    e: model::Evidence,
    media: Option<nucleus::message::MessagePart>,
    now: u64,
) -> Result<(), String> {
    if e.projected_content || e.media.is_none() {
        return Err("A captured frame must identify independent camera evidence.".into());
    }
    s.frames
        .retain(|id, _| s.model.observations.contains_key(id));
    if s.frames.len() >= 8 {
        return Err("Wait for retained camera observations to expire.".into());
    }
    let id = e.id.clone();
    s.model.observe(s.ws, e, now)?;
    if let Some(media) = media {
        s.frames.insert(id, media);
    }
    Ok(())
}
pub(super) fn sample(
    host: &mut Host,
    s: &mut Session,
    surface: &str,
    index: u32,
) -> Result<(), String> {
    let su = s.model.surface(surface, s.ws)?.clone();
    let device = su.camera.ok_or("Configure a camera first.")?;
    let session = s
        .model
        .connections
        .get(&device)
        .filter(|c| c.capture_enabled)
        .ok_or("Connect and enable the configured camera.")?
        .session
        .clone();
    let size = s
        .model
        .configuration
        .devices
        .iter()
        .find(|d| d.id == device)
        .ok_or("Camera unavailable.")?
        .resolution;
    dimensions(size)?;
    let camera = crate::media::devices::cameras()
        .camera(index)
        .map_err(|e| e.to_string())?;
    let frames = camera.frames(size, None).map_err(|e| e.to_string())?;
    let start = std::time::Instant::now();
    let frame = loop {
        match camera.state() {
            lince_av::camera::CameraState::Failed(e) => return Err(e),
            lince_av::camera::CameraState::Live { size: actual } if actual != size => {
                return Err("Capture resolution differs from the saved calibration.".into());
            }
            _ => (),
        }
        if let Some(frame) = frames.take() {
            break frame;
        }
        if start.elapsed() > Duration::from_secs(2) {
            return Err("Timed out awaiting the requested camera frame.".into());
        }
        std::thread::sleep(Duration::from_millis(12));
    };
    let media = prepare(size, &frame.rgb)?;
    drop(frames);
    if host.read()?.0.active != Some(s.workspace) {
        return Err("Physical workspace closed during capture.".into());
    }
    let now = at(host);
    let id = nucleus::new_uid("observation");
    let sequence = s
        .model
        .observations
        .values()
        .filter(|e| e.session == session)
        .map(|e| e.sequence)
        .max()
        .unwrap_or(0)
        .saturating_add(1)
        .max(now);
    let projected_content = !s.model.blanked;
    store(
        s,
        model::Evidence {
            id: id.clone(),
            surface: surface.into(),
            device,
            session,
            sequence,
            captured_ms: now,
            calibration_revision: su.calibration_revision,
            confidence: 1.,
            media: Some(id),
            projected_content,
        },
        Some(media),
        now,
    )
}
