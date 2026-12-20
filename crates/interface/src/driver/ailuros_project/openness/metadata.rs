//! Cargo metadata is always offline. A separate, explicitly requested vendor job
//! may prepare its read-only input. No raw Cargo report leaves the temporary store.
use super::{Castle, NodeIdx, Rc, World, caption, input, look};
use crate::driver::{
    ailuros_project::studies::{Generated, Inputs, jobs},
    experiment::worker,
};
use lince_ailuros_project::{
    dependencies::cargo::{self as graph, Graph},
    session::{Session, sha256_hex},
};
use lince_content::reactive::RtExt;
use lince_worker::{
    Budget, Cancel, Closure, ContentDir,
    closure::Limitsx,
    tool::{
        self, Outcome2, cargo,
        profile::{Profile, Provider},
    },
};
use std::{cell::RefCell, collections::BTreeMap, fs, path::PathBuf, sync::Arc};

const LIMITS: Limitsx = Limitsx {
    max_files: 16384,
    max_total_bytes: 128 << 20,
    max_file_bytes: 16 << 20,
    ..Limitsx::DEFAULT
};

struct Request {
    manifest: String,
    target: String,
    fetch: bool,
    tools: Profile,
    shim: PathBuf,
    inputs: Inputs,
    files: Vec<(String, Vec<u8>)>,
}

fn provider(tools: &Profile, id: &str) -> Result<Provider, String> {
    tools
        .provider(id)
        .filter(|p| {
            p.reviewed
                && p.version.is_some()
                && p.pins.as_ref().and_then(|p| p.compiler()).is_some()
        })
        .cloned()
        .ok_or_else(|| format!("Unavailable · verify Cargo and its compiler for {id} in Tools."))
}

fn prepare(
    w: &World,
    s: &Session,
    manifest: String,
    target: String,
    fetch: bool,
) -> Result<Request, String> {
    let manifest = if manifest.is_empty() {
        let manifests = graph::manifests(s);
        match manifests.as_slice() {
            [one] => one.clone(),
            [] => return Err("Stage a firmware Cargo.toml and Cargo.lock first.".into()),
            _ => return Err("Select the firmware Cargo.toml to resolve.".into()),
        }
    } else {
        manifest
    };
    if !graph::manifests(s).contains(&manifest) {
        return Err("Select a staged firmware manifest.".into());
    }
    let target = if target.is_empty() {
        cargo::TARGETS[0].to_owned()
    } else {
        target
    };
    if !cargo::TARGETS.contains(&target.as_str()) {
        return Err(format!(
            "Choose one reviewed target · {}",
            cargo::TARGETS.join(", ")
        ));
    }
    let tools = crate::firmware_tools::profile(|source| worker::program_of(w, source))?;
    provider(&tools, cargo::METADATA.id)?;
    if fetch {
        provider(&tools, cargo::VENDOR.id)?;
    }
    let shim = w
        .ext::<worker::ConfiningShim>()
        .ok_or("Unavailable · no confining worker.")?
        .0
        .clone();
    let inputs = Inputs(graph::inputs(s, &manifest, fetch)?);
    let root = manifest
        .strip_suffix("Cargo.toml")
        .ok_or("Choose a root Cargo.toml.")?;
    let mut size = 0u64;
    let mut files = Vec::new();
    for path in inputs.0.keys() {
        let relative = path
            .strip_prefix(root)
            .ok_or("A source lies outside the project.")?;
        let bytes = &s.sources()[path].bytes;
        size = size.saturating_add(bytes.len() as u64);
        if size > LIMITS.max_total_bytes || bytes.len() as u64 > LIMITS.max_file_bytes {
            return Err(
                "Keep each Cargo input under 16 MiB and the complete set under 128 MiB.".into(),
            );
        }
        files.push((relative.to_owned(), bytes.clone()));
    }
    Ok(Request {
        manifest,
        target,
        fetch,
        tools,
        shim,
        inputs,
        files,
    })
}

