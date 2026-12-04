//! Resource locations are data, never file permissions. A retained entry or an explicitly
//! downloaded HTTP representation supplies the bytes. The Cell's file grants cover local input.
use lince_resources::{Library, Resource, fingerprint};
use std::{
    io::{Cursor, Read},
    sync::Arc,
};

pub const LIMIT: u64 = 64 << 20;

pub(super) async fn read(
    engine: &engine::Engine,
    r: Resource,
    download: bool,
    physical: bool,
) -> Result<Vec<u8>, String> {
    r.validate()?;
    if let Some(token) = r
        .uri
        .strip_prefix("file:")
        .and_then(engine::file_grants::GrantToken::parse)
    {
        if !physical || engine.file_grants.grant(token).is_none() {
            return Err("Choose this file in the current Cell".into());
        }
        let bytes = engine
            .fetch_bytes(None, &r.uri, LIMIT)
            .await
            .map_err(|e| e.to_string())?
            .to_vec();
        verify(&r, &bytes)?;
        return Ok(bytes);
    }
    if !physical {
        return Err("External resource files are unavailable in practice".into());
    }
    tokio::task::spawn_blocking(move || {
        let library = engine::sources::library()
            .map_err(|e| e.to_string())?
            .remote();
        let entry = if let Some(entry) = library.find(&r)? {
            entry
        } else {
            if !download {
                return Err("This resource is not retained. Choose Download to open it.".into());
            }
            let mut error =
                String::from("Choose a retained resource or a downloadable HTTP address");
            let mut found = None;
            for uri in std::iter::once(&r.uri).chain(&r.locations) {
                if !lince_resources::address(uri)
                    .is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
                {
                    continue;
                }
                match fetch(&library, uri, &r) {
                    Ok(entry) => {
                        found = Some(entry);
                        break;
                    }
                    Err(reason) => error = reason,
                }
            }
            found.ok_or(error)?
        };
        if entry.bytes > LIMIT {
            return Err("The resource exceeds 64 MiB".into());
        }
        let file = std::fs::File::open(entry.path).map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        file.take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        verify(&r, &bytes)?;
        Ok(bytes)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn verify(r: &Resource, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() as u64 > LIMIT {
        return Err("The resource exceeds 64 MiB".into());
    }
    if r.hash
        .as_ref()
        .is_some_and(|h| !h.eq_ignore_ascii_case(&fingerprint(bytes)))
    {
        return Err("The resource does not match its content hash".into());
    }
    Ok(())
}

fn fetch(lib: &Library, uri: &str, r: &Resource) -> Result<lince_resources::Entry, String> {
    let file = lib.http_file(uri, Default::default(), LIMIT, false)?;
    lib.register(&file.path, &r.uri, &r.media_type, r.hash.as_deref())
}

pub(super) async fn inspect(
    engine: Arc<engine::Engine>,
    json: String,
    download: bool,
    physical: bool,
) -> super::Outcome {
    let r: Resource = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let bytes = read(&engine, r.clone(), download, physical).await?;
    let answer = tokio::task::spawn_blocking(move || -> Result<_, String> {
        if matches!(
            r.media_type.as_str(),
            "model/gltf-binary" | "model/gltf+json"
        ) {
            let model = crate::media::model::Mesh::decode(&bytes)?;
            return Ok(crate::bus::Reply::new(Arc::new(model)));
        }
        if !r.media_type.starts_with("image/") {
            return Err("This preview accepts pictures and glTF models".into());
        }
        let mut reader = image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|e| e.to_string())?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(128 << 20);
        reader.limits(limits);
        let mut picture = reader.decode().map_err(|e| e.to_string())?;
        if let Some([x, y, width, height]) = r.locator.region {
            let (w, h) = (picture.width() as f32, picture.height() as f32);
            picture = picture.crop_imm(
                (x * w) as u32,
                (y * h) as u32,
                (width * w).ceil() as u32,
                (height * h).ceil() as u32,
            );
        }
        let mut encoded = Cursor::new(Vec::new());
        picture
            .thumbnail(2048, 2048)
            .write_to(&mut encoded, image::ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        Ok(crate::bus::Reply::new(Arc::<[u8]>::from(
            encoded.into_inner(),
        )))
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(Some(answer))
}
