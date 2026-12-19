//! Ailuros 14, existing projects: the old projects, the camera profile, the signing protocol and
//! the S3 worker, kept as compatibility tests. The S3 worker's own builds run in the ignored SDK
//! tests (`sdk_matrix`, `iroh_sdk`, `board_configuration`, `identity_host`,
//! `configuration_host`); these run everywhere and touch no tool or device.

use lince_ailuros::{
    profile::{self, Chip},
    project::{self, port, signing},
    serial::Cancellation,
};

/// The C project as it shipped before the Rust firmware: every file must still be exported.
const C_PROJECT: [&str; 34] = [
    "CMakeLists.txt",
    "cmake/board.cmake",
    "sdkconfig.defaults",
    "dependencies.lock",
    "resources.json",
    "fixtures/decimals.json",
    "main/CMakeLists.txt",
    "main/idf_component.yml",
    "main/main.c",
    "components/lince_core/CMakeLists.txt",
    "components/lince_core/include/lince_core.h",
    "components/lince_core/bootstrap.c",
    "components/lince_core/configuration.c",
    "components/lince_core/identity.c",
    "components/lince_core/verification.c",
    "components/lince_core/network.c",
    "components/lince_core/protocol.c",
    "components/lince_core/outbox.c",
    "components/lince_core/stream.c",
    "components/lince_core/lifecycle.c",
    "components/lince_core/provisioning.c",
    "components/lince_core/test/protocol_test.c",
    "components/lince_core/test/outbox_test.c",
    "components/lince_core/test/lifecycle_test.c",
    "components/lince_camera/camera.c",
    "components/lince_camera/Kconfig",
    "components/lince_camera/include/lince_camera.h",
    "components/lince_workflows/camera.c",
    "components/lince_workflows/scalar.c",
    "components/lince_workflows/custom.c",
    "iroh/Cargo.toml",
    "protocol/src/lib.rs",
    "board.json",
    "lince-firmware.json",
];

const CAMERA: &str = "goouuu-esp32s3-cam-v1.5";

fn exported(board: &str) -> (tempfile::TempDir, port::Old) {
    let folder = tempfile::tempdir().unwrap();
    project::export_for_board(folder.path(), board).unwrap();
    let old = port::open(folder.path()).unwrap();
    (folder, old)
}

fn text<'a>(old: &'a port::Old, path: &str) -> &'a str {
    std::str::from_utf8(&old.files[path]).unwrap()
}

#[test]
fn the_old_s3_projects_export_and_open_as_they_were() {
    for board in [profile::DEFAULT_BOARD, CAMERA] {
        let (folder, old) = exported(board);
        let before = project::source_sha384(folder.path()).unwrap();
        for path in C_PROJECT {
            assert!(old.files.contains_key(path), "{board}: {path}");
        }
        // Byte for byte as shipped, but for the three iroh files whose relative paths the export
        // adjusts.
        for (path, shipped) in project::source_files() {
            if matches!(
                path,
                "iroh/Cargo.toml" | "iroh/.cargo/config.toml" | "iroh/resources.json"
            ) {
                continue;
            }
            assert_eq!(old.files[path], shipped.as_bytes(), "{board}: {path}");
        }
        let package = &old.package;
        assert_eq!(
            (package.version, package.chip.as_str(), package.idf.as_str()),
            (1, "esp32s3", "5.5.2")
        );
        assert_eq!(package.workflows, ["camera", "scalar", "custom", "scalar-demo"]);
        assert_eq!(old.board.chip().unwrap(), Chip::Esp32S3);
        // Opening and reviewing read; they write nothing.
        let _ = port::review(&old);
        assert_eq!(project::source_sha384(folder.path()).unwrap(), before);
        assert_eq!(old.source_sha384, before);
    }
}

#[test]
fn the_camera_profile_reads_with_the_pins_the_c_firmware_tests() {
    let camera = profile::builtin(CAMERA).unwrap();
    assert_eq!(camera.chip().unwrap(), Chip::Esp32S3);
    assert_eq!(camera.minimum_flash_bytes, 16 * 1024 * 1024);
    let psram = camera.psram.as_ref().unwrap();
    assert_eq!(psram.speed_mhz, 80);
    let c = camera.camera.as_ref().unwrap();
    assert_eq!((c.sensor.as_str(), c.xclk_hz), ("ov2640", 8_000_000));
    let pins = serde_json::to_string(&c.pins).unwrap();
    assert_eq!(
        pins,
        concat!(
            r#"{"data":[11,9,8,10,12,18,17,16],"xclk":15,"pclk":13,"vsync":6,"href":7,"#,
            r#""sda":4,"scl":5,"pwdn":-1,"reset":-1}"#
        )
    );
    // The C firmware's own test provisions exactly these pins.
    let (_folder, old) = exported(CAMERA);
    let c_test = text(&old, "components/lince_core/test/protocol_test.c");
    assert!(c_test.contains(&pins.replace('"', "\\\"")), "{pins}");
    // The board the project was exported for is the profile, unchanged.
    let board = serde_json::to_value(&old.board).unwrap();
    assert_eq!(board, serde_json::to_value(&camera).unwrap());
}

