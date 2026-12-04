//! The IDE Castle's own "Licenses and credits" (the old `ide/credits.rs`): the libraries of the
//! code editor and the project's files it stands on, and its monospace face. The texts are the
//! Program's licence files (`crates/interface/licenses`), the ones its full list shows.

use lince_components::parts::Credit;

/// The MIT terms with the authors named (the Program's `Terms::Mit`).
macro_rules! mit {
    ($authors:literal) => {
        concat!(
            "MIT License\n\nCopyright (c) ",
            $authors,
            "\n\n",
            include_str!("../../interface/licenses/MIT.txt")
        )
    };
}

/// The old list in the old order, without what the new IDE does not use (Bevy, the system's file
/// dialog, Lato and the CJK face).
pub const CREDITS: &[Credit] = &[
    ("Tokio", "Tokio contributors", mit!("Tokio contributors")),
    (
        "Serde JSON",
        "David Tolnay and contributors",
        mit!("David Tolnay and contributors"),
    ),
    (
        "URL",
        "The rust-url developers",
        include_str!("../../interface/licenses/editor/url-MIT.txt"),
    ),
    (
        "ICU4X word segmentation",
        "Unicode, Inc. and contributors",
        include_str!("../../interface/licenses/icu4x-Unicode-3.0.txt"),
    ),
    (
        "Regex",
        "The Rust Project Developers and contributors",
        include_str!("../../interface/licenses/editor/regex-MIT.txt"),
    ),
    (
        "Rustix",
        "The Rustix Project Developers",
        mit!("The Rustix Project Developers"),
    ),
    (
        "DejaVu Sans Mono",
        "the DejaVu fonts team, after Bitstream Vera by Bitstream, Inc.",
        include_str!("../../../institute/assets/fonts/DejaVuSans/LICENSE"),
    ),
    (
        "Libc",
        "The Rust Project Developers",
        include_str!("../../interface/licenses/editor/libc-MIT.txt"),
    ),
    (
        "Loro",
        "Loro contributors",
        include_str!("../../interface/licenses/loro-MIT.txt"),
    ),
    (
        "Ropey",
        "Nathan Vegdahl and contributors",
        include_str!("../../interface/licenses/editor/ropey-MIT.txt"),
    ),
    (
        "Similar",
        "Armin Ronacher and contributors",
        include_str!("../../interface/licenses/editor/similar-Apache.txt"),
    ),
    (
        "Notify",
        "Notify contributors",
        include_str!("../../interface/licenses/editor/notify-CC0.txt"),
    ),
    (
        "cap-std",
        "The Bytecode Alliance and contributors",
        include_str!("../../interface/licenses/editor/cap-std-MIT.txt"),
    ),
    (
        "Ignore",
        "Andrew Gallant and contributors",
        include_str!("../../interface/licenses/editor/ignore-MIT.txt"),
    ),
    (
        "SHA-2",
        "RustCrypto contributors",
        include_str!("../../interface/licenses/editor/sha2-MIT.txt"),
    ),
];
