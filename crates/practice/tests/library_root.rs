//! A program that sets the content library's root (`content::set_library_root`) loads the external
//! handbook without reading or writing `$XDG_CONFIG_HOME/lince`. The configuration directory holds a
//! catalogue and a reference list that make any read of them fail the load (the control run, without
//! a root, shows that they do); with the root set the handbook loads, nothing in the configuration
//! directory is added or changed, and the catalogue is kept under the root instead. Each run is a
//! child process: the content and the root are loaded and set once per process.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

const TEST: &str = "a_library_root_keeps_the_configuration_directory_untouched";

/// Every file under `dir` with its bytes, by its path relative to `dir`, in order.
fn contents(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(d) = pending.pop() {
        for entry in std::fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let bytes = std::fs::read(&path).unwrap();
                out.push((path.strip_prefix(dir).unwrap().to_path_buf(), bytes));
            }
        }
    }
    out.sort();
    out
}

/// A configuration directory whose library catalogue and references cannot be read.
fn poisoned(config: &Path) {
    let files = config.join("lince/files");
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(files.join("catalogue.json"), b"not a catalogue").unwrap();
    std::fs::write(files.join("references.json"), b"not a reference list").unwrap();
}

#[test]
fn a_library_root_keeps_the_configuration_directory_untouched() {
    if let Ok(mode) = std::env::var("LINCE_LIBRARY_ROOT_TEST_MODE") {
        if mode == "control" {
            assert!(
                lince_practice::content::publication().is_err(),
                "without a root the library reads the configuration directory"
            );
            return;
        }
        let root = PathBuf::from(std::env::var("LINCE_LIBRARY_ROOT_TEST_DIR").unwrap());
        lince_practice::content::set_library_root(root.clone()).unwrap();
        let publication = lince_practice::content::publication()
            .unwrap()
            .expect("the handbook");
        assert!(!publication.documents.is_empty());
        assert!(!lince_practice::practice::lessons().is_empty());
        assert_eq!(
            lince_practice::content::set_library_root(root.clone()),
            Err(root),
            "set once, before the content loads"
        );
        return;
    }
    let content = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../institute/trails");
    let base = std::env::temp_dir().join(format!("lince-library-root-test-{}", std::process::id()));
    let run = |mode: &str, config: &Path, root: &Path| {
        let result = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture"])
            .env("LINCE_LIBRARY_ROOT_TEST_MODE", mode)
            .env("LINCE_LIBRARY_ROOT_TEST_DIR", root)
            .env("LINCE_CONTENT", &content)
            .env("XDG_CONFIG_HOME", config)
            .env("HOME", base.join("home"))
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{mode}: {}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    };
    let control = base.join("control");
    poisoned(&control);
    run("control", &control, &base.join("unused"));
    let config = base.join("config");
    poisoned(&config);
    let before = contents(&config);
    let root = base.join("library");
    run("root", &config, &root);
    assert_eq!(
        contents(&config),
        before,
        "nothing written to the configuration directory"
    );
    assert!(
        root.join("files/catalogue.json").is_file(),
        "the catalogue is kept under the root"
    );
    std::fs::remove_dir_all(&base).unwrap();
}
