use super::*;
use std::collections::BTreeMap;

const MOST: u64 = 2 * 1024 * 1024;

#[derive(Default, Serialize, Deserialize)]
struct Pictures {
    #[serde(default)]
    fiotes: BTreeMap<String, String>,
}

impl Host {
    fn pictures_folder(&self) -> PathBuf {
        self.directory.join("pictures")
    }

    fn pictures_path(&self) -> PathBuf {
        self.directory.join("pictures.json")
    }

    fn pictures(&self) -> Result<Pictures, String> {
        match std::fs::read(self.pictures_path()) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|_| "Cannot read this computer's Fiote pictures.".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Pictures::default()),
            Err(error) => Err(error.to_string()),
        }
    }

    pub(super) fn fiote_pictures(&self) -> BTreeMap<String, String> {
        let folder = self.pictures_folder();
        self.pictures()
            .unwrap_or_default()
            .fiotes
            .into_iter()
            .filter_map(|(fiote, name)| {
                let path = folder.join(name);
                path.is_file()
                    .then(|| (fiote, path.to_string_lossy().into_owned()))
            })
            .collect()
    }

    pub(super) fn fiote_picture(&self, record: &str) -> Option<String> {
        self.fiote_pictures().remove(record)
    }

    pub(super) async fn set_picture(
        &self,
        record: &str,
        picture: Option<PathBuf>,
    ) -> Result<(), String> {
        if !self.is_fiote(record).await? {
            return Err("Choose a Fiote for this picture.".into());
        }
        let chosen = match picture {
            Some(path) => Some(self.copy_picture(record, path).await?),
            None => None,
        };
        let _lock = self.profile_lock.lock().await;
        let mut pictures = self.pictures()?;
        let previous = match &chosen {
            Some(name) => pictures.fiotes.insert(record.into(), name.clone()),
            None => pictures.fiotes.remove(record),
        };
        save(&self.pictures_path(), &pictures)?;
        if let Some(previous) = previous
            && Some(&previous) != chosen.as_ref()
        {
            let _ = std::fs::remove_file(self.pictures_folder().join(previous));
        }
        Ok(())
    }

    async fn copy_picture(&self, record: &str, path: PathBuf) -> Result<String, String> {
        if !path.is_absolute() {
            return Err("Choose the picture's file.".into());
        }
        let bytes = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
            let file = std::fs::File::open(&path).map_err(|_| "Cannot open the picture.")?;
            let metadata = file
                .metadata()
                .map_err(|_| "Cannot read the picture's size.")?;
            if !metadata.is_file() {
                return Err("Choose a picture file.".into());
            }
            if metadata.len() > MOST {
                return Err("Choose a picture of at most 2 MiB.".into());
            }
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut std::io::Read::take(file, MOST + 1), &mut bytes)
                .map_err(|_| "Cannot read the picture.")?;
            if bytes.len() as u64 > MOST {
                return Err("Choose a picture of at most 2 MiB.".into());
            }
            Ok(bytes)
        })
        .await
        .map_err(|_| "Reading the picture stopped.")??;
        let (bytes, kind) = tokio::task::spawn_blocking(move || {
            engine::pictures::check_picture(&bytes).map(|kind| (bytes, kind))
        })
        .await
        .map_err(|_| "Checking the picture stopped.")??;
        let digest = nucleus::fact::sha256_hex(&bytes);
        let name = format!("{record}-{}.{}", &digest[..16], kind.extension());
        let folder = self.pictures_folder();
        std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
        save_bytes(&folder.join(&name), &bytes)?;
        Ok(name)
    }

    pub(super) async fn person_picture(&self, person: &str) -> Option<String> {
        if !nucleus::valid_uid(person, "r") {
            return None;
        }
        let pool = &self.engine.store.pool;
        if let Some(bytes) = store::sqlx::query_scalar::<_, Vec<u8>>(
            "SELECT picture FROM local_actor_profile WHERE person_uid=? AND picture IS NOT NULL",
        )
        .bind(person)
        .fetch_optional(pool)
        .await
        .ok()?
        {
            let hash = nucleus::fact::sha256_hex(&bytes);
            let kind = engine::pictures::picture_kind(&bytes)?;
            let path = self
                .pictures_folder()
                .join("people")
                .join(format!("{hash}.{}", kind.extension()));
            if !path.is_file() {
                std::fs::create_dir_all(path.parent()?).ok()?;
                save_bytes(&path, &bytes).ok()?;
            }
            return Some(path.to_string_lossy().into_owned());
        }
        let profile =
            store::records::get_extension(pool, person, nucleus::social::PROFILE_NAMESPACE)
                .await
                .ok()??;
        let published = &profile["published"];
        if published["state"] == "withdrawn" {
            return None;
        }
        let hash = published["fields"]["avatar"].as_str()?;
        if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let folder = self.pictures_folder().join("people");
        for kind in ["png", "jpg", "webp"] {
            let path = folder.join(format!("{hash}.{kind}"));
            if path.is_file() {
                return Some(path.to_string_lossy().into_owned());
            }
        }
        let bytes: Vec<u8> =
            store::sqlx::query_scalar("SELECT bytes FROM social_public_asset WHERE hash = ?")
                .bind(hash)
                .fetch_optional(pool)
                .await
                .ok()??;
        let kind = engine::pictures::picture_kind(&bytes)?;
        std::fs::create_dir_all(&folder).ok()?;
        let path = folder.join(format!("{hash}.{}", kind.extension()));
        save_bytes(&path, &bytes).ok()?;
        Some(path.to_string_lossy().into_owned())
    }
}

fn save_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let directory = path.parent().ok_or("The pictures folder is missing.")?;
    let mut file = tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.as_file().sync_all().map_err(|e| e.to_string())?;
    file.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}
