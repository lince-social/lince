use crate::desktop::{Action, External};
use image::{RgbaImage, imageops};
use lince_content::jobs::Poster;
use lince_stage::stage::capture::{ScreenshotKeys, ScreenshotOutput};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

mod delivery;
mod selector;

pub(crate) fn builtin(settings: &External, action: Action) -> Option<(u32, String, bool)> {
    let command = settings.command(action, false).ok()?;
    let directory = command.arguments.get(4)?;
    let pointer = command.arguments.get(5)?.parse().ok()?;
    if command != crate::desktop::screenshot(action, directory, pointer)? {
        return None;
    }
    let table = crate::commands::table();
    let (index, def) = table
        .iter()
        .enumerate()
        .find(|(_, c)| &*c.id == action.id())?;
    let id = crate::commands::program_command(index, &def.id, def.scope, true)?;
    Some((id, directory.clone(), pointer))
}

pub(crate) fn keys(
    settings: &External,
    socket: String,
    locked: Arc<AtomicBool>,
    poster: Poster,
) -> ScreenshotKeys {
    let screen = builtin(settings, Action::ScreenshotScreen);
    let region = builtin(settings, Action::ScreenshotRegion);
    ScreenshotKeys {
        screen: screen.as_ref().map(|p| p.0),
        region: region.as_ref().map(|p| p.0),
        start: Box::new(move |select, outputs, cancelled| {
            let Some((_, directory, show_pointer)) = (if select { &region } else { &screen })
            else {
                return;
            };
            let (directory, show_pointer) = (directory.clone(), *show_pointer);
            let (socket, locked, poster) = (socket.clone(), locked.clone(), poster.clone());
            let spawn = std::thread::Builder::new()
                .name("screenshot".into())
                .spawn(move || {
                    let stopped =
                        || cancelled.load(Ordering::Acquire) || locked.load(Ordering::Acquire);
                    let result = capture(outputs, select, show_pointer, stopped, |frames| {
                        selector::select(&socket, frames, stopped)
                    });
                    if stopped() {
                        return;
                    }
                    drop(cancelled);
                    if let Err(e) = result.and_then(|image| match image {
                        Some(image) => delivery::deliver(image, poster, locked, &directory),
                        None => Ok(()),
                    }) {
                        eprintln!("Park screenshot: {e}");
                    }
                });
            if let Err(e) = spawn {
                eprintln!("Could not start Park screenshot: {e}");
            }
        }),
    }
}

pub(crate) struct Frame {
    name: String,
    pub(crate) logical: [i32; 4],
    bgra: RgbaImage,
}

pub(crate) fn capture(
    outputs: Vec<ScreenshotOutput>,
    select: bool,
    show_pointer: bool,
    stopped: impl Fn() -> bool,
    choose: impl FnOnce(&mut [Frame]) -> Result<Option<[i32; 4]>, String>,
) -> Result<Option<RgbaImage>, String> {
    let mut frames = Vec::with_capacity(outputs.len());
    for output in outputs {
        if stopped() {
            return Ok(None);
        }
        let desc = output.desc;
        let bytes = output
            .bgra
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| format!("{} did not supply a frame", desc.name))?;
        let mut bgra = RgbaImage::from_raw(desc.width, desc.height, bytes)
            .ok_or("The capture buffer did not match the display")?;
        if show_pointer && let Some((origin, cursor)) = output.pointer {
            draw_cursor(&mut bgra, origin, cursor);
        }
        frames.push(Frame {
            name: desc.name,
            logical: [0; 4],
            bgra,
        });
    }
    if stopped() {
        return Ok(None);
    }
    let image = if select {
        let Some(rect) = choose(&mut frames)? else {
            return Ok(None);
        };
        crop(&frames, rect)
    } else {
        frames.pop().map(|f| f.bgra)
    };
    Ok(image.map(|mut image| {
        for p in image.pixels_mut() {
            p.0.swap(0, 2);
            p.0[3] = 255;
        }
        image
    }))
}

fn draw_cursor(image: &mut RgbaImage, [x, y]: [i32; 2], cursor: lince_stage::host::CursorImage) {
    if cursor.width == 0 {
        return;
    }
    for (i, p) in cursor.argb.iter().enumerate() {
        let u = x.saturating_add((i as u32 % cursor.width) as i32);
        let v = y.saturating_add((i as u32 / cursor.width) as i32);
        if let Some(dst) = image.get_pixel_mut_checked(u as u32, v as u32) {
            let [b, g, r, a] = p.to_le_bytes();
            for (channel, source) in dst.0.iter_mut().zip([b, g, r]) {
                let through = (u16::from(*channel) * u16::from(255 - a) + 127) / 255;
                *channel = source.saturating_add(through as u8);
            }
        }
    }
}

