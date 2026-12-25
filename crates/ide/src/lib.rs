pub mod command;
mod credits;
pub mod firmware;
mod lang;
mod lingua;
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

pub const SIZE: [f32; 2] = [1120.0, 800.0];
pub const MAX_TABS: usize = 16;
pub const MAX_ROOTS: usize = 16;
pub const OP_SAVE: &str = "save a file";
pub const OP_TOOLS: &str = "inspect the language tools";
pub const INFO: &str = include_str!("info.txt");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    pub source: Arc<str>,
    pub name: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub source: Arc<str>,
    pub name: Arc<str>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LangTools {
    pub server: Vec<Arc<str>>,
    pub formatter: Vec<Arc<str>>,
    pub linter: Vec<Arc<str>>,
}

impl LangTools {
    pub fn valid(&self) -> bool {
        [&self.server, &self.formatter, &self.linter]
            .into_iter()
            .all(|c| {
                c.len() <= runs::MAX_ARGS
                    && c.iter()
                        .all(|a| a.len() <= runs::MAX_ARG_BYTES && !a.contains('\0'))
            })
    }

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

pub fn language_of(name: &str) -> Option<&'static str> {
    Some(match name.rsplit_once('.')?.1 {
        "rs" => "rust",
        "lingua" => "lingua",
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
    docs: Rc<DocStore>,
    explorers: Rc<lince_files::explorer::Store>,
}

pub struct TabShown(pub Rc<dyn Fn(&mut World, ItemId, &str)>);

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
    pub fn install(_w: &mut World, docs: Rc<DocStore>) -> Ide {
        Ide {
            shared: Rc::new(Shared {
                kept: PerItem::default(),
                docs,
                explorers: Rc::default(),
            }),
        }
    }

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

    pub fn settings(&self, w: &World, item: ItemId) -> Option<IdeDef> {
        self.shared.kept.get(w, item).map(|k| k.def(w))
    }

    pub fn revision(&self, w: &World, item: ItemId) -> Option<u64> {
        self.shared.kept.get(w, item).map(|k| k.revision.get())
    }

    pub fn stop_pending_drafts(&self, w: &mut World) -> bool {
        let mut idle = true;
        for item in self.shared.kept.items() {
            if let Some(k) = self.shared.kept.get(w, item) {
                for (_, (_, timer)) in k.draft_timers.borrow_mut().drain() {
                    w.cancel_timer(timer);
                }
                for (_, (_, timer)) in k.timers.borrow_mut().drain() {
                    w.cancel_timer(timer);
                }
                k.draft_generation
                    .set(k.draft_generation.get().wrapping_add(1));
                idle &= k.writing.get() == 0;
            }
        }
        idle
    }

    pub fn moved(&self, w: &mut World, from: &str, to: &str) {
        for item in self.shared.kept.items() {
            if let Some(k) = self.shared.kept.get(w, item) {
                state::moved(w, &k, from, to);
            }
        }
    }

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

    pub fn items(&self) -> Vec<ItemId> {
        self.shared.kept.items()
    }

    pub fn follow(&self, w: &mut World, source: &str) {
        for item in self.shared.kept.items() {
            if let Some(k) = self.shared.kept.get(w, item) {
                state::show(w, &k, source);
            }
        }
    }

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
