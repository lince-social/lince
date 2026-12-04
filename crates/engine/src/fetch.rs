//! The bytes of a resource a Record names, for a local interface (requirements 01 §7.5): a
//! description asset (`asset:<record>/<digest>`), a file — in Lince's data folder
//! (`files/<path>`) or inside a file grant (`file:<token>[/<path>]`, [`crate::file_grants`]) —
//! or a web address. At most [`LOCAL_LIMIT`] from this machine and [`REMOTE_LIMIT`] from the
//! web, and never more than the caller asks for. Files are saved back with
//! [`Engine::save_file`].

use std::sync::Arc;
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use nucleus::description_asset::{Request, Response, parse_reference};

use crate::file_grants::{self, SaveOutcome};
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
        if file_grants::is_file_source(source) {
            if actor.is_some() {
                return Err(EngineError::Forbidden(
                    "Local files are read for the local interface only".into(),
                ));
            }
            let grants = self.file_grants.clone();
            let source = source.to_owned();
            let limit = max_bytes.min(LOCAL_LIMIT);
            return tokio::task::spawn_blocking(move || grants.read_blocking(&source, limit))
                .await
                .map_err(|error| refused(format!("The file could not be read: {error}")))?;
        }
        Err(refused("This resource cannot be fetched"))
    }

    /// Replaces a file whole with `bytes` (`05u` #40): `target` is a file source as
    /// [`Engine::fetch_bytes`] takes it, in Lince's data folder or inside a read-write grant.
    /// Written only if the file on disk hashes (XXH3-64, [`file_grants::content_hash`]) to
    /// `expect`, the bytes it was opened with; `None` creates it and is refused if it exists. At
    /// most [`file_grants::FILE_LIMIT`]. Through a temporary file beside it, flushed, renamed over
    /// it, the folder flushed. The local interface's alone.
    pub async fn save_file(
        &self,
        actor: Option<&str>,
        target: &str,
        bytes: Arc<[u8]>,
        expect: Option<u64>,
    ) -> SaveOutcome {
        if actor.is_some() {
            return SaveOutcome::Refused(
                "Local files are written for the local interface only".into(),
            );
        }
        if !file_grants::is_file_source(target) {
            return SaveOutcome::Refused("This is not a file".into());
        }
        let grants = self.file_grants.clone();
        let target = target.to_owned();
        tokio::task::spawn_blocking(move || grants.save_blocking(&target, &bytes, expect))
            .await
            .unwrap_or_else(|error| SaveOutcome::Failed(error.to_string()))
    }
}

/// A web resource, read as it arrives and abandoned once it passes `limit`.
async fn remote(url: &str, limit: u64) -> Result<Arc<[u8]>, EngineError> {
    let failed =
        |error: reqwest::Error| refused(format!("The resource could not be fetched: {error}"));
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
    if response
        .content_length()
        .is_some_and(|length| length > limit)
    {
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
