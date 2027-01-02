use super::{Outcome, Reply};
use crate::adapter::sync::granted;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use engine::file_grants::{Mode, Scope};
use lince_fiote_castle::session::iris::{Appearance, LIBRARY, Library, Request, Response, SCHEMA};
use std::sync::Arc;

fn err(e: impl std::fmt::Display) -> Arc<str> {
    e.to_string().into()
}

pub(super) async fn execute(cell: cell::CellRuntime, body: String) -> Outcome {
    if body.len() > 4 * 1024 * 1024 {
        return Err("Appearance request is too large.".into());
    }
    let req: Request = serde_json::from_str(&body).map_err(err)?;
    let pool = &cell.engine.store.pool;
    let owner = store::organs::local(pool)
        .await
        .map_err(err)?
        .ok_or("Create the local Organ first.")?
        .uid;
    let read = |key: &str| granted(&cell, key, Mode::Read, Some(Scope::File)).map_err(err);
    let mut result = Response {
        owner: owner.clone(),
        target: String::new(),
        appearance: Appearance::default(),
        library: None,
        picture: None,
        path: None,
    };
    let target = match &req {
        Request::Load(id) if !id.is_empty() => id.clone(),
        Request::Apply { target, .. } => target.clone(),
        _ => owner.clone(),
    };
    match &req {
        Request::Apply { owner: id, .. }
        | Request::Upload { owner: id, .. }
        | Request::Library { owner: id, .. }
            if *id != owner =>
        {
            return Err("Account changed. Reopen the editor.".into());
        }
        _ => {}
    }
    if !nucleus::valid_uid(&target, "r") {
        return Err("Unknown actor.".into());
    }
    let library = || async {
        let v = store::records::get_extension(pool, &owner, LIBRARY)
            .await
            .map_err(err)?;
        let lib = match v {
            Some(v) => serde_json::from_value::<Library>(v).map_err(err)?,
            None => Library::default(),
        };
        if !lib.valid() {
            return Err(Arc::<str>::from("Unsupported local preset library."));
        }
        Ok(lib)
    };
    match req {
        Request::Media(key) => result.path = Some(read(&key)?),
        Request::Export { key, recipe } => {
            if !recipe.valid() {
                return Err("Invalid pattern.".into());
            }
            let path = granted(&cell, &key, Mode::Create, Some(Scope::File)).map_err(err)?;
            tokio::task::spawn_blocking(move || -> Result<(), Arc<str>> {
                use std::io::Write;
                let bytes = lince_fiote_castle::session::iris::png(&recipe).map_err(err)?;
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .map_err(err)?;
                file.write_all(&bytes).map_err(err)
            })
            .await
            .map_err(err)??;
        }
        Request::Library { library: lib, .. } => {
            static WRITE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
            let _guard = WRITE.lock().await;
            if !lib.valid() || library().await?.revision.checked_add(1) != Some(lib.revision) {
                return Err("The preset library changed. Reopen Xeno before saving.".into());
            }
            store::records::set_extension_raw(
                pool,
                &owner,
                LIBRARY,
                &serde_json::to_value(&lib).map_err(err)?,
            )
            .await
            .map_err(err)?;
            result.library = Some(lib);
        }
        req => {
            let mut look = match store::records::get_extension(pool, &target, SCHEMA)
                .await
                .map_err(err)?
            {
                Some(v) => serde_json::from_value::<Appearance>(v).map_err(err)?,
                None => Appearance::default(),
            };
            if !look.valid() {
                return Err("Unsupported appearance version or invalid pattern.".into());
            }
            match req {
                Request::Load(_) => {
                    if target == owner {
                        result.library = Some(library().await?)
                    }
                }
                Request::Apply { mut value, .. } => {
                    if !value.valid() {
                        return Err("Invalid pattern or mapping.".into());
                    }
                    if target != owner {
                        let local:bool=store::sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM record r JOIN record_extension e ON e.record_uid=r.uid LEFT JOIN actor_organ a ON a.person_uid=r.uid WHERE r.uid=? AND r.deleted_at IS NULL AND e.namespace='lince.fiote' AND (a.organ_uid IS NULL OR a.organ_uid=?))").bind(&target).bind(&owner).fetch_one(pool).await.map_err(err)?;
                        if !local {
                            return Err(
                                "Only your own picture and local Fiotes can be edited.".into()
                            );
                        }
                        value.coat = look.coat;
                        value.placement = look.placement;
                    }
                    store::records::set_extension(
                        pool,
                        &target,
                        SCHEMA,
                        &serde_json::to_value(&value).map_err(err)?,
                    )
                    .await
                    .map_err(err)?;
                    look = value;
                }
                Request::Upload { bytes, .. } => {
                    let photo = STANDARD.decode(bytes).map_err(err)?;
                    if photo.len() > 2097152 {
                        return Err("Choose a shorter clip or a smaller picture.".into());
                    }
                    let valid = matches!(
                        image::guess_format(&photo),
                        Ok(image::ImageFormat::Gif
                            | image::ImageFormat::Png
                            | image::ImageFormat::Jpeg
                            | image::ImageFormat::WebP)
                    );
                    if !valid {
                        return Err("Unsupported image.".into());
                    }
                    look.portrait = None;
                    let mut tx = pool.begin().await.map_err(err)?;
                    store::records::set_extension_on(
                        &mut tx,
                        &owner,
                        SCHEMA,
                        &serde_json::to_value(&look).map_err(err)?,
                    )
                    .await
                    .map_err(err)?;
                    store::sqlx::query("INSERT INTO local_actor_profile(person_uid,picture,revision) VALUES(?,?,1) ON CONFLICT(person_uid) DO UPDATE SET picture=excluded.picture,revision=revision+1").bind(&owner).bind(photo).execute(&mut *tx).await.map_err(err)?;
                    tx.commit().await.map_err(err)?;
                }
                _ => unreachable!(),
            }
            if look.portrait.is_none() {
                result.picture=store::sqlx::query_scalar::<_,Vec<u8>>("SELECT picture FROM local_actor_profile WHERE person_uid=? AND picture IS NOT NULL").bind(&target).fetch_optional(pool).await.map_err(err)?.map(Arc::from);
            }
            if look.portrait.is_none()
                && result.picture.is_none()
                && let Some(public) =
                    store::records::get_extension(pool, &target, nucleus::social::PROFILE_NAMESPACE)
                        .await
                        .map_err(err)?
                && public["published"]["state"] != "withdrawn"
                && let Some(hash) = public["published"]["fields"]["avatar"].as_str()
            {
                result.picture = store::sqlx::query_scalar::<_, Vec<u8>>(
                    "SELECT bytes FROM social_public_asset WHERE hash=? AND length(bytes)<=2097152",
                )
                .bind(hash)
                .fetch_optional(pool)
                .await
                .map_err(err)?
                .map(Arc::from);
            }
            result.target = target;
            result.appearance = look;
        }
    }
    Ok(Some(Reply::new(result)))
}
