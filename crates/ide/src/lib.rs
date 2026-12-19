//! The IDE on the content core (the port of the product's IDE Castle): files in tabs on the code editor, a project's folders and the search through
//! them, saving and what changed on disk, and the language tools (a language server, a formatter
//! and a linter the user installed).
//!
//! The IDE holds no text: a tab shows the code editor's document of its file
//! (`lince_components::editor`), shared with every other editor of that file. It depends on
//! `lince-content`, the editor in `lince-components` and the shared controls only (`05x`).
//!
//! **No component names a path** (`05u` #40): a file or a folder is reached through a grant the user
//! made in the interface's picker, and a place is that grant's source and a path inside it.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`runs`] | the typed contract with the Program's adapter: listings, the project search, watching, the language tools |
//! | `state` | what an IDE keeps apart from its rows, and what its controls do |
//! | `project` | the folders' tree and the search through their files |
//! | `lang` | the language tools |
//! | `view` | the rows |
//!
//! The Program installs the component once ([`Ide::install`]).

mod credits;
pub mod firmware;
mod lang;
mod project;
pub mod runs;
mod state;
mod view;

use lince_components::editor::DocStore;
use lince_content::view_state::PerItem;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// The size a new IDE opens at (the product's).
pub const SIZE: [f32; 2] = [1120.0, 800.0];
/// Tabs per IDE, and project folders.
pub const MAX_TABS: usize = 16;
pub const MAX_ROOTS: usize = 16;
/// The named operations the tutorial may forbid or wait for.
pub const OP_SAVE: &str = "save a file";
pub const OP_TOOLS: &str = "inspect the language tools";
/// What the "Info" panel says.
pub const INFO: &str = include_str!("info.txt");

/// A project folder: its grant's source and its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    pub source: Arc<str>,
    pub name: Arc<str>,
}

/// A file in a tab: its source (a grant's, or a place inside a granted folder) and its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub source: Arc<str>,
    pub name: Arc<str>,
}

/// The installed programs of one language, each a command: the executable, then its arguments.
/// An empty command is disabled.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LangTools {
    pub server: Vec<Arc<str>>,
    pub formatter: Vec<Arc<str>>,
    pub linter: Vec<Arc<str>>,
}

impl LangTools {
    /// Within the limits a command is kept under.
    pub fn valid(&self) -> bool {
        [&self.server, &self.formatter, &self.linter]
            .into_iter()
            .all(|c| {
                c.len() <= runs::MAX_ARGS
                    && c.iter()
                        .all(|a| a.len() <= runs::MAX_ARG_BYTES && !a.contains('\0'))
            })
    }

    /// The usual programs of `language` (the fields start with them; nothing is installed).
    pub fn for_language(language: &str) -> LangTools {
        let (server, formatter, linter): (&[&str], &[&str], &[&str]) = match language {
            "rust" => (&["rust-analyzer"], &["rustfmt", "--emit", "stdout"], &[]),
            "nix" => (&["nixd"], &["nixfmt"], &["statix", "check", "--stdin"]),
            "shellscript" => (
                &["bash-language-server", "start"],
                &["shfmt"],
                &["shellcheck", "-"],
            ),
            "python" => (
                &["pylsp"],
                &["ruff", "format", "-"],
                &["ruff", "check", "-"],
            ),
            "javascript" | "typescript" => (&["typescript-language-server", "--stdio"], &[], &[]),
            "toml" => (&["taplo", "lsp", "stdio"], &["taplo", "fmt", "-"], &[]),
            "json" => (&["vscode-json-language-server", "--stdio"], &[], &[]),
            "c" | "cpp" => (&["clangd"], &["clang-format"], &[]),
            _ => (&[], &[], &[]),
        };
        let list = |c: &[&str]| c.iter().map(|a| Arc::from(*a)).collect();
        LangTools {
            server: list(server),
            formatter: list(formatter),
            linter: list(linter),
        }
    }
}

/// The language of a file of this name, as the language servers name it; `None` for a file the
/// language tools do not take.
pub fn language_of(name: &str) -> Option<&'static str> {
    Some(match name.rsplit_once('.')?.1 {
        "rs" => "rust",
        "nix" => "nix",
        "sh" | "bash" => "shellscript",
        "py" => "python",
        "js" | "jsx" | "mjs" => "javascript",
        "ts" | "tsx" => "typescript",
        "json" => "json",
        "toml" => "toml",
        "c" | "h" => "c",
        "cpp" | "hpp" | "cc" => "cpp",
        _ => return None,
    })
}

/// What an IDE is saved as (plain data): its folders, its tabs and which one shows, whether
/// ignored files are listed, autosave's seconds (0, 2 or 5), each language's commands, and the
/// monospace face its text is set in, and the embedded Explorer's width (0: the old 270 px).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IdeDef {
    pub roots: Vec<Root>,
    pub tabs: Vec<Tab>,
    pub active: Option<Arc<str>>,
    pub ignored: bool,
    pub autosave: u16,
    pub tools: Vec<(Arc<str>, LangTools)>,
    pub face: u16,
    pub sidebar: u16,
}

