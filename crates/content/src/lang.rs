//! The interface's language as Content holds it: one value beside the theme.
//!
//! A component asks for a label with [`tr`]: `tr(Token::Save)` is "Save", "Salvar" or the Ithkuil word,
//! from the product's catalogue (`lince-i18n`). It is a plain function, so it is usable where the
//! World is already borrowed (`look::button(w, row, tr(Token::Save), ..)`) and in helpers that
//! have no World. A label with no key in the catalogue stays English text. A name that comes as
//! English text (a table of constants, a lesson's target) is looked up with [`tr_text`].
//!
//! The value is the Content thread's ([`World::set_language`]; the Program sets it from the
//! Cell's setting at start and when the setting changes). At rest nothing runs: a label is a
//! `&'static str` read once, when its row is built. A change of language builds again the items
//! that have rows, each by its own builder, in the turn of the change: what an item keeps apart
//! from its rows (its view state, its queries, its text sessions) stays, as when an item is given
//! another builder ([`World::set_builder`]). A computation outside every item that holds
//! translated text follows the language with [`World::track_language`].
//!
//! **The language's own script.** When Ithkuil is chosen and the Program has loaded the script's
//! face ([`World::set_script_face`]), a label whose text is a word of the catalogue is drawn in
//! the native script: its text becomes the word's encoding for that face (`lince-ithkuil`: the
//! face's own substitutions compose the characters) and its style takes the face. Assistive
//! technology and the test protocol still read the word in Latin letters ([`World::text_of`]).
//! Only labels with fixed text ([`World::label`]) are set in the script; a label kept up to date
//! by a computation shows the word in Latin letters.

use crate::reactive::{RtExt, Signal};
use crate::style::TextStyle;
use crate::world::World;
use lince_wire::{FaceId, ItemId};
use rustc_hash::FxHashMap;
use std::cell::Cell;
use std::sync::{Arc, OnceLock};

pub use lince_i18n::{Language, Token};

thread_local! {
    /// The language of this thread's World (Content is one thread; a test's World has its own).
    static LANGUAGE: Cell<Language> = const { Cell::new(Language::English) };
}

/// The label `token` names, in the interface's language.
#[inline]
pub fn tr(token: Token) -> &'static str {
    LANGUAGE.get().catalog().get(token)
}

/// The label whose English text is `english`, in the interface's language: for a name that
/// comes as English text (a table of constants, the control a lesson's step names, a name a
/// test looks for). Text the catalogue has no key for comes back as it is. In English nothing is
/// looked up.
pub fn tr_text(english: &str) -> &str {
    let language = LANGUAGE.get();
    if language == Language::English {
        return english;
    }
    static BY_ENGLISH: OnceLock<FxHashMap<&'static str, Token>> = OnceLock::new();
    let keys = BY_ENGLISH.get_or_init(|| {
        let catalog = Language::English.catalog();
        Token::ALL
            .iter()
            .rev()
            .map(|&token| (catalog.get(token), token))
            .collect()
    });
    keys.get(english)
        .map_or(english, |&token| language.catalog().get(token))
}

/// The interface's language (not tracked: see [`World::track_language`]).
#[inline]
pub fn language() -> Language {
    LANGUAGE.get()
}

/// What the World keeps for the language.
#[derive(Default)]
pub struct Lang {
    /// Bumped at every change, for the computations that follow the language.
    sig: Option<Signal<u32>>,
    /// The face of the language's own script, when the Program loaded one.
    script_face: Option<FaceId>,
    /// The catalogue's words in the script, as (the word in Latin letters, its encoding for the
    /// face). Empty unless the chosen language has a script and its face is loaded.
    script: Vec<(&'static str, Arc<str>)>,
}

impl Lang {
    /// A new World starts in English, whatever an earlier World of this thread chose.
    pub(crate) fn new() -> Self {
        LANGUAGE.set(Language::English);
        Lang::default()
    }

    /// The style and text a fixed label is set with: the script's, when `text` is one of its
    /// words. One comparison when no script is in use.
    #[inline]
    pub(crate) fn native(&self, style: TextStyle, text: &str) -> Option<(TextStyle, Arc<str>)> {
        if self.script.is_empty() {
            return None;
        }
        let face = self.script_face?;
        let (_, encoding) = self.script.iter().find(|(word, _)| *word == text)?;
        Some((TextStyle { face, ..style }, encoding.clone()))
    }

