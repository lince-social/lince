//! The bytes of a resource a Record names, for a local interface (requirements 01 §7.5): a
//! description asset (`asset:<record>/<digest>`), a file in Lince's data directory
//! (`files/<path>`), or a web address. At most [`LOCAL_LIMIT`] from this machine and
//! [`REMOTE_LIMIT`] from the web, and never more than the caller asks for.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use nucleus::description_asset::{Request, Response, parse_reference};
use tokio::io::AsyncReadExt;

use crate::{Engine, EngineError};

/// The most a local resource may bring (images up to 64 MiB).
pub const LOCAL_LIMIT: u64 = 64 << 20;
/// The most a remote resource may bring (remote previews up to 4 MiB).
pub const REMOTE_LIMIT: u64 = 4 << 20;

fn refused(message: impl Into<String>) -> EngineError {
    EngineError::Consequence(message.into())
}

fn too_large(limit: u64) -> EngineError {
    refused(format!("The resource is larger than {} KiB", limit / 1024))
}

impl Engine {
    /// Reads the bytes of `source`, at most `max_bytes` and the source's own limit.
    pub async fn fetch_bytes(
        &self,
        actor: Option<&str>,
        source: &str,
        max_bytes: u64,
    ) -> Result<Arc<[u8]>, EngineError> {
        if let Some((record, asset)) = parse_reference(source) {
            let limit = max_bytes.min(LOCAL_LIMIT);
            let request = Request::Get {
                record: record.into(),
                asset: asset.into(),
            };
            return match self.description_asset(actor, request).await? {
                Response::Data { data_base64, .. } => {
                    if (data_base64.len() as u64) / 4 * 3 > limit + 3 {
                        return Err(too_large(limit));
                    }
                    let bytes = B64
                        .decode(data_base64)
                        .map_err(|error| refused(error.to_string()))?;
                    if bytes.len() as u64 > limit {
                        return Err(too_large(limit));
                    }
                    Ok(Arc::from(bytes))
                }
                Response::Stored { .. } => Err(refused("The asset could not be read")),
            };
        }
        if source.starts_with("https://") || source.starts_with("http://") {
            return remote(source, max_bytes.min(REMOTE_LIMIT)).await;
        }
        if let Some(path) = source.strip_prefix("files/") {
            if actor.is_some() {
                return Err(EngineError::Forbidden(
                    "Local files are read for the local interface only".into(),
                ));
            }
            let root = utils::config::lince_data_dir()
                .ok_or_else(|| refused("Lince's data directory is unavailable"))?
                .join("files");
            return local(&root, path, max_bytes.min(LOCAL_LIMIT)).await;
        }
        Err(refused("This resource cannot be fetched"))
    }
}

/// A file under `root`, named by a relative path that stays inside it.
async fn local(root: &Path, path: &str, limit: u64) -> Result<Arc<[u8]>, EngineError> {
    let relative = Path::new(path);
    if path.is_empty()
        || !relative
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        return Err(refused("The file name is not a path inside Lince's files"));
    }
    let missing = |error: std::io::Error| refused(format!("The file could not be read: {error}"));
    let full: PathBuf = tokio::fs::canonicalize(root.join(relative))
        .await
        .map_err(missing)?;
    let root = tokio::fs::canonicalize(root).await.map_err(missing)?;
    if !full.starts_with(&root) {
        return Err(refused("The file is outside Lince's files"));
    }
    let file = tokio::fs::File::open(&full).await.map_err(missing)?;
    let length = file.metadata().await.map_err(missing)?.len();
    if length > limit {
        return Err(too_large(limit));
    }
    let mut bytes = Vec::with_capacity(length as usize);
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(missing)?;
    if bytes.len() as u64 > limit {
        return Err(too_large(limit));
    }
    Ok(Arc::from(bytes))
}

/// A web resource, read as it arrives and abandoned once it passes `limit`.
async fn remote(url: &str, limit: u64) -> Result<Arc<[u8]>, EngineError> {
    let failed = |error: reqwest::Error| refused(format!("The resource could not be fetched: {error}"));
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::limited(5))
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(30))
        .user_agent("Lince (resource preview)")
        .build()
        .map_err(failed)?;
    let mut response = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(failed)?;
    if response.content_length().is_some_and(|length| length > limit) {
        return Err(too_large(limit));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(failed)? {
        if (bytes.len() + chunk.len()) as u64 > limit {
            return Err(too_large(limit));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(Arc::from(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn local_files_stay_inside_their_directory_and_their_limit() {
        let dir = tempfile::tempdir().unwrap();
        let files = dir.path().join("files");
        std::fs::create_dir_all(files.join("a")).unwrap();
        std::fs::write(files.join("a/photo.png"), b"0123456789").unwrap();
        std::fs::write(dir.path().join("secret"), b"no").unwrap();
        let bytes = local(&files, "a/photo.png", 64).await.unwrap();
        assert_eq!(&*bytes, b"0123456789");
        assert!(local(&files, "a/photo.png", 9).await.is_err(), "over the limit");
        assert!(local(&files, "../secret", 64).await.is_err(), "outside the directory");
        assert!(local(&files, "/etc/hostname", 64).await.is_err(), "absolute");
        assert!(local(&files, "", 64).await.is_err());
        assert!(local(&files, "a/missing.png", 64).await.is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path().join("secret"), files.join("link")).unwrap();
            assert!(local(&files, "link", 64).await.is_err(), "a link that leaves the directory");
        }
    }
}