struct Shared {
    kept: PerItem<state::Kept>,
    /// The code editor's documents.
    docs: Rc<DocStore>,
    /// The embedded File Explorers' kept state, by IDE.
    explorers: Rc<lince_files::explorer::Store>,
}

/// What the workspace hears when an IDE shows a tab ([`state::activate`]): the IDE's item and the
/// tab's source. A World extension the interface sets; a project member's tab selects that member
/// in its project's one selection.
pub struct TabShown(pub Rc<dyn Fn(&mut World, ItemId, &str)>);

/// The installed component and the state it keeps apart from its rows.
#[derive(Clone)]
pub struct Ide {
    shared: Rc<Shared>,
}

impl std::fmt::Debug for Ide {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ide")
            .field("items", &self.shared.kept.items())
            .finish()
    }
}

impl Ide {
    /// Installs the component; `docs` is the code editor's documents (`Components::docs`), so a file shown
    /// in a tab and in an editor of its own is one text.
    pub fn install(_w: &mut World, docs: Rc<DocStore>) -> Ide {
        Ide {
            shared: Rc::new(Shared {
                kept: PerItem::default(),
                docs,
                explorers: Rc::default(),
            }),
        }
    }

    /// The builder of an IDE that starts as `def`.
    pub fn builder(&self, def: IdeDef) -> Builder {
        let shared = self.shared.clone();
        Rc::new(move |w: &mut World, item: ItemId, root| {
            let made = Cell::new(false);
            let k = shared.kept.get_or_make(w, item, |w| {
                made.set(true);
                state::Kept::make(w, item, &def, shared.docs.clone())
            });
            if made.get() {
                shared.kept.within(w, item, |w| state::wire(w, &k));
            }
            view::build(w, root, &k, &shared.explorers);
        })
    }

    /// What IDE `item` saves with the workspace, once it was built.
    pub fn settings(&self, w: &World, item: ItemId) -> Option<IdeDef> {
        self.shared.kept.get(w, item).map(|k| k.def(w))
    }

    /// A number that moves when what IDE `item` saves changes (a cheap check before
    /// [`Ide::settings`]); `None` before it was built.
    pub fn revision(&self, w: &World, item: ItemId) -> Option<u64> {
        self.shared.kept.get(w, item).map(|k| k.revision.get())
    }

    /// A file or a folder was moved or renamed (the file explorer's "source-moved", which the
    /// Program passes on): every IDE's tabs at or under `from` follow to `to`.
    pub fn moved(&self, w: &mut World, from: &str, to: &str) {
        for item in self.shared.kept.items() {
            if let Some(k) = self.shared.kept.get(w, item) {
                state::moved(w, &k, from, to);
            }
        }
    }

    /// Opens `source` (a granted file, or a project member's key) as a tab of IDE `item` and shows
    /// it; false when `item` is not a built IDE.
    pub fn open_tab(
        &self,
        w: &mut World,
        item: ItemId,
        source: Arc<str>,
        name: Arc<str>,
    ) -> bool {
        let Some(k) = self.shared.kept.get(w, item) else {
            return false;
        };
        state::open(w, &k, source, name);
        true
    }

    /// The IDEs built now.
    pub fn items(&self) -> Vec<ItemId> {
        self.shared.kept.items()
    }

    /// Every IDE with a tab of `source` shows it, without taking the keyboard: a selection made in
    /// another view is followed.
    pub fn follow(&self, w: &mut World, source: &str) {
        for item in self.shared.kept.items() {
            if let Some(k) = self.shared.kept.get(w, item) {
                state::show(w, &k, source);
            }
        }
    }

    /// An item was closed: its tabs leave their documents and its kept state goes. The Program
    /// then removes the item (its runs stop with it).
    pub fn close(&self, w: &mut World, item: ItemId) {
        if let Some(k) = self.shared.kept.get(w, item) {
            k.release(w);
        }
        self.shared.kept.forget(w, item);
        self.shared.explorers.forget(w, item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_name_says_its_language_and_its_usual_tools() {
        assert_eq!(language_of("build.sh"), Some("shellscript"));
        assert_eq!(language_of("flake.nix"), Some("nix"));
        assert_eq!(language_of("README"), None);
        assert_eq!(language_of("notes.txt"), None);
        let sh = LangTools::for_language("shellscript");
        assert_eq!(
            sh.linter,
            vec![Arc::<str>::from("shellcheck"), Arc::from("-")]
        );
        assert!(sh.valid() && LangTools::for_language("cobol") == LangTools::default());
        let long = LangTools {
            server: vec![Arc::from("x"); runs::MAX_ARGS + 1],
            ..Default::default()
        };
        assert!(!long.valid());
    }
}
