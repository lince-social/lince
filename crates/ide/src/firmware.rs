//! Compile the active granted IDE document. The emulator owner supplies the
//! separately admitted, atomic load/reset operation for a specific source.
use crate::state::{self, Kept};
use lince_content::world::World;
use lince_firmware_build::{Editor, Image, MAX_SOURCE, TOOLCHAIN, inspect, refuses};
use lince_life::form::{Asked, with_asked};
use lince_life::karma::firmware::FIRMWARE;
use lince_life::runs::{Ask, LifeRun};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc, sync::Arc};
type Install = Rc<dyn Fn(&Image) -> Result<(), String>>;
/// A provider registers the callback only after its device grants image-load
/// permission. It must validate the write epoch and idle event boundary at call time.
#[derive(Default)]
pub struct Targets(RefCell<BTreeMap<Arc<str>, Install>>);
impl Targets {
    pub fn connect(
        &self,
        source: Arc<str>,
        install: impl Fn(&Image) -> Result<(), String> + 'static,
    ) {
        self.0.borrow_mut().insert(source, Rc::new(install));
    }
    pub fn disconnect(&self, source: &str) {
        self.0.borrow_mut().remove(source);
    }
}
/// The documents that compiled an image, newest last (source, name): a device owner chooses the
/// one it admits image loads from and connects a [`Targets`] callback for that source alone.
#[derive(Default)]
pub struct Offers(RefCell<Vec<(Arc<str>, Arc<str>)>>);
impl Offers {
    /// The document that compiled an image last.
    pub fn latest(&self) -> Option<(Arc<str>, Arc<str>)> {
        self.0.borrow().last().cloned()
    }
    fn offer(&self, source: Arc<str>, name: Arc<str>) {
        let mut offers = self.0.borrow_mut();
        offers.retain(|(s, _)| *s != source);
        if offers.len() == 16 {
            offers.remove(0);
        }
        offers.push((source, name));
    }
}
struct Built {
    source: Arc<str>,
    doc_revision: u64,
    build_revision: u64,
    image: Image,
}
#[derive(Default)]
pub(crate) struct State {
    editor: Editor,
    built: Option<Built>,
}
pub(crate) fn build(w: &mut World, k: &Rc<Kept>) {
    // A Cargo or ESP-IDF document is never the in-process assembler's (Ailuros 14): it is named
    // with the reason and goes to the Program as its isolated build, before the assembler sees it.
    let refused = k
        .current(w)
        .and_then(|(tab, _)| refuses(&tab.name).map(|why| (tab, why)));
    if let Some((tab, why)) = refused {
        return program_build(w, k, &tab, &why);
    }
    let result = (|| -> Result<(String, crate::Tab), String> {
        let (tab, doc) = k
            .current(w)
            .ok_or("Open a granted RV32I source file first")?;
        let doc = doc.borrow();
        if doc.rope.len_bytes() > MAX_SOURCE {
            return Err("Firmware source exceeds 64 KiB".into());
        }
        let mut fw = k.firmware.borrow_mut();
        fw.editor.edit(doc.rope.to_string())?;
        let (build_revision, image) = fw
            .editor
            .build()
            .map_err(|e| format!("Line {} · {}", e.line, e.reason))?;
        // What the image needs is reported with the build, so an unsupported
        // instruction or peripheral is visible before anyone offers it a
        // device. A refusal here leaves the source and host tests available.
        let requirements =
            inspect(image.elf()).map_err(|e| format!("{} · {}", tab.name, e.reason()))?;
        let message = format!(
            "{} · {} · revision {} · {} ELF bytes · {} words · {} · SHA-256 {}",
            tab.name,
            TOOLCHAIN,
            doc.revision,
            image.elf().len(),
            requirements.words,
            match (requirements.peripherals.len(), requirements.unresolved) {
                (0, 0) => "no simulated peripheral".to_owned(),
                (_, unresolved) => {
                    let mut listed = requirements
                        .peripherals
                        .iter()
                        .map(|address| format!("{address:#010x}"))
                        .collect::<Vec<_>>();
                    if unresolved > 0 {
                        // The emulator decides these at run time.
                        listed.push(format!("{unresolved} unresolved access(es)"));
                    }
                    listed.join(" ")
                }
            },
            image
                .elf_hash
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
        fw.built = Some(Built {
            source: tab.source.clone(),
            doc_revision: doc.revision,
            build_revision,
            image,
        });
        Ok((message, tab))
    })();
    let message = match result {
        Ok((message, tab)) => {
            if w.ext::<Offers>().is_none() {
                w.set_ext(Rc::new(Offers::default()));
            }
            if let Some(offers) = w.ext::<Offers>() {
                offers.offer(tab.source, tab.name);
            }
            message
        }
        Err(e) => e,
    };
    state::say(w, k, &message);
}
/// The `karma.firmware` question that builds a Cargo or ESP-IDF document: `"op": "compile"` with
/// the document's granted source and name. The Program resolves the project from the grant and
/// runs the build as an explicit isolated job; no path is named here.
pub fn compile_form(source: &str, name: &str) -> serde_json::Value {
    serde_json::json!({ "op": "compile", "source": source, "name": name })
}

/// Sends `tab` to the Program's build and says the answer on the IDE's status line.
fn program_build(w: &mut World, k: &Rc<Kept>, tab: &crate::Tab, why: &str) {
    let spec = LifeRun::Ask(Ask::new(FIRMWARE, compile_form(&tab.source, &tab.name))).spec();
    let id = w.run(Some(k.item), None, &spec);
    state::say(
        w,
        k,
        &format!("{why}. Sent to the Program's isolated build; nothing was assembled here."),
    );
    let k2 = k.clone();
    w.on_run_end(id, move |w, run| {
        let said = with_asked(Some(run), |asked| match asked {
            Asked::Answer(answer) => answer
                .get("status")
                .and_then(|s| s.as_str())
                .unwrap_or("The Program's build answered.")
                .to_owned(),
            Asked::Failed(why) => format!("The Program's build refused it: {why}"),
            _ => "The Program's build was stopped.".to_owned(),
        });
        state::say(w, &k2, &said);
    });
}

pub(crate) fn load(w: &mut World, k: &Rc<Kept>) {
    let result = (|| -> Result<String, String> {
        let (tab, doc) = k.current(w).ok_or("Open the compiled document first")?;
        let mut fw = k.firmware.borrow_mut();
        let built = fw.built.as_ref().ok_or("Compile the source first")?;
        if tab.source != built.source || doc.borrow().revision != built.doc_revision {
            return Err("Source changed · compile again".into());
        }
        // Check the image again before the load: the emulator is offered only
        // what it can actually run, and the reason names the object.
        inspect(built.image.elf()).map_err(|e| e.reason())?;
        let install = w
            .ext::<Targets>()
            .and_then(|t| t.0.borrow().get(&tab.source).cloned())
            .ok_or("No admitted emulator image target for this document")?;
        let (rev, image) = (built.build_revision, built.image.clone());
        let descriptor = image.clone();
        fw.editor.load(rev, image, true, |_| install(&descriptor))?;
        Ok(format!("Loaded {} at the device boundary", tab.name))
    })();
    state::say(w, k, &result.unwrap_or_else(|e| e));
}