fn crop(frames: &[Frame], rect: [i32; 4]) -> Option<RgbaImage> {
    let [x, y, w, h] = rect;
    if w <= 0 || h <= 0 {
        return None;
    }
    let right = x.checked_add(w)?;
    let bottom = y.checked_add(h)?;
    let mut pieces = Vec::new();
    let mut scale = 0.0_f64;
    for f in frames {
        let [ox, oy, ow, oh] = f.logical;
        let (x0, y0) = (x.max(ox), y.max(oy));
        let (x1, y1) = (right.min(ox + ow), bottom.min(oy + oh));
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let sx = f64::from(f.bgra.width()) / f64::from(ow);
        let sy = f64::from(f.bgra.height()) / f64::from(oh);
        let px = |a: i32| (f64::from(a - ox) * sx).round() as u32;
        let py = |a: i32| (f64::from(a - oy) * sy).round() as u32;
        let (pw, ph) = (px(x1) - px(x0), py(y1) - py(y0));
        if pw == 0 || ph == 0 {
            continue;
        }
        let part = imageops::crop_imm(&f.bgra, px(x0), py(y0), pw, ph);
        if (x0, y0, x1, y1) == (x, y, right, bottom) {
            return Some(part.to_image());
        }
        scale = scale.max(sx).max(sy);
        pieces.push(([x0 - x, y0 - y, x1 - x, y1 - y], part));
    }
    let screen = |v: i32| (f64::from(v) * scale).round() as u32;
    let (width, height) = (screen(w), screen(h));
    if pieces.is_empty() || u64::from(width) * u64::from(height) > 67_108_864 {
        return None;
    }
    let mut result = RgbaImage::new(width, height);
    for ([x0, y0, x1, y1], part) in pieces {
        let [x0, y0, x1, y1] = [x0, y0, x1, y1].map(screen);
        let pixels = imageops::resize(&*part, x1 - x0, y1 - y0, imageops::FilterType::Triangle);
        imageops::replace(&mut result, &pixels, x0.into(), y0.into());
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn builtins_keep_their_options_and_a_custom_command_takes_precedence() {
        let mut settings = External::default();
        let screen = Action::ScreenshotScreen;
        let region = Action::ScreenshotRegion;
        let a = builtin(&settings, screen).unwrap();
        let b = builtin(&settings, region).unwrap();
        assert_ne!(a.0, b.0);
        assert!(!a.2 && !b.2);
        let command = crate::desktop::screenshot(region, "/tmp/screens", true).unwrap();
        settings.0.insert(
            region,
            crate::desktop::Command {
                command,
                allow_when_locked: false,
            },
        );
        assert_eq!(
            builtin(&settings, region),
            Some((b.0, "/tmp/screens".into(), true))
        );
        settings.0.get_mut(&region).unwrap().command.program = "other".into();
        assert_eq!(builtin(&settings, region), None);
    }

    #[test]
    fn region_crops_the_original_pixels_at_the_requested_output_scale() {
        let frames = [
            Frame {
                name: "Left".into(),
                logical: [-4, 0, 4, 4],
                bgra: RgbaImage::from_pixel(4, 4, Rgba([1, 2, 3, 255])),
            },
            Frame {
                name: "Right".into(),
                logical: [0, 0, 8, 4],
                bgra: RgbaImage::from_fn(12, 6, |x, y| Rgba([x as u8, y as u8, 0, 255])),
            },
        ];
        let region = crop(&frames, [2, 2, 4, 2]).unwrap();
        assert_eq!(region.dimensions(), (6, 3));
        assert_eq!(region[(0, 0)], Rgba([3, 3, 0, 255]));
        assert_eq!(region[(5, 2)], Rgba([8, 5, 0, 255]));
        let both = crop(&frames, [-2, 0, 6, 4]).unwrap();
        assert_eq!(both.dimensions(), (9, 6));
        assert_eq!(both[(0, 0)], Rgba([1, 2, 3, 255]));
        assert_eq!(both[(3, 0)], Rgba([0, 0, 0, 255]));
        assert!(crop(&frames, [40, 0, 1, 1]).is_none());
        assert!(crop(&frames, [0, 0, 0, 3]).is_none());
    }

    #[test]
    fn the_full_capture_uses_only_the_frame_sent_at_keypress() {
        let (tx, bgra) = std::sync::mpsc::channel();
        let source = ScreenshotOutput {
            desc: lince_stage::host::OutputDesc {
                name: "Display".into(),
                width: 2,
                height: 1,
                period_ns: 16_666_667,
                scale: 1.0,
                phase: None,
                present_latency_ns: 0,
                needs_present_wait: false,
                reports_presentation: false,
                shows_at_once_when_idle: false,
            },
            pointer: None,
            bgra,
        };
        tx.send(vec![3, 2, 1, 0, 6, 5, 4, 0]).unwrap();
        tx.send(vec![0; 8]).unwrap();
        let full = capture(vec![source], false, false, || false, |_| unreachable!())
            .unwrap()
            .unwrap();
        assert_eq!(full.into_raw(), [1, 2, 3, 255, 4, 5, 6, 255]);
    }
}
