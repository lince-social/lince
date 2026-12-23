//! Licences and credits (Elements' spec, `licences`; EM82; P-49): a static list built into the
//! binary — the fonts the interface draws with and the main libraries of the interface core — each with
//! its authors and its licence's text, in the order the panel lists them. Like the product's
//! credits, it names the main dependencies, not every crate they pull in.

use std::sync::Arc;

use lince_workspace::model::Licence;

/// The Apache License 2.0, as the libraries ship it.
const APACHE: &str = include_str!("../licenses/Apache-2.0.txt");
/// The MIT licence's terms, after its copyright line.
const MIT: &str = include_str!("../licenses/MIT.txt");
/// The SIL Open Font License of Lato, as the font ships it.
const LATO_OFL: &str = include_str!("../../../institute/assets/fonts/Lato/OFL.txt");
/// The DejaVu fonts' licence (Bitstream Vera's, with the DejaVu changes in the public domain).
const DEJAVU: &str = include_str!("../../../institute/assets/fonts/DejaVuSans/LICENSE");

/// How an entry is licensed.
#[derive(Clone, Copy)]
enum Terms {
    Mit,
    Apache,
    MitOrApache,
    /// Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT (rustix).
    ApacheLlvmOrMit,
    Ofl,
    DejaVu,
    Notice(&'static str),
    NoticeOrApache(&'static str),
}

/// The entries: name, authors, terms.
const ENTRIES: &[(&str, &str, Terms)] = &[
    ("Lato (font)", "Łukasz Dziedzic", Terms::Ofl),
    (
        "DejaVu Sans Mono (font)",
        "the DejaVu fonts team, after Bitstream Vera by Bitstream, Inc.",
        Terms::DejaVu,
    ),
    (
        "DejaVu Sans (font)",
        "the DejaVu fonts team, after Bitstream Vera by Bitstream, Inc.",
        Terms::DejaVu,
    ),
    (
        "Noto Sans Symbols 2 (font)",
        "The Noto Project Authors",
        Terms::Notice(include_str!(
            "../../../institute/assets/fonts/NotoSansSymbols2/OFL.txt"
        )),
    ),
    (
        "Noto Emoji (font)",
        "Google LLC",
        Terms::Notice(include_str!(
            "../../../institute/assets/fonts/NotoEmoji/OFL.txt"
        )),
    ),
    (
        "Noto Sans Mono CJK JP (font)",
        "Adobe; designed by Ryoko Nishizuka, Paul D. Hunt and Sandoll Communications",
        Terms::Notice(include_str!(
            "../../../institute/assets/fonts/NotoSansMonoCJK/OFL.txt"
        )),
    ),
    (
        "ash (Vulkan)",
        "Maik Klein, Benjamin Saunders, Marijn Suijten",
        Terms::MitOrApache,
    ),
    (
        "Parley (text layout)",
        "The Parley Authors",
        Terms::NoticeOrApache(include_str!("../../vendor/parley/LICENSE-MIT")),
    ),
    (
        "Fontique (font selection)",
        "The Parley Authors",
        Terms::NoticeOrApache(include_str!("../licenses/fontique-MIT.txt")),
    ),
    (
        "ICU4X segmentation data",
        "Unicode, Inc. and contributors",
        Terms::Notice(include_str!("../licenses/icu4x-Unicode-3.0.txt")),
    ),
    ("Swash (glyph scaling)", "Chad Brokaw", Terms::MitOrApache),
    (
        "Skrifa and read-fonts (font tables)",
        "the Fontations developers",
        Terms::MitOrApache,
    ),
    (
        "HarfRust (text shaping)",
        "the HarfRust authors",
        Terms::Mit,
    ),
    (
        "Smithay (Wayland compositor)",
        "the Smithay developers",
        Terms::Mit,
    ),
    (
        "wayland-rs (Wayland protocols)",
        "Elinor Berger",
        Terms::Mit,
    ),
    (
        "Rapier and Parry (physics, geometry)",
        "Sébastien Crozet, Dimforge",
        Terms::Apache,
    ),
    (
        "tnil — New Ithkuil",
        "Zachary Sakowitz and contributors; language created by John Quijada",
        Terms::Notice(lince_i18n::TNIL_LICENSE),
    ),
    (
        "IthkuilBasic",
        "Shankar Sivarajan; glyphs by Kevin McCurdy and Zachary Sakowitz; numbers by Pan Kamil",
        Terms::Notice(lince_ithkuil::FONT_NOTICE),
    ),
    (
        "AccessKit (accessibility)",
        "the AccessKit contributors",
        Terms::NoticeOrApache(lince_content::access::ACCESSKIT_NOTICE),
    ),
    (
        "rtrb (wait-free rings)",
        "Stjepan Glavina, Matthias Geier",
        Terms::MitOrApache,
    ),
    (
        "Tokio (asynchronous runtime)",
        "the Tokio contributors",
        Terms::Mit,
    ),
    (
        "Loro (collaborative text)",
        "Zixuan Chen, Liang Zhao",
        Terms::Notice(include_str!("../licenses/loro-MIT.txt")),
    ),
    (
        "rustix (system calls)",
        "Dan Gohman, Jakub Konka",
        Terms::ApacheLlvmOrMit,
    ),
    (
        "serde_json (JSON)",
        "Erick Tryzelaar, David Tolnay",
        Terms::MitOrApache,
    ),
    (
        "Naga",
        "The gfx-rs developers",
        Terms::NoticeOrApache(include_str!("../licenses/naga-MIT.txt")),
    ),
    (
        "FlexBuffers",
        "Google LLC and FlatBuffers contributors",
        Terms::Apache,
    ),
    (
        "Chrono",
        "Kang Seonghoon and Chrono contributors",
        Terms::Notice(include_str!("../licenses/chrono.txt")),
    ),
    (
        "pulldown-cmark",
        "Raph Levien and contributors",
        Terms::Notice(include_str!("../licenses/pulldown-cmark-MIT.txt")),
    ),
    (
        "Hound",
        "Ruud van Asseldonk and contributors",
        Terms::Apache,
    ),
    (
        "raw-window-handle",
        "The Rust Windowing contributors",
        Terms::Notice(include_str!("../licenses/raw-window-handle-MIT.txt")),
    ),
    #[cfg(target_os = "linux")]
    (
        "x11rb",
        "Uli Schlachter and the x11rb contributors",
        Terms::Notice(include_str!("../licenses/x11rb-MIT.txt")),
    ),
    ("xcursor (cursor themes)", "Samuele Esposito", Terms::Mit),
    (
        "PDFium Render (PDF pages)",
        "Alastair Carey",
        Terms::Notice(include_str!(
            "../licenses/document/pdfium-render-Apache.txt"
        )),
    ),
    (
        "PDFium binaries and bundled dependencies",
        "PDFium authors, Benoit Blanchon and contributors",
        Terms::Notice(concat!(
            include_str!("../licenses/document/pdfium-binaries-MIT.txt"),
            "\n",
            include_str!("../licenses/document/pdfium-third-party.txt")
        )),
    ),
    (
        "Hayro (PDF pages)",
        "Laurenz Stampfl and contributors",
        Terms::Notice(include_str!("../licenses/document/hayro-MIT.txt")),
    ),
    (
        "Hayro standard PDF fonts",
        "Foxit Software and contributors",
        Terms::Notice(include_str!("../licenses/document/Foxit.txt")),
    ),
    (
        "PDF CMaps",
        "Adobe Systems Incorporated",
        Terms::Notice(include_str!("../licenses/document/Adobe-CMaps.txt")),
    ),
    (
        "CGATS color profile",
        "CGATS and contributors",
        Terms::Notice(include_str!("../licenses/document/CGATS.txt")),
    ),
    (
        "Rbook (EPUB)",
        "The rbook contributors",
        Terms::Notice(include_str!("../licenses/document/rbook-Apache.txt")),
    ),
    (
        "Blitz (EPUB layout)",
        "The Dioxus and Blitz contributors",
        Terms::Notice(include_str!("../licenses/document/blitz-MIT.txt")),
    ),
    (
        "Stylo (EPUB styles)",
        "The Servo and Mozilla contributors",
        Terms::Notice(include_str!("../licenses/document/stylo-MPL.txt")),
    ),
    (
        "AnyRender",
        "The Dioxus and Blitz contributors",
        Terms::Notice(include_str!("../licenses/document/anyrender-MIT.txt")),
    ),
    (
        "Vello CPU",
        "The Vello authors",
        Terms::Notice(include_str!("../licenses/document/vello-MIT.txt")),
    ),
    (
        "Quick XML",
        "The Quick XML contributors",
        Terms::Notice(include_str!("../licenses/document/quick-xml-MIT.txt")),
    ),
    (
        "ZIP",
        "The ZIP Rust contributors",
        Terms::Notice(include_str!("../licenses/document/zip-MIT.txt")),
    ),
    (
        "Ropey (text rope)",
        "Nathan Vegdahl and contributors",
        Terms::Notice(include_str!("../licenses/editor/ropey-MIT.txt")),
    ),
    (
        "Regex",
        "The Rust Project Developers and contributors",
        Terms::Notice(include_str!("../licenses/editor/regex-MIT.txt")),
    ),
    (
        "URL",
        "The rust-url developers",
        Terms::Notice(include_str!("../licenses/editor/url-MIT.txt")),
    ),
    (
        "Similar (text differences)",
        "Armin Ronacher and contributors",
        Terms::Notice(include_str!("../licenses/editor/similar-Apache.txt")),
    ),
    (
        "Notify (file watching)",
        "Notify contributors",
        Terms::Notice(include_str!("../licenses/editor/notify-CC0.txt")),
    ),
    (
        "cap-std (capability-based files)",
        "The Bytecode Alliance and contributors",
        Terms::Notice(include_str!("../licenses/editor/cap-std-MIT.txt")),
    ),
    (
        "Ignore (ignore files)",
        "Andrew Gallant and contributors",
        Terms::Notice(include_str!("../licenses/editor/ignore-MIT.txt")),
    ),
    (
        "SHA-2",
        "RustCrypto contributors",
        Terms::Notice(include_str!("../licenses/editor/sha2-MIT.txt")),
    ),
    (
        "libc",
        "The Rust Project Developers",
        Terms::Notice(include_str!("../licenses/editor/libc-MIT.txt")),
    ),
];

/// An entry's licence as the panel shows it.
fn text(authors: &str, terms: Terms) -> String {
    let mit = || format!("MIT License\n\nCopyright (c) {authors}\n\n{MIT}");
    match terms {
        Terms::Mit => mit(),
        Terms::Apache => APACHE.to_string(),
        Terms::MitOrApache => format!(
            "Licensed under the MIT License or the Apache License 2.0, at your option.\n\n{}\n\n{APACHE}",
            mit()
        ),
        Terms::ApacheLlvmOrMit => format!(
            "Licensed under the Apache License 2.0 with the LLVM exception, the Apache License 2.0, or the MIT License, at your option.\n\n{}\n\n{APACHE}",
            mit()
        ),
        Terms::Notice(notice) => notice.to_owned(),
        Terms::NoticeOrApache(notice) => format!(
            "Licensed under the MIT License or the Apache License 2.0, at your option.\n\n{notice}\n\n{APACHE}"
        ),
        Terms::Ofl => LATO_OFL.to_string(),
        Terms::DejaVu => DEJAVU.to_string(),
    }
}

/// The list the panel's "Licenses and credits" shows.
pub fn list() -> Vec<Licence> {
    ENTRIES
        .iter()
        .map(|&(name, author, terms)| Licence {
            name: Arc::from(name),
            author: Arc::from(author),
            text: Arc::from(text(author, terms)),
        })
        .chain(
            lince_fiote_castle::credits::ENTRIES
                .iter()
                .chain(crate::demeter::CREDITS.iter())
                .map(|&(name, author, notice)| Licence {
                    name: name.into(),
                    author: author.into(),
                    text: notice.into(),
                }),
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every entry names itself and its authors and carries its licence's text.
    #[test]
    fn every_entry_carries_its_licence() {
        let all = list();
        assert_eq!(
            all.len(),
            ENTRIES.len()
                + lince_fiote_castle::credits::ENTRIES.len()
                + crate::demeter::CREDITS.len(),
            "the libraries, then Fiote's and Demeter's credits"
        );
        for l in &all[..ENTRIES.len()] {
            assert!(
                !l.name.is_empty() && !l.author.is_empty() && l.text.len() > 500,
                "{}",
                l.name
            );
        }
        let ash = all.iter().find(|l| l.name.starts_with("ash")).expect("ash");
        assert!(
            ash.text.contains("Copyright (c) Maik Klein") && ash.text.contains("Apache License"),
            "both terms, the authors named"
        );
        assert!(
            all[0].text.contains("SIL OPEN FONT LICENSE"),
            "Lato's own licence"
        );
    }
}
