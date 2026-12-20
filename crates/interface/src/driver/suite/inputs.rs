//! Only a successful producer can supply files. The transfer area is outside
//! both scratch installations. Independent readers see the same immutable bytes
//! even if an earlier recipient edits its own copy.
use std::{
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};

use super::super::archive;
use super::case::{Case, GrantMode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const MAX: u64 = 256 * 1024 * 1024;

fn key(producer: &str, grant: &str) -> String {
    format!(
        "{:x}",
        Sha256::digest(format!("{producer}\0{grant}").as_bytes())
    )
}

fn place(root: &Path, grant: &str) -> Result<PathBuf, String> {
    let mut file = root.to_path_buf();
    for part in Path::new(grant).components() {
        let Component::Normal(part) = part else {
            return Err("A transfer names only a relative file".into());
        };
        file.push(part);
        match file.symlink_metadata() {
            Ok(m) if m.file_type().is_symlink() => {
                return Err(format!("A link cannot supply {grant}"));
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("{grant} · {e}"));
            }
            _ => {}
        }
    }
    if file == root {
        return Err("A transfer needs a file name".into());
    }
    Ok(file)
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX {
        return Err("A transfer requires a bounded regular file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(MAX + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 != meta.len() {
        return Err("Input changed during transfer".into());
    }
    Ok(bytes)
}

fn store(path: &Path, data: &[u8]) -> Result<(), String> {
    let folder = path.parent().ok_or("Transfer has no parent folder")?;
    fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    fs::File::create_new(path)
        .and_then(|mut f| f.write_all(data))
        .map_err(|e| e.to_string())
}

fn check(path: &str, data: &[u8]) -> Result<Value, String> {
    let mut meta =
        json!({"path":path,"bytes":data.len(),"sha256":format!("{:x}",Sha256::digest(data))});
    if path.ends_with(".ailuros") {
        let opened = archive::read(data).map_err(|e| format!("Cannot deliver {path} · {e}"))?;
        meta["project"] = json!(opened.project);
        meta["revision"] = json!(opened.revision);
    }
    Ok(meta)
}

#[derive(PartialEq)]
enum Transfer {
    File(Vec<u8>),
    Folder(std::collections::BTreeMap<String, Vec<u8>>),
}

impl Transfer {
    fn load(source: &Path, name: &str) -> Result<(Self, Value), String> {
        if !source.is_dir() {
            let bytes = read(source)?;
            let metadata = check(name, &bytes)?;
            return Ok((Self::File(bytes), metadata));
        }
        // Only project members may travel. Reuse the bounded, link-free
        // directory walk, then apply the driver's own manifest reader.
        use lince_ailuros_package::{Directory, MANIFEST_NAME, PackagePath, Source};
        let dir = Directory::new(source).map_err(|e| e.to_string())?;
        let mut files = std::collections::BTreeMap::new();
        let mut total = 0u64;
        for path in dir.members().map_err(|e| e.to_string())? {
            PackagePath::read(&path).map_err(|e| e.to_string())?;
            let bytes = read(&place(source, &path)?)?;
            total += bytes.len() as u64;
            if total > MAX {
                return Err("The unpacked project exceeds the transfer limit.".into());
            }
            files.insert(path, bytes);
        }
        let (project, revision) = archive::inventory(&files)?;
        // After verification the manifest pins every member, including its name.
        let digest = format!("{:x}", Sha256::digest(&files[MANIFEST_NAME]));
        let meta = json!({"path":name,"bytes":total,"sha256":digest,
            "digest_of":"manifest.json","members":files.len(), "project":project,"revision":revision});
        Ok((Self::Folder(files), meta))
    }

    fn save(&self, dest: &Path) -> Result<(), String> {
        match self {
            Self::File(bytes) => store(dest, bytes),
            Self::Folder(files) => {
                let parent = dest.parent().ok_or("Transfer folder has no parent")?;
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                fs::create_dir(dest).map_err(|e| e.to_string())?;
                for (name, bytes) in files {
                    store(&place(dest, name)?, bytes)?;
                }
                Ok(())
            }
        }
    }
}

pub(super) fn collect(
    case: &Case,
    home: &Path,
    bank: &Path,
    executable: Option<&str>,
) -> Result<Vec<Value>, String> {
    if case.offline != executable.is_some() || executable.is_some_and(|s| !super::offline::valid(s))
    {
        return Err("The transfer and installed executable record disagree.".into());
    }
    let mut delivered = vec![];
    // A recipient can publish its own revised copy to the next installation.
    // Its producer's original remains in a different transfer slot.
    for grant in case.grants.iter().filter(|g| g.mode != GrantMode::Read) {
        let source = place(home, &grant.path)?;
        if !source.try_exists().map_err(|e| e.to_string())? && grant.mode == GrantMode::Create {
            continue;
        }
        let (data, mut meta) = Transfer::load(&source, &grant.path)?;
        match (&data, grant.mode) {
            (Transfer::File(_), GrantMode::Unpacked) | (Transfer::Folder(_), GrantMode::Create) => {
                return Err(format!("{} has the wrong transfer type", grant.path));
            }
            _ => {}
        }
        if let Some(digest) = executable {
            meta["executable_sha256"] = json!(digest);
        }
        let saved = bank.join(key(&case.name, &grant.path));
        data.save(&saved)?;
        store(
            &saved.with_extension("json"),
            &serde_json::to_vec(&meta).map_err(|e| e.to_string())?,
        )?;
        delivered.push(meta);
    }
    Ok(delivered)
}

pub(super) fn supply(case: &Case, bank: &Path, home: &Path) -> Result<Vec<Value>, String> {
    let mut inputs = vec![];
    for grant in case.input_grants() {
        let mut found = None;
        for name in &case.after {
            let file = bank.join(key(name, &grant.path));
            if file.try_exists().map_err(|e| e.to_string())?
                && found.replace((name, file)).is_some()
            {
                return Err(format!("Several prerequisites supply {}", grant.path));
            }
        }
        let (producer, file) =
            found.ok_or_else(|| format!("No verified prerequisite supplied {}", grant.path))?;
        let (data, mut meta) = Transfer::load(&file, &grant.path)?;
        let kept: Value = serde_json::from_slice(&read(&file.with_extension("json"))?)
            .map_err(|e| e.to_string())?;
        if let Some(digest) = kept["executable_sha256"]
            .as_str()
            .filter(|s| super::offline::valid(s))
        {
            meta["executable_sha256"] = json!(digest);
        } else if case.offline {
            return Err(format!(
                "No offline executable was recorded by {producer} for {}",
                grant.path
            ));
        }
        if meta != kept {
            return Err(format!(
                "{} changed after {producer} supplied it",
                grant.path
            ));
        }
        let copy = place(home, &grant.path)?;
        data.save(&copy)?;
        if Transfer::load(&copy, &grant.path)?.0 != data {
            return Err(format!("{} did not copy intact", grant.path));
        }
        meta["producer"] = json!(producer);
        inputs.push(meta);
    }
    Ok(inputs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::case::parse;

    #[test]
    fn an_unpacked_transfer_is_checked_and_replayed_from_its_own_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let bank = root.join("bank");
        let sender = root.join("sender");
        let folder = sender.join("work");
        let source = parse(
            "source.case",
            "case source\nrecipient\ngrant unpacked \"work\"\nkey Tab\n",
        )
        .unwrap();
        let next = parse(
            "next.case",
            "case next\nrecipient\nafter \"source\"\ngrant write \"work\"\nrelaunch\n",
        )
        .unwrap();
        assert_eq!(source.input_grants().count(), 0);
        let sheet = "electronics/main.kicad_sch";
        let bytes = b"(kicad_sch)";
        store(&folder.join(sheet), bytes).unwrap();
        let digest = format!("{:x}", Sha256::digest(bytes));
        let manifest = json!({
            "format":"ailuros", "project":"P", "revision":"first",
            "files":[{"path":sheet,"sha256":digest}]
        });
        store(
            &folder.join("manifest.json"),
            &serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        store(&folder.join("unreviewed"), b"stray").unwrap();
        assert!(collect(&source, &sender, &bank, None).is_err());
        fs::remove_file(folder.join("unreviewed")).unwrap();
        let sent = collect(&source, &sender, &bank, None).unwrap();
        assert_eq!(sent[0]["members"], 2);
        fs::remove_dir_all(&sender).unwrap();
        let a = root.join("a");
        let b = root.join("b");
        let first = supply(&next, &bank, &a).unwrap();
        assert_eq!(first[0]["revision"], "first");
        fs::write(a.join("work").join(sheet), b"local edit").unwrap();
        let second = supply(&next, &bank, &b).unwrap();
        assert_eq!(first, second);
        assert_eq!(
            fs::read(b.join("work").join(sheet)).unwrap().as_slice(),
            bytes
        );
        fs::write(bank.join(key("source", "work")).join(sheet), b"changed").unwrap();
        assert!(supply(&next, &bank, &root.join("third")).is_err());
    }

    #[test]
    fn each_recipient_needs_its_named_verified_input() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let bank = root.join("transfer");
        let sender = root.join("sender");
        let a = root.join("first");
        let b = root.join("second");
        let name = "result/input.bin";
        let producer = parse(
            "sender.case",
            "case sender\nrecipient\ngrant create \"result/input.bin\"\nkey Tab\n",
        )
        .unwrap();
        let receiver=parse("reader.case","case reader\nafter \"sender\"\nrecipient\ngrant write \"result/input.bin\"\nrelaunch\n").unwrap();
        assert!(supply(&receiver, &bank, &a).is_err());
        store(&sender.join(name), b"accepted").unwrap();
        store(&sender.join("journal"), b"private").unwrap();
        let evidence = collect(&producer, &sender, &bank, None).unwrap();
        assert_eq!(evidence.len(), 1);
        fs::remove_dir_all(&sender).unwrap();
        assert_eq!(
            supply(&receiver, &bank, &a).unwrap()[0]["producer"],
            "sender"
        );
        fs::write(a.join(name), b"edited").unwrap();
        collect(&receiver, &a, &bank, None).unwrap();
        let next = parse(
            "next.case",
            "case next\nafter \"reader\"\nrecipient\ngrant read \"result/input.bin\"\nrelaunch\n",
        )
        .unwrap();
        let c = root.join("offline");
        supply(&next, &bank, &c).unwrap();
        assert_eq!(read(&c.join(name)).unwrap(), b"edited");
        supply(&receiver, &bank, &b).unwrap();
        assert_eq!(read(&b.join(name)).unwrap(), b"accepted");
        assert!(!b.join("journal").exists());
        assert!(supply(&receiver, &bank, &a).is_err());
        fs::write(bank.join(key("sender", name)), b"modified").unwrap();
        assert!(supply(&receiver, &bank, &root.join("third")).is_err());
    }
}
