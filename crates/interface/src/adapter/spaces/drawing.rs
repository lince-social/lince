use super::super::runs::{Run, RunCtx, Work};
use crate::bus::Reply;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use lince_spaces::drawing::{self, Asset, Command, Drawing, Format};
use nucleus::description_asset::{self as domain, Kind, Request, Response};
use std::sync::Arc;

enum Job {
    Read(String, String),
    Store(String, Format, Drawing),
}
pub fn run(
    spec: &str,
    _: Option<&str>,
    uid: &dyn Fn(u64) -> Option<String>,
) -> Option<Result<Box<dyn Run>, String>> {
    let raw = spec.strip_prefix(drawing::PREFIX)?;
    Some((|| {
        if raw.len() > 4 * 1024 * 1024 {
            return Err("Drawing exceeds 4 MiB".into());
        }
        let job = match serde_json::from_str(raw).map_err(|e| e.to_string())? {
            Command::Get(source) => {
                let (record, hash) =
                    domain::parse_reference(&source).ok_or("Invalid description asset")?;
                Job::Read(record.into(), hash.into())
            }
            Command::Put {
                record,
                format,
                drawing,
            } => {
                drawing.validate()?;
                Job::Store(
                    uid(record).ok_or("Description unavailable")?,
                    format,
                    drawing,
                )
            }
        };
        Ok(Box::new(job) as Box<dyn Run>)
    })())
}
impl Run for Job {
    fn start(self: Box<Self>, engine: Arc<engine::Engine>, ctx: RunCtx) -> Work {
        Box::pin(async move {
            let (record, request) = match *self {
                Job::Read(record, asset) => (record.clone(), Request::Get { record, asset }),
                Job::Store(record, format, drawing) => {
                    let data = tokio::task::spawn_blocking(move || {
                        drawing::raster::encode(&drawing, format)
                    })
                    .await
                    .map_err(|e| e.to_string())??;
                    if ctx.stopped() {
                        return Err("Drawing save cancelled".into());
                    }
                    if data.len() > domain::MAX_BYTES {
                        return Err("Encoded drawing exceeds 4 MiB".into());
                    }
                    let kind = match format {
                        Format::Drawing => Kind::Drawing,
                        Format::Png => Kind::Png,
                        Format::Webp => Kind::Webp,
                    };
                    (
                        record.clone(),
                        Request::Put {
                            record,
                            kind,
                            data_base64: STANDARD.encode(data),
                        },
                    )
                }
            };
            let asset = match engine
                .description_asset(None, request)
                .await
                .map_err(|e| e.to_string())?
            {
                Response::Stored { asset } => Asset::Stored(domain::reference(&record, &asset)),
                Response::Data { kind, data_base64 } => {
                    let bytes = STANDARD.decode(data_base64).map_err(|e| e.to_string())?;
                    if kind == Kind::Drawing {
                        tokio::task::spawn_blocking(move || {
                            let drawing: Drawing =
                                serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                            let png = drawing::raster::encode(&drawing, Format::Png)?;
                            Ok::<_, String>(Asset::Drawing(drawing, png.into()))
                        })
                        .await
                        .map_err(|e| e.to_string())??
                    } else {
                        Asset::Picture(bytes.into())
                    }
                }
            };
            Ok(Some(Reply::new(asset)))
        })
    }
}