impl Request {
    fn run(self, cancel: &Cancel) -> Result<Generated, String> {
        let mut tree = Closure::new();
        let mut vendored = Closure::new();
        for (path, bytes) in self.files {
            if cancel.is_cancelled() {
                return Err("Cancelled.".into());
            }
            if lince_ailuros::firmware::record::credential(&path, &bytes).is_some()
                || (path.ends_with("Cargo.toml") || path.ends_with("Cargo.lock"))
                    && String::from_utf8_lossy(&bytes)
                        .split("://")
                        .skip(1)
                        .any(|s| {
                            s.split(['/', '"', '\'', ' '])
                                .next()
                                .is_some_and(|v| v.contains('@'))
                        })
            {
                return Err("Remove embedded credentials from the staged Cargo inputs.".into());
            }
            if let Some(relative) = path.strip_prefix("vendor/") {
                vendored.add_at(relative, bytes)
            } else {
                tree.add_at(&path, bytes)
            }
            .map_err(|_| "Invalid project or vendor member.")?;
        }
        let temp =
            tempfile::tempdir().map_err(|_| "Cannot prepare a disposable metadata directory.")?;
        let scratch = temp.path();
        let registry = scratch.join("registry");
        let mut store = ContentDir::new(scratch.join("store"))
            .map_err(|_| "Cannot prepare a disposable report store.")?;
        if self.fetch {
            let a = &cargo::VENDOR;
            let provider = provider(&self.tools, a.id)?;
            let invocation =
                tool::prepare_tree_within(a, &tree, BTreeMap::new(), None, scratch, &LIMITS)
                    .map_err(|_| "Locked fetch refused its input tree.")?
                    .produces_into(registry.clone())
                    .provided_by(&provider)
                    .confined_by(&self.shim);
            let budget = Budget::new(a.limits.memory, a.limits.cores);
            match tool::run(invocation,&budget,cancel,&mut store){
                Outcome2::Completed{..}=>{},
                Outcome2::Cancelled=>return Err("Fetch cancelled.".into()),
                _=>return Err("Locked fetch failed. Verify isolation, Cargo, lockfile and access to the declared registry.".into())
            }
        } else {
            fs::create_dir(&registry).map_err(|_| "Cannot prepare local vendor directory.")?;
            vendored
                .stage_into(&registry, &LIMITS)
                .map_err(|_| "Invalid local vendor directory.")?;
        }
        let a = &cargo::METADATA;
        let provider = provider(&self.tools, a.id)?;
        let pins = provider
            .pins
            .as_ref()
            .ok_or("Verify the Cargo installation first.")?;
        let identity = sha256_hex(
            format!(
                "{}\0{}",
                pins.program(),
                pins.compiler().ok_or("Missing compiler pin.")?
            )
            .as_bytes(),
        );
        let invocation = tool::prepare_tree_within(
            a,
            &tree,
            BTreeMap::from([("target", self.target.as_str())]),
            Some(&registry),
            scratch,
            &LIMITS,
        )
        .map_err(|_| "Cannot stage the locked manifest and sources for metadata.")?
        .provided_by(&provider)
        .confined_by(self.shim);
        let budget = Budget::new(a.limits.memory, a.limits.cores);
        let (report,version)=match tool::run(invocation,&budget,cancel,&mut store){
            Outcome2::Completed{outputs,version:Some(version),..}=>{
                let output=outputs.iter().find(|o|o.name==cargo::METADATA_REPORT).ok_or("Missing resolved graph.")?;
                let report=fs::read(&output.kept).map_err(|_|"Unreadable metadata report.")?;
                (report,version)
            }
            Outcome2::Cancelled=>return Err("Metadata cancelled.".into()),
            Outcome2::Unavailable(_)=>return Err("Cargo or the required confinement is unavailable. Verify the toolchain again.".into()),
            Outcome2::Stopped(_)=>return Err("Cargo reached a resource limit. Use a smaller workspace.".into()),
            Outcome2::Refused(_)=>return Err("Metadata refused. A complete resolution of at most 16 MiB is required.".into()),
            _=>return Err("No offline resolution. Check Cargo.lock, target and vendor contents or request a separate locked fetch.".into()),
        };
        let result = Graph::project(
            &report,
            &self.manifest,
            &self.target,
            &version,
            &identity,
            self.fetch,
            &self.inputs.0,
        )?;
        Ok(Generated {
            files: vec![],
            path: graph::report_path(&self.manifest, &self.target),
            inputs: self.inputs,
            producer: result.producer(),
            bytes: result.encode()?,
        })
    }
}

pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    use crate::driver::ailuros_project::studies::records;
    let row = look::wrap_row(w, section);
    let manifest = input(w, row, "Firmware manifest", 300.);
    let target = input(w, row, "Cargo target", 210.);
    caption(
        w,
        section,
        "A blank manifest selects the only workspace. The default target is riscv32imc-unknown-none-elf. Offline resolution reads staged vendor/ files and manifest-enabled features.",
    );
    caption(
        w,
        section,
        "Fetch contacts the registries and repositories named in this project. Fetched sources are discarded after resolution.",
    );
    let row = look::wrap_row(w, section);
    let running = Rc::new(RefCell::new(std::sync::Weak::<Cancel>::new()));
    for (fetch, title) in [
        (false, "Resolve Cargo graph offline"),
        (true, "Fetch locked crates and resolve"),
    ] {
        let v = view.clone();
        let running = running.clone();
        look::button(w, row, title, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            if running.borrow().upgrade().is_some() {
                return v.say(w, "A resolution is already running.");
            }
            let [manifest, target] = records::values(w, [manifest, target]);
            let req = prepare(w, &shared.session.borrow(), manifest, target, fetch);
            let req = match req {
                Ok(req) => req,
                Err(e) => return v.say(w, e),
            };
            let Ok(cancel) = Cancel::new().map(Arc::new) else {
                return v.say(w, "Cannot prepare job cancellation.");
            };
            *running.borrow_mut() = Arc::downgrade(&cancel);
            let token = cancel.clone();
            let budget_ms = (cargo::METADATA.limits.wall.as_millis()
                + if fetch {
                    cargo::VENDOR.limits.wall.as_millis()
                } else {
                    0
                }) as u64
                + 5_000;
            jobs::submit_if(
                w,
                &v,
                &shared,
                title,
                budget_ms,
                move || req.run(&cancel),
                move || !token.is_cancelled(),
            )
        });
    }
    look::button(w, row, "Cancel Cargo resolution", move |_| {
        if let Some(token) = running.borrow().upgrade() {
            token.cancel()
        }
    });
    records::show(w, section, view, "Cargo resolutions", |w, s| {
        let mut lines = graph::manifests(s)
            .into_iter()
            .map(|m| format!("Manifest · {m}"))
            .collect::<Vec<_>>();
        let available = crate::firmware_tools::profile(|source| worker::program_of(w, source))
            .and_then(|tools| provider(&tools, cargo::METADATA.id));
        lines.push(if available.is_ok()&&w.ext::<worker::ConfiningShim>().is_some(){"Reviewed metadata provider selected.".into()}
            else{"Live resolution unavailable. Verify Cargo and the confining worker in Tools. Saved graphs remain readable.".into()});
        for path in s.sources().keys().filter(|p| p.starts_with(graph::PREFIX)) {
            match Graph::read(s, path) {
                Ok((manifest, g)) => lines.push(format!(
                    "{manifest} · {} · Cargo {} · {} packages · {}",
                    g.target,
                    g.cargo,
                    g.crates.len(),
                    if g.fetched {
                        "separate locked fetch"
                    } else {
                        "local inputs"
                    }
                )),
                Err(e) => lines.push(e),
            }
        }
        Ok(lines.join("\n"))
    });
}
