//! "Licenses and credits" of the media Castles: the old `sand_panel::credits` — a button that
//! shows, 240 high, one card per library (its name and "+"; pressed, its authors and licence in
//! 14 px).
use lince_content::{
    reactive::RtExt,
    rows::{NodeIdx, NodeKind},
    style::{Align, LayoutStyle, Sizing, Visual},
    world::World,
};
use lince_controls::look;

/// A library: its name, its authors, its licence.
pub type Credit = (&'static str, &'static str, &'static str);

/// The Video Castle's libraries, as the old one credited them (its decoder, audio output, hashing,
/// network and pictures).
pub const VIDEO: &[Credit] = &[
    (
        "FFmpeg",
        "The FFmpeg developers · https://ffmpeg.org · external media decoder",
        include_str!("../licenses/ffmpeg-GPLv3.txt"),
    ),
    (
        "CPAL",
        "The CPAL contributors",
        include_str!("../licenses/cpal-Apache-2.0.txt"),
    ),
    (
        "BLAKE3",
        "Jack O'Connor, Samuel Neves and contributors",
        include_str!("../licenses/blake3-CC0.txt"),
    ),
    (
        "Reqwest",
        "Sean McArthur and contributors",
        include_str!("../licenses/reqwest-MIT.txt"),
    ),
    (
        "Tokio",
        "Tokio contributors",
        include_str!("../licenses/tokio-MIT.txt"),
    ),
    (
        "Futures",
        "The Rust Project Developers",
        include_str!("../licenses/futures-MIT.txt"),
    ),
    (
        "Image",
        "The image-rs developers",
        include_str!("../licenses/image-MIT.txt"),
    ),
    (
        "Tokio Tungstenite",
        "Tokio Tungstenite contributors",
        include_str!("../licenses/tokio-tungstenite-MIT.txt"),
    ),
    (
        "Tungstenite",
        "Tungstenite contributors",
        include_str!("../licenses/tungstenite-MIT.txt"),
    ),
];

/// The Local media test's libraries, as the old one credited them (`communication::CREDITS`:
/// the call stack's media, cryptography, capture and audio).
pub const COMMUNICATION: &[Credit] = &[
    (
        "str0m and RustCrypto media adapter",
        include_str!("../licenses/communication/str0m-crypto-NOTICE.txt"),
        include_str!("../licenses/communication/str0m-LICENSE.txt"),
    ),
    (
        "Opus Rust",
        "restsend and the Opus contributors",
        include_str!("../licenses/communication/opus-rs-LICENSE.txt"),
    ),
    (
        "Sonora audio processing",
        "Friedel Ziegelmayer and the WebRTC contributors",
        include_str!("../licenses/communication/sonora-LICENSE.txt"),
    ),
    (
        "rav1e AV1 encoder",
        "The rav1e contributors",
        include_str!("../licenses/communication/rav1e-LICENSE.txt"),
    ),
    (
        "rav1d AV1 decoder",
        "The rav1d and dav1d contributors",
        include_str!("../licenses/communication/rav1d-LICENSE.txt"),
    ),
    (
        "scrcap screen capture",
        "kingwingfly and contributors",
        include_str!("../licenses/communication/scrcap-LICENSE.txt"),
    ),
    (
        "TURN and STUN protocol",
        "Matthew Waters and contributors",
        include_str!("../licenses/communication/turn-client-LICENSE.txt"),
    ),
    (
        "Rustls TLS",
        "The Rustls contributors",
        include_str!("../licenses/communication/rustls-LICENSE.txt"),
    ),
    (
        "AWS-LC Rust bindings",
        "AWS Cryptography and contributors",
        include_str!("../licenses/communication/aws-lc-rs-LICENSE.txt"),
    ),
    (
        "AWS-LC cryptography",
        "AWS Cryptography, BoringSSL, OpenSSL, and contributors",
        include_str!("../licenses/communication/aws-lc-LICENSE.txt"),
    ),
    (
        "X11RB screen capture",
        "The X11RB contributors",
        include_str!("../licenses/communication/x11rb-LICENSE.txt"),
    ),
    (
        "if-addrs interface discovery",
        "MaidSafe.net limited, messense, and contributors",
        include_str!("../licenses/communication/if-addrs-LICENSE.txt"),
    ),
    (
        "Windows API bindings",
        "Microsoft and the windows-rs contributors",
        include_str!("../licenses/communication/windows-sys-LICENSE.txt"),
    ),
    (
        "WebPKI root certificates",
        "The webpki-roots contributors and Mozilla",
        include_str!("../licenses/communication/webpki-roots-LICENSE.txt"),
    ),
    (
        "flexaudio",
        "tubome / Studio Sadola",
        include_str!("../licenses/communication/flexaudio-LICENSE.txt"),
    ),
    (
        "CPAL",
        "The CPAL contributors",
        include_str!("../licenses/communication/cpal-LICENSE.txt"),
    ),
    (
        "nokhwa",
        "l1npengtul and contributors",
        include_str!("../licenses/communication/nokhwa-LICENSE.txt"),
    ),
];

/// The old cards' sizes: 16 px names, 14 px licences, the area at most 240 high.
const NAME: f32 = 16.;
const TEXT: f32 = 14.;
const HEIGHT: f32 = 240.;

/// "Licenses and credits" in `controls`; the credits show at the end of `parent`, 240 high,
/// built each time they show. As the old `sand_panel::credits`, the list is made before the
/// button: when the button goes in `parent` itself (the Video Castle's), the list opens above it.
/// Hidden, it takes no room and adds no gap (the old `Display::None`): there the two share a
/// column whose gap is the panel's only while the list shows.
pub fn credits(w: &mut World, controls: NodeIdx, parent: NodeIdx, entries: &'static [Credit]) {
    let open = w.signal(false);
    let shared = controls == parent;
    let host = if shared {
        w.node(parent, NodeKind::Box, look::column_layout(), Visual::NONE)
    } else {
        parent
    };
    let shown = |on: bool| {
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fixed(if on { HEIGHT } else { 0. }))
            .scroll_y()
            .gap(look::PANEL_GAP)
    };
    let area = w.node(host, NodeKind::Scroll, shown(false), Visual::NONE);
    look::button(
        w,
        if shared { host } else { controls },
        look::tr(look::Tr::Licenses),
        move |w| {
            let next = !w.peek(open).unwrap_or(false);
            w.set(open, next);
        },
    );
    w.effect(move |w| {
        let on = w.get(open);
        w.untrack(|w| {
            w.set_layout(area, shown(on));
            if shared {
                w.set_layout(
                    host,
                    look::column_layout().gap(if on { look::PANEL_GAP } else { 0. }),
                );
            }
        });
        if !on {
            return;
        }
        w.untrack(|w| {
            for &(name, author, licence) in entries {
                let section = w.node(
                    area,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.))
                        .gap(look::PANEL_GAP),
                    Visual::NONE,
                );
                let card = w.node(
                    section,
                    NodeKind::Box,
                    LayoutStyle::row()
                        .w(Sizing::Fill(1.))
                        .pad(look::PANEL_PAD)
                        .gap(look::PANEL_GAP)
                        .align(Align::Start, Align::Centre),
                    Visual {
                        fill: look::PANEL,
                        ..look::button_visual()
                    },
                );
                w.label(
                    card,
                    LayoutStyle::default().w(Sizing::Fill(1.)),
                    look::text(NAME, look::INK),
                    name,
                );
                let expanded = w.signal(false);
                w.bound_label(
                    card,
                    LayoutStyle::default(),
                    look::text(NAME, look::INK),
                    move |w| {
                        if w.get(expanded) {
                            "−".into()
                        } else {
                            "+".into()
                        }
                    },
                );
                look::make_button(w, card, Some(name.into()), move |w| {
                    let next = !w.peek(expanded).unwrap_or(false);
                    w.set(expanded, next);
                });
                let body = w.node(
                    section,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.))
                        .pad_xy(look::BUTTON_PAD[0], 4.),
                    Visual::NONE,
                );
                w.effect(move |w| {
                    if w.get(expanded) {
                        w.untrack(|w| {
                            look::paragraph(
                                w,
                                body,
                                TEXT,
                                look::INK,
                                &format!("{author}\n\n{licence}"),
                            )
                        });
                    }
                });
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::harness::{StageDouble, headless_content};
    use lince_content::rows::Role;
    use lince_content::vocab::Lod;
    use std::{cell::Cell, rc::Rc, sync::Arc};

    const LATO: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
    ));

    /// The Video Castle's way (the button in the panel's own column): hidden, the button follows
    /// the picture at the panel's gap; shown, the list opens 240 high between them, as the old.
    #[test]
    fn in_its_own_column_the_list_opens_above_the_button_and_hidden_takes_no_room() {
        let mut db = lince_content::text::FontDb::default();
        db.push(
            lince_content::text::face_from_bytes(Arc::new(LATO.to_vec()), 0).expect("Lato loads"),
        );
        let (c, block) = headless_content(Arc::new(db)).expect("headless content");
        let mut d = StageDouble::new(c, block, [1280.0, 800.0]);
        let picture = Rc::new(Cell::new(lince_content::rows::NIL));
        let p = picture.clone();
        d.w().add_item(
            1,
            "Video Castle",
            Rc::new(move |w: &mut World, _, root| {
                let body = w.node(
                    root,
                    NodeKind::Box,
                    look::column_layout().gap(look::PANEL_GAP),
                    Visual::NONE,
                );
                p.set(
                    w.node(
                        body,
                        NodeKind::Box,
                        LayoutStyle::default()
                            .w(Sizing::Fill(1.))
                            .h(Sizing::Fixed(100.)),
                        Visual::NONE,
                    ),
                );
                credits(w, body, body, VIDEO);
            }),
        );
        d.place(1, [0.0, 0.0], [520.0, 700.0], Lod::Live);
        d.pump();
        d.attach();
        let picture = d.node_rect(picture.get()).expect("the picture");
        let button = d
            .find(Role::Button, "Licenses and credits")
            .expect("the button");
        let at = d.node_rect(button).expect("placed");
        assert_eq!(
            at[1],
            picture[1] + picture[3] + look::PANEL_GAP,
            "hidden: no room, no gap"
        );
        assert_eq!(at[2], picture[2], "the panel's width");
        d.click(Role::Button, "Licenses and credits")
            .expect("pressed");
        d.pump();
        let at = d.node_rect(button).expect("placed");
        assert_eq!(
            at[1],
            picture[1] + picture[3] + 2. * look::PANEL_GAP + HEIGHT,
            "the list between the picture and the button"
        );
        assert!(d.find(Role::Button, "FFmpeg").is_some(), "the cards");
    }
}
