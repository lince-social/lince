// non-lean-yet
// Scope: fn tool_identity, fn main.
// BeautifulRust (baseline lines):
// - [Clippy: clippy::indexing_slicing] Verify bounds or use checked access on fallible inputs.
//   Sites 47.
// - [review: §3 Ownership] Check clones for ownership transfer or a borrow. Sites 93.
// - [Clippy: clippy::expect_used] Check the stated invariant and handle reachable failures. Sites
//   38, 40, 42, 47, 57, 66, 73, 82, 85, 143, 145, 158, 161.
// - [Clippy: clippy::missing_assert_message] assert without any message. Sites 67.
// - [review: §5 Panics] Check expect invariants and diagnostic context. Sites expect (43).

use std::{
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
};

fn tool_identity(program: &Path) -> Option<String> {
    let path = if program.components().count() > 1 {
        program.to_path_buf()
    } else {
        std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|directory| directory.join(program))
            .find(|path| {
                let Ok(metadata) = std::fs::metadata(path) else {
                    return false;
                };
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
                }
                #[cfg(not(unix))]
                {
                    metadata.is_file()
                }
            })?
    };
    println!("cargo:rerun-if-changed={}", path.display());
    let canonical = std::fs::canonicalize(&path).ok()?;
    let metadata = std::fs::metadata(&canonical).ok()?;
    Some(format!(
        "{canonical:?}\0{:?}\0{}",
        metadata.modified().ok()?,
        metadata.len()
    ))
}

fn main() {
    sensei::teach(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    println!("cargo:rerun-if-changed=src/grammar.rs");
    let output = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let mut generator = std::collections::hash_map::DefaultHasher::new();
    std::fs::read(std::env::current_exe().expect("parser generator path"))
        .expect("parser generator identity")
        .hash(&mut generator);
    let generator = generator.finish().to_string();
    for grammar in rust_sitter_tool::generate_grammars(&PathBuf::from("src/grammar.rs")) {
        let name = grammar["name"].as_str().expect("grammar name").to_string();
        let directory = output.join(&name);
        let grammar = grammar.to_string();
        let inputs = [include_str!("build.rs"), &generator, &grammar].join("\0");
        let stamp = directory.join("parser.inputs");
        if std::fs::read_to_string(&stamp).ok().as_deref() != Some(&inputs)
            || !directory.join("parser.c").is_file()
            || !directory.join("tree_sitter/parser.h").is_file()
        {
            if stamp.exists() {
                std::fs::remove_file(&stamp).expect("invalidate parser inputs");
            }
            let mut diagnostics = Vec::new();
            let (generated_name, source) = tree_sitter_generate::generate_parser_for_grammar(
                &grammar,
                Some((0, 25, 2)),
                tree_sitter_generate::OptLevel::default(),
                &mut diagnostics,
            )
            .expect("generate Lingua parser");
            assert_eq!(generated_name, name);
            assert!(
                diagnostics.is_empty(),
                "parser diagnostics: {diagnostics:?}"
            );
            std::fs::create_dir_all(directory.join("tree_sitter"))
                .expect("create parser directory");
            for (path, bytes) in [
                (directory.join("parser.c"), source.as_bytes()),
                (
                    directory.join("tree_sitter/parser.h"),
                    tree_sitter_generate::PARSER_HEADER.as_bytes(),
                ),
            ] {
                if std::fs::read(&path).ok().as_deref() != Some(bytes) {
                    std::fs::write(path, bytes).expect("write generated parser source");
                }
            }
            std::fs::write(&stamp, &inputs).expect("write parser inputs");
        }
        let archive = output.join(format!("lib{name}.a"));
        let msvc_archive = output.join(format!("{name}.lib"));
        let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
        for path in [
            directory.join("parser.c"),
            directory.join("tree_sitter/parser.h"),
            archive.clone(),
        ] {
            println!("cargo:rerun-if-changed={}", path.display());
        }
        if msvc {
            println!("cargo:rerun-if-changed={}", msvc_archive.display());
        }
        let mut build = cc::Build::new();
        build
            .std("c11")
            .opt_level(2)
            .warnings_into_errors(true)
            .flag_if_supported("-Wno-unused-label")
            .flag_if_supported("-Wno-unused-parameter")
            .flag_if_supported("-Wno-unused-but-set-variable")
            .flag_if_supported("-Wno-trigraphs")
            .include(&directory)
            .file(directory.join("parser.c"));
        let compiler = build.get_compiler();
        let archiver = build.get_archiver();
        let tools = [
            tool_identity(compiler.path()),
            tool_identity(Path::new(archiver.get_program())),
        ];
        let environment: Vec<_> = [
            "PATH",
            "CPATH",
            "C_INCLUDE_PATH",
            "LIBRARY_PATH",
            "COMPILER_PATH",
            "GCC_EXEC_PREFIX",
            "SDKROOT",
            "NIX_CFLAGS_COMPILE",
            "NIX_CFLAGS_LINK",
            "NIX_LDFLAGS",
            "NIX_ENFORCE_PURITY",
        ]
        .into_iter()
        .map(|key| {
            println!("cargo:rerun-if-env-changed={key}");
            (key, std::env::var_os(key))
        })
        .collect();
        let fallback = if tools.iter().all(Option::is_some) {
            ""
        } else {
            &inputs
        };
        let compilation = format!(
            "{}\0{}\0{:?}\0{:?}\0{tools:?}\0{environment:?}\0{fallback}",
            std::fs::read_to_string(directory.join("parser.c")).expect("read generated parser"),
            std::fs::read_to_string(directory.join("tree_sitter/parser.h"))
                .expect("read generated parser header"),
            (
                compiler.path(),
                compiler.args(),
                compiler.get_envs().collect::<Vec<_>>()
            ),
            (
                archiver.get_program(),
                archiver.get_args().collect::<Vec<_>>()
            ),
        );
        let compiled_stamp = directory.join("compiled.inputs");
        if std::fs::read_to_string(&compiled_stamp).ok().as_deref() == Some(&compilation)
            && archive.is_file()
            && (!msvc || msvc_archive.is_file())
        {
            println!("cargo:rustc-link-lib=static={name}");
            println!("cargo:rustc-link-search=native={}", output.display());
        } else {
            if compiled_stamp.exists() {
                std::fs::remove_file(&compiled_stamp).expect("invalidate compiler inputs");
            }
            build.compile(&name);
            std::fs::write(compiled_stamp, compilation).expect("write compiler inputs");
        }
    }
}
