// non-lean-yet

use std::{env::var_os, fs, path::PathBuf};

use lince_ailuros::{
    project::{self, FirmwareMode},
    serial::Cancellation,
};

#[test]
#[ignore = "Requires nix develop .#ailuros-rust, ESP Rust installation and a full optimized SDK link; never flashes a device"]
fn exported_iroh_qualification_links_and_produces_guarded_images() {
    let directory = tempfile::tempdir().unwrap();
    let root = var_os("AILUROS_QUALIFICATION_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| directory.path().join("project"));
    project::export_for_board(&root, "goouuu-esp32s3-cam-v1.5").unwrap();
    let artifact = project::iroh::compile_qualification(&root, &Cancellation::default()).unwrap();
    assert_eq!(artifact.mode, FirmwareMode::IrohQualification);
    assert_eq!(artifact.flash_bytes, 16 * 1024 * 1024);
    let images = artifact.verify(&root).unwrap();
    assert_eq!(images.len(), 3);
    assert!(
        artifact
            .images
            .iter()
            .all(|image| [0, 0x8000, 0x10000].contains(&image.offset))
    );
    for name in [
        "iroh/src/lib.rs",
        "iroh/partitions.csv",
        "iroh/rust-toolchain.toml",
    ] {
        let path = root.join(name);
        let original = fs::read(&path).unwrap();
        let mut changed = original.clone();
        changed.push(b'\n');
        fs::write(&path, changed).unwrap();
        assert!(artifact.verify(&root).is_err(), "{name}");
        fs::write(&path, original).unwrap();
    }
    artifact.verify(&root).unwrap();
    eprintln!(
        "Qualification images verified at {} · {}",
        root.display(),
        artifact.fingerprint().unwrap()
    );
}

#[test]
#[ignore = "Requires nix develop .#ailuros-rust and a full optimized SDK link; never flashes a device"]
fn exported_iroh_camera_links_and_preserves_the_enrollment_partition() {
    let directory = tempfile::tempdir().unwrap();
    let root = var_os("AILUROS_CAMERA_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| directory.path().join("project"));
    project::export_for_board(&root, "goouuu-esp32s3-cam-v1.5").unwrap();
    let artifact = project::iroh::compile_camera(&root, &Cancellation::default()).unwrap();
    assert_eq!(artifact.mode, FirmwareMode::IrohCamera);
    assert_eq!(artifact.flash_bytes, 16 * 1024 * 1024);
    assert_eq!(artifact.verify(&root).unwrap().len(), 3);
    assert!(
        artifact
            .images
            .iter()
            .all(|image| [0, 0x8000, 0x10000].contains(&image.offset))
    );
    assert!(
        artifact
            .images
            .iter()
            .any(|image| image.path == "iroh-camera.bin")
    );
    eprintln!(
        "Camera images verified at {} · {}",
        root.display(),
        artifact.fingerprint().unwrap()
    );
}

/// Ailuros 14, existing projects: "Verify that a C3 request cannot silently use it." Run after
/// `exported_iroh_qualification_links_and_produces_guarded_images` on the S3's own worker, which
/// leaves the ESP Rust toolchain `espup` installed there: `LINCE_S3_CARGO` names its `cargo`
/// (`rustup which --toolchain esp-1.93.0.0 cargo`). Stated as a reviewed 1.93.0, it is still
/// refused for every C3 job, before any job starts.
#[test]
#[ignore = "Requires the S3 worker's ESP Rust toolchain; LINCE_S3_CARGO names its cargo"]
fn a_c3_request_refuses_the_s3_workers_own_toolchain() {
    use lince_ailuros::{
        profile,
        project::c3::{self, chain},
    };
    use lince_worker::tool::profile::Profile;
    let cargo = PathBuf::from(var_os("LINCE_S3_CARGO").expect("LINCE_S3_CARGO names its cargo"));
    assert!(cargo.is_file(), "{} is not the S3's cargo", cargo.display());
    let toolchain = cargo.parent().unwrap().parent().unwrap();
    // The SDK uses a custom target and builds std from source. Prove the
    // installed compiler is the one that handles that exact target, even
    // on a worker without precompiled Xtensa libraries.
    let compiler = toolchain.join("bin/rustc");
    assert_eq!(toolchain.file_name().unwrap(), project::iroh::RUST_TOOLCHAIN);
    let version = std::process::Command::new(&compiler).arg("--version").output().unwrap();
    assert!(version.status.success(), "{version:?}");
    let version = String::from_utf8(version.stdout).unwrap();
    assert!(version.trim().ends_with(&format!("({})", project::iroh::RUST_VERSION)), "{version}");
    let target = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("firmware/iroh/targets").join(format!("{}.json", project::iroh::RUST_TARGET));
    let cfg = std::process::Command::new(&compiler)
        .args(["--print", "cfg", "--target"]).arg(target).output().unwrap();
    assert!(cfg.status.success(), "{}", String::from_utf8_lossy(&cfg.stderr));
    let cfg = String::from_utf8(cfg.stdout).unwrap();
    for marker in [r#"target_arch="xtensa""#, r#"target_os="espidf""#] {
        assert!(cfg.lines().any(|line| line == marker), "missing {marker} in {cfg}");
    }
    for id in [c3::VENDOR_CAPABILITY, c3::BUILD_CAPABILITY, "cargo.test"] {
        let refused = c3::own_toolchain(id, &cargo).unwrap_err();
        assert!(refused.contains("S3's ESP Rust toolchain"), "{refused}");
    }
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("firmware/head");
    c3::export(&root, profile::C3_BOARD).unwrap();
    let mut tools = Profile::empty();
    for id in [c3::VENDOR_CAPABILITY, c3::BUILD_CAPABILITY] {
        tools.select(id, cargo.clone()).unwrap();
        assert!(tools.retest(id, Some("1.93.0".into())).unwrap().reviewed);
    }
    let refused = chain::plan(&root, &tools).unwrap_err();
    assert!(refused.contains("S3's ESP Rust toolchain"), "{refused}");
    assert!(!root.join("vendor").exists() && !root.join("target").exists());
}
