use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};

pub(super) async fn record(cell: &CellRuntime, v: &Value) -> Result<Value, String> {
    let uid = v["person"].as_str().ok_or("Choose an Actor")?;
    let pool = &cell.engine.store.pool;
    let person = store::records::get(pool, uid)
        .await
        .map_err(strerr)?
        .filter(|r| r.kind == "person")
        .ok_or("No such Actor")?;
    let assertions=store::sqlx::query_as::<_,(String,Option<String>)>(
        "SELECT c.canonical_name,r.head FROM record_assertion_link a JOIN concept c ON c.uid=a.predicate_uid
         LEFT JOIN record r ON r.uid=a.target_uid AND r.deleted_at IS NULL
         WHERE a.subject_uid=? AND a.retracted_at IS NULL ORDER BY a.created_at DESC LIMIT 100"
    ).bind(uid).fetch_all(pool).await.map_err(strerr)?;
    let profile = store::records::get_extension(pool, uid, nucleus::social::PROFILE_NAMESPACE)
        .await
        .map_err(strerr)?
        .unwrap_or_default();
    let published = &profile["published"];
    let mut fields = Value::Null;
    let mut photo = store::sqlx::query_scalar::<_, Vec<u8>>(
        "SELECT picture FROM local_actor_profile WHERE person_uid=? AND picture IS NOT NULL",
    )
    .bind(uid)
    .fetch_optional(pool)
    .await
    .map_err(strerr)?;
    if published["state"] != "withdrawn" && published["fields"].is_object() {
        for key in [
            "name",
            "bio",
            "description",
            "about",
            "location",
            "website",
            "interests",
        ] {
            if let Some(value) = published["fields"][key].as_str() {
                fields[key] = json!(value);
            }
        }
        if photo.is_none()
            && let Some(hash) = published["fields"]["avatar"].as_str()
        {
            photo = store::sqlx::query_scalar(
                "SELECT bytes FROM social_public_asset WHERE hash=? AND length(bytes)<=2097152",
            )
            .bind(hash)
            .fetch_optional(pool)
            .await
            .map_err(strerr)?;
        }
    }
    Ok(
        json!({"assertions":assertions,"public":fields,"body":person.body,"photo":photo.map(|b|STANDARD.encode(b))}),
    )
}

pub(super) async fn save(cell: &CellRuntime, mut v: Value) -> Result<Value, String> {
    let profile = v
        .as_object_mut()
        .and_then(|o| o.remove("profile"))
        .ok_or("Missing profile")?;
    let description = profile["description"].as_str().unwrap_or_default().trim();
    if description.chars().count() > 4096 {
        return Err("Use at most 4096 characters in the description".into());
    }
    let expected = profile["revision"].as_i64().ok_or("Refresh the profile")?;
    let pool = &cell.engine.store.pool;
    let user = match v["action"].as_str() {
        Some("create-user") if expected == 0 => None,
        Some("update-user") => {
            let id = v["user"].as_str().ok_or("Choose a user")?.to_string();
            let revision=store::sqlx::query_scalar::<_,i64>("SELECT coalesce(p.revision,0) FROM person_credential c JOIN actor_organ a ON a.person_uid=c.person_uid JOIN record o ON o.uid=a.organ_uid AND o.slug='local-organ' LEFT JOIN local_actor_profile p ON p.person_uid=c.person_uid WHERE c.person_uid=? AND a.trusted=1").bind(&id).fetch_optional(pool).await.map_err(strerr)?;
            if revision != Some(expected) {
                return Err("This user changed. Reopen the profile before saving.".into());
            }
            Some(id)
        }
        _ => return Err("Choose a local user".into()),
    };
    if v["name"].as_str().is_none_or(|s| s.trim().is_empty()) {
        return Err("Give this user a name".into());
    }
    let picture = if let Some(key) = profile["picture"].as_str() {
        granted(cell, key, Mode::Read, Some(Scope::File))?;
        let bytes = cell
            .engine
            .fetch_bytes(None, key, 2097152)
            .await
            .map_err(strerr)?;
        engine::pictures::check_picture(&bytes).map_err(strerr)?;
        Some(bytes.to_vec())
    } else {
        None
    };
    use lince_fiote_castle::session::iris::{Appearance, Recipe, SCHEMA};
    let registration = user.is_none();
    let pattern = if registration && picture.is_none() && profile["clear"] != true {
        Some(Recipe::read(&profile["iridescence"]).unwrap_or_default())
    } else {
        None
    };
    let replacing = picture.is_some() || profile["clear"] == true;
    let result = act(cell, serde_json::from_value(v).map_err(strerr)?).await?;
    let id = user
        .as_deref()
        .or(result["created"].as_str())
        .ok_or("User creation was not confirmed")?;
    let saved=store::sqlx::query("INSERT INTO local_actor_profile (person_uid,description,picture,revision) VALUES (?,?,?,1)
        ON CONFLICT(person_uid) DO UPDATE SET description=excluded.description,picture=CASE WHEN ? THEN NULL ELSE coalesce(excluded.picture,picture) END,revision=revision+1 WHERE revision=?")
        .bind(id).bind(description).bind(picture).bind(profile["clear"]==true).bind(expected).execute(pool).await.map_err(strerr)?;
    if saved.rows_affected() != 1 {
        return Err("Login saved. Profile changed concurrently. Reopen it to review.".into());
    }
    if pattern.is_some() || replacing {
        let mut appearance = store::records::get_extension(pool, id, SCHEMA)
            .await
            .map_err(strerr)?
            .map(serde_json::from_value::<Appearance>)
            .transpose()
            .map_err(strerr)?
            .unwrap_or_default();
        if appearance.portrait != pattern {
            appearance.portrait = pattern;
            store::records::set_extension(
                pool,
                id,
                SCHEMA,
                &serde_json::to_value(&appearance).map_err(strerr)?,
            )
            .await
            .map_err(strerr)?;
        }
    }
    Ok(result)
}
