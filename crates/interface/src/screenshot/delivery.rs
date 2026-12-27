use image::{ExtendedColorType, ImageEncoder, RgbaImage, codecs::png::PngEncoder};
use lince_content::jobs::Poster;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use zbus::{Connection, Proxy, zvariant::Value};

const MIME: &str = "image/png";
const NOTIFICATIONS: &str = "org.freedesktop.Notifications";

fn folder(directory: &str) -> Result<PathBuf, String> {
    if !directory.is_empty() {
        let path = PathBuf::from(directory);
        return path
            .is_absolute()
            .then_some(path)
            .ok_or_else(|| "Choose an absolute screenshot folder.".to_owned());
    }
    std::env::var_os("XDG_PICTURES_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(dirs::picture_dir)
        .or_else(|| dirs::home_dir().map(|home| home.join("Pictures")))
        .ok_or_else(|| "The Pictures folder could not be located.".to_owned())
}

fn save(dir: &Path, png: &[u8], locked: &AtomicBool) -> std::io::Result<Option<PathBuf>> {
    std::fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(png)?;
    file.as_file().sync_all()?;
    if locked.load(Ordering::Acquire) {
        return Ok(None);
    }
    let stamp = chrono::Local::now().format("Screenshot-%Y-%m-%d_%H-%M-%S-%9f.png");
    let path = dir.join(stamp.to_string());
    file.persist_noclobber(&path)?;
    Ok(Some(path))
}

fn publish(
    image: RgbaImage,
    poster: Poster,
    locked: &Arc<AtomicBool>,
    directory: &str,
) -> Result<Option<PathBuf>, String> {
    if locked.load(Ordering::Acquire) {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            ExtendedColorType::Rgba8,
        )
        .map_err(|e| format!("Could not encode the screenshot ({e})."))?;
    drop(image);
    if locked.load(Ordering::Acquire) {
        return Ok(None);
    }
    let png: Arc<[u8]> = bytes.into();
    let (selection, guard) = (png.clone(), locked.clone());
    poster.post(move |w| {
        if !guard.load(Ordering::Acquire) {
            w.copy_bytes(MIME, selection);
        }
    });
    let dir = folder(directory)?;
    save(&dir, &png, locked).map_err(|e| format!("Could not save in {} ({e}).", dir.display()))
}

async fn notify(locked: &AtomicBool, title: &str, body: &str) -> zbus::Result<()> {
    let bus = Connection::session().await?;
    let proxy = Proxy::new(
        &bus,
        NOTIFICATIONS,
        "/org/freedesktop/Notifications",
        NOTIFICATIONS,
    )
    .await?;
    if locked.load(Ordering::Acquire) {
        return Ok(());
    }
    let text = body
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let args = (
        "Lince Park",
        0u32,
        "camera-photo",
        title,
        text,
        Vec::<&str>::new(),
        HashMap::<&str, Value<'_>>::new(),
        -1i32,
    );
    let _: u32 = proxy.call("Notify", &args).await?;
    Ok(())
}

pub(super) fn deliver(
    image: RgbaImage,
    poster: Poster,
    locked: Arc<AtomicBool>,
    directory: &str,
) -> Result<(), String> {
    let result = publish(image, poster, &locked, directory);
    let (title, body) = match &result {
        Ok(None) => return Ok(()),
        Ok(Some(path)) => (
            "Screenshot saved",
            format!("Copied to the clipboard and saved to {}", path.display()),
        ),
        Err(error) => ("Could not save screenshot", error.clone()),
    };
    if !locked.load(Ordering::Acquire)
        && let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
    {
        let _ = runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), notify(&locked, title, &body)).await
        });
    }
    result.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::harness::{StageDouble, headless_content};
    use lince_wire::{ShellRequest, UiEvent};
    use std::os::unix::fs::PermissionsExt;

    fn stage() -> StageDouble {
        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        StageDouble::new(content, block, [640., 480.])
    }

    fn selection(stage: &mut StageDouble) -> Option<Arc<[u8]>> {
        stage.pump();
        let id = stage.shell.iter().find_map(|req| match req {
            ShellRequest::SetSelection { id, mimes } if mimes.len() == 1 && &*mimes[0] == MIME => {
                Some(*id)
            }
            _ => None,
        })?;
        stage.send(UiEvent::SelectionRequest {
            id,
            mime: MIME.into(),
        });
        stage.pump();
        stage.shell.iter().find_map(|req| match req {
            ShellRequest::SelectionData {
                id: actual,
                mime,
                data,
            } if *actual == id && &**mime == MIME => Some(data.clone()),
            _ => None,
        })
    }

    #[test]
    fn clipboard_serves_the_exact_png_saved_in_the_configured_folder() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("My pictures");
        let mut stage = stage();
        let locked = Arc::new(AtomicBool::new(false));
        let image = RgbaImage::from_fn(3, 2, |x, y| image::Rgba([x as u8, y as u8, 55, 255]));
        let path = publish(
            image.clone(),
            stage.w().poster(),
            &locked,
            dir.to_str().unwrap(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(path.parent(), Some(dir.as_path()));
        assert_eq!(path.extension().unwrap(), "png");
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
        let saved = std::fs::read(path).unwrap();
        assert_eq!(image::load_from_memory(&saved).unwrap().to_rgba8(), image);
        assert_eq!(&*selection(&mut stage).unwrap(), saved.as_slice());
    }

    #[test]
    fn saving_errors_still_leave_the_png_available_for_pasting() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut stage = stage();
        let locked = Arc::new(AtomicBool::new(false));
        let image = RgbaImage::new(3, 2);
        assert!(
            publish(
                image.clone(),
                stage.w().poster(),
                &locked,
                file.path().to_str().unwrap()
            )
            .is_err()
        );
        assert_eq!(
            image::load_from_memory(&selection(&mut stage).unwrap())
                .unwrap()
                .to_rgba8(),
            image
        );
    }

    #[test]
    fn locking_before_delivery_or_before_the_pending_copy_blocks_clipboard_changes() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().to_str().unwrap();
        let mut stage = stage();
        let locked = Arc::new(AtomicBool::new(true));
        let image = RgbaImage::new(3, 2);
        assert_eq!(
            publish(image.clone(), stage.w().poster(), &locked, dir).unwrap(),
            None
        );
        assert_eq!(root.path().read_dir().unwrap().count(), 0);
        stage.pump();
        locked.store(false, Ordering::Release);
        assert!(
            publish(image, stage.w().poster(), &locked, dir)
                .unwrap()
                .is_some()
        );
        locked.store(true, Ordering::Release);
        stage.pump();
        assert!(
            !stage
                .shell
                .iter()
                .any(|req| matches!(req, ShellRequest::SetSelection { .. }))
        );
    }
}