#[test]
fn the_signing_protocol_signs_the_bytes_the_c_firmware_and_the_cell_sign() {
    let audience = "0".repeat(64);
    let (device, signal) = ("r_00000000000000000000000001", "r_00000000000000000000000002");
    let mut out = [0_u8; 512];
    let length = signing::Reading {
        audience: &audience,
        device,
        epoch: "1",
        signal,
        sequence: 1,
        issued_at: 1_900_000_000,
        value: "12.5",
    }
    .payload(&mut out)
    .unwrap();
    let reading = std::str::from_utf8(&out[..length]).unwrap().to_owned();
    let length = signing::Stream {
        audience: &audience,
        device,
        epoch: "1",
        signal,
        challenge: &audience,
    }
    .payload(&mut out)
    .unwrap();
    let stream = std::str::from_utf8(&out[..length]).unwrap().to_owned();

    // The C firmware: its format strings, and its own test's expected payloads.
    let (_folder, old) = exported(profile::DEFAULT_BOARD);
    let protocol_c = text(&old, "components/lince_core/protocol.c");
    assert!(protocol_c.contains(
        r#""lince-ailuros-v1\n%s\n%s\n%s\n%s\n%" PRIu64 "\n%" PRId64 "\n%s\n""#
    ));
    assert!(protocol_c.contains(r#""lince-ailuros-stream-v1\n%s\n%s\n%s\n%s\n%s\npublish\n""#));
    let c_test = text(&old, "components/lince_core/test/protocol_test.c");
    for payload in [&reading, &stream] {
        let quoted = format!("\"{}\"", payload.replace('\n', "\\n"));
        assert!(c_test.contains(&quoted), "{quoted}");
    }

    // The Cell: the payloads its own tests pin.
    let cell = include_str!("../../engine/tests/signal_endpoints.rs");
    let pinned = "lince-ailuros-v1\\n{}\\nr_00000000000000000000000001\\n1\\n\
                  r_00000000000000000000000002\\n1\\n1900000000\\n12.5\\n";
    assert!(cell.contains(pinned), "{pinned}");
    assert_eq!(
        reading,
        format!(
            "lince-ailuros-v1\n{audience}\n{device}\n1\n{signal}\n1\n1900000000\n12.5\n"
        )
    );
    assert!(cell.contains("lince-ailuros-stream-v1\\n{}\\n{}\\n1\\n{}\\n{}\\npublish\\n"));
    assert_eq!(
        stream,
        format!("lince-ailuros-stream-v1\n{audience}\n{device}\n1\n{signal}\n{audience}\npublish\n")
    );

    // The decimal rule: the fixture the C firmware, the host and the Cell share.
    let cases: Vec<serde_json::Value> =
        serde_json::from_str(text(&old, "fixtures/decimals.json")).unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        assert_eq!(
            signing::decimal_valid(case["value"].as_str().unwrap()),
            case["accepted"].as_bool().unwrap(),
            "{case}"
        );
    }
}

#[test]
fn the_s3_worker_keeps_its_bounds_and_refuses_the_rust_port_by_name() {
    // The S3's install bounds and Rust target, as the worker and its SDK tests rely on them.
    assert_eq!(project::installable_offsets(Chip::Esp32S3), [0, 0x8000, 0x10000]);
    assert_eq!(
        project::protected_storage(Chip::Esp32S3),
        [(0x9000, 0x6000), (0xf000, 0x1000)]
    );
    assert_eq!(profile::architecture(Chip::Esp32S3).target, "xtensa-esp32s3-espidf");
    assert_eq!(project::iroh::RUST_TARGET, "xtensa-esp32s3-espidf");
    assert_eq!(project::iroh::RUST_TOOLCHAIN, "esp-1.93.0.0");
    assert!(project::export_for_board(tempfile::tempdir().unwrap().path(), profile::C3_BOARD)
        .is_err());

    // The port of an old project is the C3's: the S3 worker refuses it by name before any tool.
    let (folder, old) = exported(CAMERA);
    let reviewed = port::review(&old);
    let scratch = tempfile::tempdir().unwrap();
    let rust = scratch.path().join("port");
    port::write(folder.path(), &reviewed, &rust).unwrap();
    for refused in [
        project::compile(&rust, project::Toolchain::Environment, &Cancellation::default()),
        project::compile_tests(&rust, project::Toolchain::Environment, &Cancellation::default()),
    ] {
        let refused = refused.unwrap_err();
        assert!(refused.contains("ESP32-S3 only"), "{refused}");
        assert!(refused.contains("esp32c3"), "{refused}");
    }
    assert!(!rust.join("build").exists());
    // ... and the old project the worker builds is still the S3 project it was.
    assert_eq!(project::board(folder.path()).unwrap().chip, "esp32s3");
    assert_eq!(project::source_sha384(folder.path()).unwrap(), old.source_sha384);
}