    /// The word a text in the script stands for, in Latin letters (what is spoken and searched).
    #[inline]
    pub(crate) fn spoken(&self, text: &Arc<str>) -> Arc<str> {
        if self.script.is_empty() {
            return text.clone();
        }
        match self.script.iter().find(|(_, encoding)| encoding == text) {
            Some((word, _)) => Arc::from(*word),
            None => text.clone(),
        }
    }
}

/// The catalogue's words of `language` that have a native script, each once.
fn script_words(language: Language) -> Vec<(&'static str, Arc<str>)> {
    let mut words: Vec<(&'static str, Arc<str>)> = Vec::new();
    if language != Language::Ithkuil {
        return words;
    }
    let (english, own) = (Language::English.catalog(), language.catalog());
    for &token in Token::ALL {
        let word = own.get(token);
        if word == english.get(token) || words.iter().any(|(known, _)| *known == word) {
            continue;
        }
        if let Ok(script) = lince_ithkuil::render(word) {
            words.push((word, Arc::from(script.encoding())));
        }
    }
    words
}

impl World {
    /// The interface's language. What is on screen takes it in this turn: every item that has
    /// rows is built again by its builder (its view state, queries and text sessions stay), and
    /// the computations that follow the language run again. The same language changes nothing.
    pub fn set_language(&mut self, language: Language) {
        if LANGUAGE.get() == language {
            return;
        }
        LANGUAGE.set(language);
        self.lang.script = if self.lang.script_face.is_some() {
            script_words(language)
        } else {
            Vec::new()
        };
        if let Some(s) = self.lang.sig {
            let generation = self.peek(s).unwrap_or(0);
            self.set(s, generation.wrapping_add(1));
        }
        self.rebuild_live_items();
    }

    /// The interface's language (not tracked).
    pub fn language(&self) -> Language {
        LANGUAGE.get()
    }

    /// The face labels in the language's own script are set in (the Program's, loaded into the
    /// font table it shares with the Stage), or `None`: every label in Latin letters.
    pub fn set_script_face(&mut self, face: Option<FaceId>) {
        if self.lang.script_face == face {
            return;
        }
        self.lang.script_face = face;
        let words = if face.is_some() {
            script_words(LANGUAGE.get())
        } else {
            Vec::new()
        };
        let changed = !words.is_empty() || !self.lang.script.is_empty();
        self.lang.script = words;
        if changed {
            self.rebuild_live_items();
        }
    }

    /// Makes the running computation follow the language: it runs again when the language
    /// changes (for translated text held outside an item's rows: a title, a list of names).
    pub fn track_language(&mut self) {
        let s = match self.lang.sig {
            Some(s) => s,
            None => {
                let root = self.rt.root();
                let s = self.within(root, |w| w.signal(0u32));
                self.lang.sig = Some(s);
                s
            }
        };
        let _ = self.get(s);
    }

    /// Builds again every item that has rows, in the order of their ids.
    fn rebuild_live_items(&mut self) {
        let mut live: Vec<ItemId> = self
            .items
            .values()
            .filter(|it| it.is_live())
            .map(|it| it.id)
            .collect();
        live.sort_unstable();
        for id in live {
            if self.items.get(&id).is_some_and(|it| it.is_live()) {
                self.release_item(id);
                self.build_item(id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rows::NodeIdx;
    use crate::style::LayoutStyle;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn labelled(w: &mut World, item: ItemId, seen: &Rc<RefCell<Vec<NodeIdx>>>) {
        let seen = seen.clone();
        w.add_item(
            item,
            "t",
            Rc::new(move |w: &mut World, _item, root| {
                let n = w.label(
                    root,
                    LayoutStyle::default(),
                    TextStyle {
                        face: 0,
                        size: 14.0,
                        line_height: 1.2,
                        colour: 0xFFFF_FFFF,
                    },
                    tr(Token::Save),
                );
                seen.borrow_mut().push(n);
            }),
        );
        w.build_item(item);
    }

    #[test]
    fn a_label_follows_the_language_and_a_new_world_starts_in_english() {
        let mut w = crate::world::tests::world();
        let seen = Rc::new(RefCell::new(Vec::new()));
        labelled(&mut w, 1, &seen);
        let first = *seen.borrow().last().expect("built");
        assert_eq!(w.text_of(first).as_deref(), Some("Save"));
        w.set_language(Language::PortugueseBrazil);
        let second = *seen.borrow().last().expect("built again");
        assert_eq!(seen.borrow().len(), 2);
        assert_eq!(w.text_of(second).as_deref(), Some("Salvar"));
        assert_eq!(
            (tr_text("Save"), tr_text("No such label")),
            ("Salvar", "No such label")
        );
        w.set_language(Language::PortugueseBrazil);
        assert_eq!(seen.borrow().len(), 2);
        let _fresh = crate::world::tests::world();
        assert_eq!(language(), Language::English);
    }

    #[test]
    fn a_computation_that_tracks_the_language_runs_again() {
        let mut w = crate::world::tests::world();
        let runs = Rc::new(Cell::new(0u32));
        let r = runs.clone();
        w.effect(move |w| {
            w.track_language();
            r.set(r.get() + 1);
        });
        w.flush();
        assert_eq!(runs.get(), 1);
        w.set_language(Language::Ithkuil);
        w.flush();
        assert_eq!(runs.get(), 2);
    }

    #[test]
    fn the_catalogues_ithkuil_words_have_a_script_and_untranslated_labels_do_not() {
        let words = script_words(Language::Ithkuil);
        assert!(words.iter().any(|(word, encoding)| *word
            == Language::Ithkuil.catalog().get(Token::Name)
            && &**encoding != *word));
        assert!(words.iter().all(|(word, _)| *word != "Save"));
        assert!(script_words(Language::PortugueseBrazil).is_empty());
        let lang = Lang {
            sig: None,
            script_face: Some(7),
            script: words.clone(),
        };
        let style = TextStyle {
            face: 0,
            size: 14.0,
            line_height: 1.2,
            colour: 0,
        };
        let (set, text) = lang
            .native(style, words[0].0)
            .expect("a word of the script");
        assert_eq!((set.face, set.size), (7, 14.0));
        assert_eq!(&*lang.spoken(&text), words[0].0);
        assert!(lang.native(style, "Save").is_none());
    }
}
