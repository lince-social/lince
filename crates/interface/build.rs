fn camera_decoder() {
    println!("cargo:rustc-check-cfg=cfg(lince_vaapi)");
    println!("cargo:rerun-if-changed=camera/vaapi.c");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        return;
    }
    let libs = ["libavcodec", "libavutil", "libva"];
    let mut build = cc::Build::new();
    for name in libs {
        let Ok(lib) = pkg_config::Config::new().cargo_metadata(false).probe(name) else {
            println!("cargo:warning=Camera hardware decoding unavailable without {name} headers");
            return;
        };
        build.includes(lib.include_paths);
    }
    build.file("camera/vaapi.c").compile("lince-camera-vaapi");
    println!("cargo:rustc-link-lib=dl");
    println!("cargo:rustc-link-lib=pthread");
    println!("cargo:rustc-cfg=lince_vaapi");
}

fn workspaces() {
    let root = std::path::Path::new("../../institute/workspaces");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut presets = Vec::new();
    if root.is_dir() {
        for entry in std::fs::read_dir(root).expect("read bundled workspaces") {
            let path = entry.expect("workspace package").path();
            let Some(name) = path
                .file_name()
                .and_then(|v| v.to_str())
                .and_then(|v| v.strip_suffix(".sandbox"))
            else {
                continue;
            };
            let file = path.join("Workspace.lingua");
            if file.is_file() {
                let relative = file.to_string_lossy().replace('\\', "/");
                presets.push(format!("({name:?}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/\", {relative:?})))"));
            }
        }
    }
    presets.sort();
    let output = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(
        output.join("workspaces.rs"),
        format!("&[{}]", presets.join(",\n")),
    )
    .expect("write bundled workspace index");
}

fn main() {
    workspaces();
    camera_decoder();
    let output = std::path::PathBuf::from(
        std::env::var_os("OUT_DIR").expect("Cargo provides the Freedoom output directory"),
    );
    let executable = output.join("lince-freedoom");
    let directory = "freedoom/vendor/engine";
    println!("cargo:rerun-if-changed={directory}");
    println!("cargo:rerun-if-changed=freedoom/host.c");
    if std::env::var("CARGO_CFG_TARGET_OS").expect("Cargo specifies the target family") != "linux" {
        return;
    }
    let mut build = cc::Build::new();
    build.warnings(false);
    for flag in [
        "-O2",
        "-DNORMALUNIX",
        "-DLINUX",
        "-D_DEFAULT_SOURCE",
        "-DDOOMGENERIC_RESX=320",
        "-DDOOMGENERIC_RESY=200",
        "-Werror",
        "-I",
        directory,
    ] {
        build.flag(flag);
    }
    let sources = std::fs::read_to_string(format!("{directory}/SOURCES.txt"))
        .expect("the vendored Freedoom source list is readable");
    for source in sources.lines() {
        build.file(format!("{directory}/{source}"));
    }
    build.file("freedoom/host.c");
    let objects = build.compile_intermediates();
    let compiler = build.get_compiler();
    let mut command = compiler.to_command();
    let staged = output.join("lince-freedoom.next");
    command.args(objects).args(["-lm", "-o"]).arg(&staged);
    let result = command.output().expect("compile Freedoom host");
    assert!(
        result.status.success(),
        "Freedoom host: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    let bytes = std::fs::read(&staged).expect("read compiled Freedoom host");
    if std::fs::read(&executable).ok().as_deref() == Some(&bytes) {
        std::fs::remove_file(staged).expect("remove unchanged staged Freedoom host");
    } else {
        std::fs::rename(staged, executable).expect("publish compiled Freedoom host");
    }
}
