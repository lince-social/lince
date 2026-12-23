//! What a dynamically linked program opens before its own first instruction, read from the
//! program's own ELF: its interpreter and the shared objects its loader resolves.
//!
//! [`LOADER`](crate::tool::LOADER) names the system's loader and library directories, which is
//! where a program built against the host's C library finds them. A program from a Nix store
//! does not: its `PT_INTERP` names a loader inside one store path and its `DT_RUNPATH` names the
//! store paths of its libraries (`/nix/store/<hash>-glibc-<v>/lib/ld-linux-x86-64.so.2`, the
//! `systemd` libs that carry `libudev.so.1`, and so on). Under the confinement none of those is
//! reachable, so the kernel refuses the `execve` before the program exists.
//!
//! [`loaded_by`] answers with **exactly the files the loader would open**, and nothing about
//! them is guessed or widened:
//!
//! - **files, never folders.** Each entry is one regular file; a sibling in the same folder (or
//!   any other file of the same store path) is not reachable through it;
//! - **only what the ELF names.** The interpreter `PT_INTERP` names, then every `DT_NEEDED` of
//!   every object reached, resolved the way the loader resolves it: the object's own
//!   `DT_RUNPATH`, or without one its `DT_RPATH` and those of the objects that loaded it, then
//!   the loader's own default folders ([`default_dirs`]: glibc's compiled-in `SYSTEM_DIRS`,
//!   which a Nix glibc sets to its own `lib/` and its libgcc's). `$ORIGIN` is expanded; an entry that is relative, empty or names any other token is skipped, which
//!   only narrows. A name already loaded (by the name it was asked for or its `DT_SONAME`) is
//!   not searched again, as the loader does not search it again;
//! - **only ELF shared objects of the program's own machine.** A candidate that is not one is
//!   skipped exactly as the loader skips it, so a `DT_NEEDED` cannot name a private file into the
//!   grant: a key, a configuration or a document is not an ELF shared object and is never
//!   returned;
//! - **bounded.** At most [`MAX_OBJECTS`] objects (the reviewed CAD engines have their
//!   own bound) and [`MAX_STRING`] bytes per name. Exceeding either refuses the graph.
//!
//! Nothing here runs a program, asks a package manager or reads the system's loader cache: it
//! reads ELF headers and nothing else. A library only the cache or `LD_LIBRARY_PATH` would find
//! is not resolved — the confined tool has neither — and a program that needs one fails to start,
//! which is the safe direction.
//!
//! Only 64-bit little-endian objects are read, which is every host this crate was reviewed for
//! (`x86_64` and `aarch64`); anything else is an error, so nothing is derived for it.

use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// The most objects one program may load before the answer is refused: the program, its
/// interpreter and its shared objects together.
pub const MAX_OBJECTS: usize = 64;

/// KiCad 10's CLI and its drawing engines link wxWidgets, GTK and WebKit.
/// The pinned Nix build needs over 300 shared objects for a single engine.
/// OpenROAD 26Q3 links 130 direct libraries for placement and optimization.
/// Only reviewed CAD engines may use this graph, with the same per-file checks.
const MAX_CAD_OBJECTS: usize = 512;

/// The longest name, path or search list one dynamic entry may hold, in bytes (`PATH_MAX`).
pub const MAX_STRING: u64 = 4096;

/// The largest loader [`default_dirs`] reads whole. glibc's is about 250 KiB.
pub const MAX_LOADER_BYTES: u64 = 16 * 1024 * 1024;

/// The most program headers and dynamic entries read from one object.
const MAX_HEADERS: u64 = 256;
const MAX_DYNAMIC: u64 = 4096;

const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const PT_INTERP: u32 = 3;
const ET_DYN: u16 = 3;
const DT_NULL: i64 = 0;
const DT_NEEDED: i64 = 1;
const DT_STRTAB: i64 = 5;
const DT_STRSZ: i64 = 10;
const DT_SONAME: i64 = 14;
const DT_RPATH: i64 = 15;
const DT_RUNPATH: i64 = 29;

/// What one ELF object says about loading: the parts [`loaded_by`] follows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dynamic {
    /// `e_type`: `ET_EXEC` (2) or `ET_DYN` (3) for anything a loader maps.
    pub kind: u16,
    /// `e_machine`, which every object one program loads must share.
    pub machine: u16,
    /// `PT_INTERP`, as written.
    pub interpreter: Option<String>,
    /// `DT_NEEDED`, in order.
    pub needed: Vec<String>,
    /// `DT_SONAME`.
    pub soname: Option<String>,
    /// `DT_RPATH`, as written (colon-separated).
    pub rpath: Option<String>,
    /// `DT_RUNPATH`, as written (colon-separated).
    pub runpath: Option<String>,
}

/// Reads the loading facts of the ELF at `path`: its type, machine, interpreter and dynamic
/// section. An error for anything that is not a 64-bit little-endian ELF, or whose headers point
/// outside the file or past the bounds above.
pub fn read(path: &Path) -> Result<Dynamic, String> {
    // Non-blocking, so a name that is a FIFO cannot hold this thread at `open`; anything that is
    // not a regular file is refused before a byte is read.
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    let len = meta.len();
    let at = |offset: u64, size: u64| -> Result<Vec<u8>, String> {
        let end = offset
            .checked_add(size)
            .filter(|end| *end <= len)
            .ok_or_else(|| format!("{}: a header points past its end", path.display()))?;
        let mut bytes = vec![0u8; (end - offset) as usize];
        file.read_exact_at(&mut bytes, offset)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(bytes)
    };
    let header = at(0, 64)
        .map_err(|_| format!("{} is not an ELF object", path.display()))?;
    if header[..4] != *b"\x7fELF" {
        return Err(format!("{} is not an ELF object", path.display()));
    }
    if header[4] != 2 || header[5] != 1 {
        return Err(format!(
            "{} is not a 64-bit little-endian ELF object",
            path.display()
        ));
    }
    let mut dynamic = Dynamic {
        kind: u16_at(&header, 16),
        machine: u16_at(&header, 18),
        ..Dynamic::default()
    };
    let phoff = u64_at(&header, 32);
    let phentsize = u64::from(u16_at(&header, 54));
    let phnum = u64::from(u16_at(&header, 56));
    if phnum > MAX_HEADERS || (phnum > 0 && phentsize < 56) {
        return Err(format!("{}: unreadable program headers", path.display()));
    }
    // (type, offset, address, size in the file) of every program header.
    let headers: Vec<(u32, u64, u64, u64)> = if phnum == 0 {
        Vec::new()
    } else {
        at(phoff, phentsize * phnum)?
            .chunks_exact(phentsize as usize)
            .map(|h| (u32_at(h, 0), u64_at(h, 8), u64_at(h, 16), u64_at(h, 32)))
            .collect()
    };
    let string = |offset: u64, limit: u64| -> Result<String, String> {
        let size = limit.min(MAX_STRING).min(len.saturating_sub(offset));
        let bytes = at(offset, size)?;
        let end = bytes
            .iter()
            .position(|b| *b == 0)
            .ok_or_else(|| format!("{}: a name past {MAX_STRING} bytes", path.display()))?;
        String::from_utf8(bytes[..end].to_vec())
            .map_err(|_| format!("{}: a name that is not text", path.display()))
    };
    for &(kind, offset, _, size) in &headers {
        if kind == PT_INTERP {
            dynamic.interpreter = Some(string(offset, size)?);
        }
    }
    let Some(&(_, offset, _, size)) = headers.iter().find(|h| h.0 == PT_DYNAMIC) else {
        // Statically linked: nothing to load.
        return Ok(dynamic);
    };
    let entries = at(offset, (size / 16).min(MAX_DYNAMIC) * 16)?;
    let mut strtab = None;
    let mut strsz = None;
    let mut wanted: Vec<(i64, u64)> = Vec::new();
    for entry in entries.chunks_exact(16) {
        let tag = u64_at(entry, 0) as i64;
        let value = u64_at(entry, 8);
        match tag {
            DT_NULL => break,
            DT_STRTAB => strtab = Some(value),
            DT_STRSZ => strsz = Some(value),
            DT_NEEDED | DT_SONAME | DT_RPATH | DT_RUNPATH => wanted.push((tag, value)),
            _ => {}
        }
    }
    if wanted.is_empty() {
        return Ok(dynamic);
    }
    let (Some(address), Some(strsz)) = (strtab, strsz) else {
        return Err(format!("{}: a dynamic section without strings", path.display()));
    };
    // `DT_STRTAB` is an address; the loadable segment that holds it says where it is in the file.
    let base = headers
        .iter()
        .find(|&&(kind, _, vaddr, filesz)| {
            kind == PT_LOAD && vaddr <= address && address < vaddr.saturating_add(filesz)
        })
        .map(|&(_, offset, vaddr, _)| offset + (address - vaddr))
        .ok_or_else(|| format!("{}: its strings are in no loaded segment", path.display()))?;
    for (tag, index) in wanted {
        if index >= strsz {
            return Err(format!("{}: a name outside its strings", path.display()));
        }
        let text = string(base + index, strsz - index)?;
        match tag {
            DT_NEEDED => dynamic.needed.push(text),
            DT_SONAME => dynamic.soname = Some(text),
            DT_RPATH => dynamic.rpath = Some(text),
            _ => dynamic.runpath = Some(text),
        }
    }
    Ok(dynamic)
}

/// The files the loader opens to start `program`, in the order it opens them: the interpreter
/// first, then every shared object, each as its canonical path. Empty for a statically linked
/// program. An error for a program that is not a 64-bit little-endian ELF (a script, above all),
/// whose interpreter is not one, or that would load more than [`MAX_OBJECTS`] objects.
///
/// A `DT_NEEDED` this cannot resolve is left out: the loader would not find it either, or would
/// find it only through a cache or a variable the confined tool does not have.
pub fn loaded_by(program: &Path) -> Result<Vec<PathBuf>, String> {
    resolve(program, None, None, MAX_OBJECTS)
}

/// Icarus loads modules beside its helpers, which have their own $ORIGIN.
pub(super) fn loaded_modules(
    program: &Path,
    directory: &Path,
    modules: &[&'static str],
) -> Result<Vec<PathBuf>, String> {
    resolve(program, Some(directory), modules.iter().copied(), MAX_OBJECTS)
}

/// Resolve one CAD program with its selected engines. KiCad loads named
/// engines at runtime. OpenROAD links the layout engine directly.
pub(super) fn loaded_with(
    program: &Path,
    engines: impl IntoIterator<Item = &'static str>,
) -> Result<Vec<PathBuf>, String> {
    resolve(program, None, engines, MAX_CAD_OBJECTS)
}

fn resolve(
    program: &Path,
    directory: Option<&Path>,
    engines: impl IntoIterator<Item = &'static str>,
    max_objects: usize,
) -> Result<Vec<PathBuf>, String> {
    let exe = fs::canonicalize(program).map_err(|e| format!("{}: {e}", program.display()))?;
    let main = read(&exe)?;
    let Some(interpreter) = main.interpreter.clone() else {
        return Ok(Vec::new());
    };
    let named = PathBuf::from(&interpreter);
    if !named.is_absolute() {
        return Err(format!("{}: a relative interpreter {interpreter}", exe.display()));
    }
    let loader = fs::canonicalize(&named).map_err(|e| format!("{interpreter}: {e}"))?;
    let ld = read(&loader)?;
    if ld.kind != ET_DYN || ld.machine != main.machine {
        return Err(format!("{interpreter} is not a loader for this program"));
    }
    // Searched after every list an object names, as the loader searches them.
    let defaults = default_dirs(&loader)?;

    let mut files: Vec<PathBuf> = vec![loader];
    // Every name an object is already loaded under: what it was asked for by and its `SONAME`.
    let mut names: Vec<String> = Vec::new();
    if let Some(name) = named.file_name().and_then(|n| n.to_str()) {
        names.push(name.to_string());
    }
    names.extend(ld.soname.clone());
    let origin = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    // (the object, the folder its `$ORIGIN` names, the `DT_RPATH` folders it inherits)
    let mut queue: VecDeque<(Dynamic, PathBuf, Vec<PathBuf>)> = VecDeque::new();
    let rpath = search(main.rpath.as_deref(), &origin);
    let machine = main.machine;
    queue.push_back((main, origin.clone(), rpath));
    let origin = directory.unwrap_or(&origin);
    for name in engines {
        let path = origin.join(name);
        if path.try_exists().map_err(|e| format!("{}: {e}", path.display()))? {
            let module = read(&path)?;
            if module.kind != ET_DYN || module.machine != machine || module.interpreter.is_some()
                || !fs::canonicalize(&path).is_ok_and(|p| p == path)
            {
                return Err(format!("{} is not the installed engine", path.display()));
            }
            files.push(path);
            let rpath = search(module.rpath.as_deref(), origin);
            queue.push_back((module, origin.to_path_buf(), rpath));
        }
    }
    while let Some((object, origin, inherited)) = queue.pop_front() {
        let dirs: Vec<PathBuf> = match object.runpath.as_deref() {
            Some(runpath) => search(Some(runpath), &origin),
            None => inherited.clone(),
        };
        for name in &object.needed {
            if names.contains(name) {
                continue;
            }
            let candidates: Vec<PathBuf> = if name.contains('/') {
                expand(name, &origin).into_iter().collect()
            } else {
                dirs.iter()
                    .chain(defaults.iter())
                    .map(|dir| dir.join(name))
                    .collect()
            };
            let Some((found, library)) = candidates.into_iter().find_map(|candidate| {
                let library = read(&candidate).ok()?;
                (library.kind == ET_DYN && library.machine == object.machine)
                    .then_some((candidate, library))
            }) else {
                continue;
            };
            let canonical =
                fs::canonicalize(&found).map_err(|e| format!("{}: {e}", found.display()))?;
            names.push(name.clone());
            names.extend(library.soname.clone());
            if files.contains(&canonical) {
                continue;
            }
            if files.len() + 1 >= max_objects {
                return Err(format!(
                    "{} loads more than {max_objects} objects",
                    exe.display()
                ));
            }
            files.push(canonical);
            // A library's `$ORIGIN` is the folder it was found in, as the loader names it.
            let next_origin = found.parent().map(Path::to_path_buf).unwrap_or_default();
            let mut next_inherited = search(library.rpath.as_deref(), &next_origin);
            next_inherited.extend(inherited.iter().cloned());
            queue.push_back((library, next_origin, next_inherited));
        }
    }
    Ok(files)
}

/// The folders `loader` searches after every list an object names: glibc's `SYSTEM_DIRS`, which
/// its build writes into the loader as one run of absolute folder names, each ending in `/` and
/// ended by a NUL (`gen-trusted-dirs.awk`). A Nix glibc names its own `lib/` and its libgcc's
/// `lib/` there; a distribution's names `/usr/lib/` or its multiarch folders, which
/// [`LOADER`](crate::tool::LOADER) already covers.
///
/// Read as every NUL-ended run of printable text in the file that starts and ends with `/`, in
/// the order the file holds them. A run that is not one of those folders only adds a place to
/// look: nothing found there is granted unless an object names it and it is an ELF shared object
/// of the program's machine, so a stray folder can make the answer narrower and never wider.
pub fn default_dirs(loader: &Path) -> Result<Vec<PathBuf>, String> {
    let size = fs::metadata(loader)
        .map_err(|e| format!("{}: {e}", loader.display()))?
        .len();
    if size > MAX_LOADER_BYTES {
        return Err(format!(
            "{} is past the {MAX_LOADER_BYTES} bytes a loader is read to",
            loader.display()
        ));
    }
    let bytes = fs::read(loader).map_err(|e| format!("{}: {e}", loader.display()))?;
    let mut dirs: Vec<PathBuf> = Vec::new();
    // The last run has no NUL after it, so it is not a string the loader holds.
    let mut runs: Vec<&[u8]> = bytes.split(|b| *b == 0).collect();
    runs.pop();
    for run in runs {
        if run.len() < 2
            || run.len() as u64 > MAX_STRING
            || run.first() != Some(&b'/')
            || run.last() != Some(&b'/')
            || !run.iter().all(u8::is_ascii_graphic)
        {
            continue;
        }
        let text = String::from_utf8_lossy(run);
        let dir = PathBuf::from(text.trim_end_matches('/'));
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    Ok(dirs)
}

/// The folders of one colon-separated search list, `$ORIGIN` expanded. An entry that is empty
/// (which a loader reads as the working directory), relative, or names any other token is left
/// out.
fn search(list: Option<&str>, origin: &Path) -> Vec<PathBuf> {
    list.unwrap_or_default()
        .split(':')
        .filter_map(|entry| expand(entry, origin))
        .collect()
}

/// One entry with `$ORIGIN` replaced, if what remains is an absolute path naming no other token
/// (`$LIB`, `$PLATFORM`).
fn expand(entry: &str, origin: &Path) -> Option<PathBuf> {
    let origin = origin.to_str()?;
    let text = entry
        .replace("${ORIGIN}", origin)
        .replace("$ORIGIN", origin);
    (text.starts_with('/') && !text.contains('$')).then(|| PathBuf::from(text))
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("eight bytes"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    const X86_64: u16 = 62;
    const AARCH64: u16 = 183;
    const ET_EXEC: u16 = 2;

    /// A minimal 64-bit little-endian ELF: one loadable segment over the whole file (so an
    /// address is its file offset), `PT_INTERP` when given, and a `PT_DYNAMIC` holding `entries`
    /// when there are any.
    fn object(kind: u16, machine: u16, interp: Option<&str>, entries: &[(i64, &str)]) -> Vec<u8> {
        let phnum = 1 + usize::from(interp.is_some()) + usize::from(!entries.is_empty());
        let after = 64 + phnum * 56;
        let mut tail: Vec<u8> = Vec::new();
        let interp_at = after;
        if let Some(interp) = interp {
            tail.extend(interp.as_bytes());
            tail.push(0);
        }
        let strtab_at = after + tail.len();
        let mut strtab = vec![0u8];
        let mut dynamic: Vec<(i64, u64)> = Vec::new();
        for (tag, text) in entries {
            dynamic.push((*tag, strtab.len() as u64));
            strtab.extend(text.as_bytes());
            strtab.push(0);
        }
        dynamic.push((DT_STRTAB, strtab_at as u64));
        dynamic.push((DT_STRSZ, strtab.len() as u64));
        dynamic.push((DT_NULL, 0));
        tail.extend(&strtab);
        while (after + tail.len()) % 8 != 0 {
            tail.push(0);
        }
        let dynamic_at = after + tail.len();
        for (tag, value) in &dynamic {
            tail.extend(tag.to_le_bytes());
            tail.extend(value.to_le_bytes());
        }
        let total = (after + tail.len()) as u64;
        let mut out = vec![0u8; 64];
        out[..4].copy_from_slice(b"\x7fELF");
        out[4] = 2;
        out[5] = 1;
        out[6] = 1;
        out[16..18].copy_from_slice(&kind.to_le_bytes());
        out[18..20].copy_from_slice(&machine.to_le_bytes());
        out[20..24].copy_from_slice(&1u32.to_le_bytes());
        out[32..40].copy_from_slice(&64u64.to_le_bytes());
        out[52..54].copy_from_slice(&64u16.to_le_bytes());
        out[54..56].copy_from_slice(&56u16.to_le_bytes());
        out[56..58].copy_from_slice(&(phnum as u16).to_le_bytes());
        let mut header = |kind: u32, at: u64, size: u64| {
            let mut h = vec![0u8; 56];
            h[..4].copy_from_slice(&kind.to_le_bytes());
            h[8..16].copy_from_slice(&at.to_le_bytes());
            h[16..24].copy_from_slice(&at.to_le_bytes());
            h[32..40].copy_from_slice(&size.to_le_bytes());
            h[40..48].copy_from_slice(&size.to_le_bytes());
            out.extend(h);
        };
        header(PT_LOAD, 0, total);
        if let Some(interp) = interp {
            header(PT_INTERP, interp_at as u64, interp.len() as u64 + 1);
        }
        if !entries.is_empty() {
            header(PT_DYNAMIC, dynamic_at as u64, (dynamic.len() * 16) as u64);
        }
        out.extend(tail);
        out
    }

    fn library(entries: &[(i64, &str)]) -> Vec<u8> {
        object(ET_DYN, X86_64, None, entries)
    }

    /// A loader whose file holds its default folders the way glibc's build writes them: one run
    /// of absolute names, each ending in `/` and ended by a NUL, among other text.
    fn loader_searching(dirs: &[&Path]) -> Vec<u8> {
        let mut bytes = library(&[(DT_SONAME, "ld-linux-x86-64.so.2")]);
        bytes.extend(b"\0%s: cannot open\0relative/lib/\0");
        for dir in dirs {
            bytes.extend(format!("{}/", text(dir)).as_bytes());
            bytes.push(0);
        }
        bytes.extend(b"/etc/ld.so.cache\0");
        bytes
    }

    fn put(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
        fs::write(path, bytes).expect("written");
    }

    fn text(path: &Path) -> String {
        path.to_str().expect("a UTF-8 path").to_string()
    }

    #[test]
    fn an_icarus_module_resolves_its_own_origin_beside_the_helpers() {
        let scratch = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(scratch.path()).unwrap();
        let program = root.join("bin/vvp");
        let loader = root.join("ld.so");
        let dir = root.join("lib/ivl");
        let module = dir.join("system.vpi");
        let dependency = dir.join("libtrace.so");
        put(&loader, &loader_searching(&[]));
        put(&program, &object(ET_EXEC, X86_64, Some(&text(&loader)), &[]));
        put(&root.join("bin/libtrace.so"), &library(&[]));
        put(&dependency, &library(&[]));
        put(&module, &library(&[(DT_RUNPATH, "$ORIGIN"), (DT_NEEDED, "libtrace.so")]));
        assert_eq!(
            loaded_modules(&program, &dir, &["system.vpi"]).unwrap(),
            [loader, module, dependency]
        );
    }

    #[test]
    fn a_kicad_engine_grants_its_own_dependencies_but_not_another_engine_or_a_link() {
        let scratch = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(scratch.path()).unwrap();
        let program = root.join("kicad-cli");
        let loader = root.join("ld.so");
        let engine = root.join("_eeschema.kiface");
        let library_path = root.join("libsheet.so");
        put(&loader, &loader_searching(&[&root]));
        put(&program, &object(ET_EXEC, X86_64, Some(&text(&loader)), &[]));
        put(&library_path, &library(&[]));
        put(&engine, &library(&[(DT_NEEDED, "libsheet.so")]));
        put(&root.join("_pcbnew.kiface"), &library(&[]));
        assert_eq!(loaded_by(&program).unwrap(), [loader.clone()]);
        assert_eq!(
            loaded_with(&program, Some("_eeschema.kiface")).unwrap(),
            [loader, engine.clone(), library_path.clone()]
        );
        let both = loaded_with(
            &program,
            crate::tool::kicad::engines(&crate::tool::kicad::NETLIST).iter().copied(),
        ).unwrap();
        assert!(both.contains(&root.join("_pcbnew.kiface")));
        assert!(both.contains(&engine));
        assert_eq!(both.iter().filter(|path| *path == &library_path).count(), 1);
        fs::remove_file(&engine).unwrap();
        std::os::unix::fs::symlink(library_path, &engine).unwrap();
        assert!(loaded_with(&program, Some("_eeschema.kiface")).is_err());
    }

    #[test]
    fn kicad_can_load_a_graphical_engine_but_still_has_a_finite_closure() {
        let scratch = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(scratch.path()).unwrap();
        let program = root.join("kicad-cli");
        let engine = root.join("_eeschema.kiface");
        let loader = root.join("ld.so");
        put(&loader, &loader_searching(&[&root]));
        put(&engine, &library(&[]));
        let names: Vec<_> = (0..MAX_CAD_OBJECTS).map(|i| format!("lib{i}.so")).collect();
        for name in &names {
            put(&root.join(name), &library(&[]));
        }
        let entries: Vec<_> = names.iter().map(|name| (DT_NEEDED, name.as_str())).collect();
        put(&program, &object(ET_EXEC, X86_64, Some(&text(&loader)), &entries[..354]));
        assert!(loaded_by(&program).is_err());
        let files = loaded_with(&program, Some("_eeschema.kiface")).unwrap();
        assert_eq!(files.len(), 356);
        assert!(files.contains(&root.join("lib353.so")));
        assert!(!files.contains(&root.join("lib354.so")));
        put(&program, &object(ET_EXEC, X86_64, Some(&text(&loader)), &entries));
        assert!(
            loaded_with(&program, Some("_eeschema.kiface"))
                .unwrap_err()
                .contains(&format!("more than {MAX_CAD_OBJECTS} objects"))
        );
    }

    #[test]
    fn reviewed_layout_loads_its_declared_libraries_within_the_cad_bound() {
        use crate::tool::{loaded_readable, openroad};

        let scratch = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(scratch.path()).unwrap();
        let program = root.join("openroad");
        let loader = root.join("ld.so");
        put(&loader, &loader_searching(&[&root]));
        let names: Vec<_> = (0..MAX_CAD_OBJECTS).map(|i| format!("lib{i}.so")).collect();
        for name in &names {
            put(&root.join(name), &library(&[]));
        }
        let entries: Vec<_> = names.iter().map(|name| (DT_NEEDED, name.as_str())).collect();
        // The pinned 26Q3 ELF names 130 direct dependencies before transitive ones.
        put(&program, &object(ET_EXEC, X86_64, Some(&text(&loader)), &entries[..130]));
        assert!(loaded_by(&program).is_err());
        assert!(loaded_readable(&openroad::TIMING, &program).is_empty());
        let files = loaded_readable(&openroad::FLOW, &program);
        assert_eq!(files.len(), 131);
        assert!(files.contains(&root.join("lib129.so")));
        assert!(!files.contains(&root.join("lib130.so")));
        put(&program, &object(ET_EXEC, X86_64, Some(&text(&loader)), &entries));
        assert!(loaded_readable(&openroad::FLOW, &program).is_empty());
    }

    /// A store laid out the way Nix lays one out: a loader whose default folders are its own
    /// (with the C library) and libgcc's, `libudev` behind a versioned link in a store path of
    /// its own with its own `RUNPATH`, `libcap` in a third, and a program whose `RUNPATH` names
    /// two of them, `$ORIGIN`, a folder of private files, a folder of another machine's
    /// libraries, an empty entry, a relative entry and an unexpanded token.
    #[test]
    fn the_loader_opens_exactly_the_files_the_program_names_and_nothing_beside_them() {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = fs::canonicalize(scratch.path()).expect("canonical");
        let glibc = root.join("store/aaaa-glibc-2.42/lib");
        let libgcc = root.join("store/ffff-xgcc-15.2.0-libgcc/lib");
        let udev = root.join("store/bbbb-systemd-minimal-libs/lib");
        let cap = root.join("store/cccc-libcap/lib");
        let arm = root.join("store/dddd-aarch64-systemd/lib");
        let secret = root.join("home/.ssh");
        let espflash = root.join("store/eeee-espflash-3.3.0");

        let loader = glibc.join("ld-linux-x86-64.so.2");
        put(&loader, &loader_searching(&[&glibc, &libgcc]));
        put(&glibc.join("libc.so.6"), &library(&[(DT_SONAME, "libc.so.6")]));
        put(&libgcc.join("libgcc_s.so.1"), &library(&[(DT_SONAME, "libgcc_s.so.1")]));
        // In the same folder as two granted libraries, and needed by nothing.
        put(&glibc.join("libm.so.6"), &library(&[(DT_SONAME, "libm.so.6")]));
        let udev_runpath = format!("{}:{}", text(&cap), text(&glibc));
        put(
            &udev.join("libudev.so.1.7.0"),
            &library(&[
                (DT_SONAME, "libudev.so.1"),
                (DT_NEEDED, "libcap.so.2"),
                (DT_NEEDED, "libc.so.6"),
                (DT_RUNPATH, &udev_runpath),
            ]),
        );
        symlink("libudev.so.1.7.0", udev.join("libudev.so.1")).expect("link");
        put(&udev.join("private.key"), b"not a library\n");
        put(&cap.join("libcap.so.2"), &library(&[(DT_SONAME, "libcap.so.2")]));
        // The right name, the wrong machine, earlier in the search list.
        put(
            &arm.join("libudev.so.1"),
            &object(ET_DYN, AARCH64, None, &[(DT_SONAME, "libudev.so.1")]),
        );
        put(&secret.join("id_ed25519"), b"-----BEGIN OPENSSH PRIVATE KEY-----\n");
        put(&espflash.join("lib/libhelper.so"), &library(&[(DT_SONAME, "libhelper.so")]));

        let runpath = format!(
            "{}:{}:$ORIGIN/../lib:{}::relative/lib:$LIB/x",
            text(&arm),
            text(&udev),
            text(&secret)
        );
        let program = espflash.join("bin/espflash");
        put(
            &program,
            &object(
                ET_DYN,
                X86_64,
                Some(&text(&loader)),
                &[
                    (DT_NEEDED, "libudev.so.1"),
                    (DT_NEEDED, "libgcc_s.so.1"),
                    (DT_NEEDED, "libc.so.6"),
                    (DT_NEEDED, "ld-linux-x86-64.so.2"),
                    (DT_NEEDED, "id_ed25519"),
                    (DT_NEEDED, "libabsent.so.9"),
                    (DT_NEEDED, "libhelper.so"),
                    (DT_RUNPATH, &runpath),
                ],
            ),
        );

        let loaded = loaded_by(&program).expect("a readable program");
        assert_eq!(
            loaded,
            [
                loader.clone(),
                // The link's target: the file the loader really maps.
                udev.join("libudev.so.1.7.0"),
                // On no `RUNPATH`: found in the loader's own default folders, as it finds them.
                libgcc.join("libgcc_s.so.1"),
                glibc.join("libc.so.6"),
                // Through `$ORIGIN/../lib`.
                espflash.join("lib/libhelper.so"),
                // Through libudev's own `RUNPATH`, after every name of the program itself.
                cap.join("libcap.so.2"),
            ]
        );
        // Files, never folders, and none of what sits beside them.
        for path in &loaded {
            assert!(path.is_file(), "{} is one file", path.display());
        }
        for absent in [
            glibc.join("libm.so.6"),
            udev.join("private.key"),
            secret.join("id_ed25519"),
            arm.join("libudev.so.1"),
        ] {
            assert!(!loaded.contains(&absent), "{} was granted", absent.display());
        }
        assert!(
            !loaded.iter().any(|path| path.starts_with(&secret)),
            "a private file named as a library is not an ELF shared object and is never granted"
        );
    }

    #[test]
    fn a_dt_rpath_is_inherited_by_what_it_loads_and_a_dt_runpath_is_not() {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = fs::canonicalize(scratch.path()).expect("canonical");
        let glibc = root.join("glibc/lib");
        let shared = root.join("shared/lib");
        let loader = glibc.join("ld-linux-x86-64.so.2");
        put(&loader, &loader_searching(&[&glibc]));
        // `liba` names no search list of its own and needs `libb`, which only `shared` holds.
        put(&shared.join("liba.so"), &library(&[(DT_NEEDED, "libb.so")]));
        put(&shared.join("libb.so"), &library(&[]));
        for (tag, inherited) in [(DT_RPATH, true), (DT_RUNPATH, false)] {
            let program = root.join(format!("bin/{tag}"));
            put(
                &program,
                &object(
                    ET_EXEC,
                    X86_64,
                    Some(&text(&loader)),
                    &[(DT_NEEDED, "liba.so"), (tag, &text(&shared))],
                ),
            );
            let loaded = loaded_by(&program).expect("a readable program");
            let mut expected = vec![loader.clone(), shared.join("liba.so")];
            if inherited {
                expected.push(shared.join("libb.so"));
            }
            assert_eq!(loaded, expected, "tag {tag}");
        }
    }

    #[test]
    fn a_script_a_foreign_loader_and_too_many_objects_derive_nothing() {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = fs::canonicalize(scratch.path()).expect("canonical");
        // A script is not an ELF: nothing is derived for it.
        let script = root.join("script");
        put(&script, b"#!/bin/sh\nexit 0\n");
        assert!(loaded_by(&script).expect_err("a script").contains("not an ELF"));
        // A statically linked program needs nothing.
        let fixed = root.join("static");
        put(&fixed, &object(ET_EXEC, X86_64, None, &[]));
        assert_eq!(loaded_by(&fixed), Ok(Vec::new()));
        // A loader of another machine is no loader for this program.
        let foreign = root.join("arm/ld-linux-aarch64.so.1");
        put(&foreign, &object(ET_DYN, AARCH64, None, &[]));
        let program = root.join("bin/foreign");
        put(&program, &object(ET_EXEC, X86_64, Some(&text(&foreign)), &[]));
        assert!(
            loaded_by(&program)
                .expect_err("a foreign loader")
                .contains("not a loader")
        );
        // Past the bound the answer is an error, not a cut list.
        let lib = root.join("many");
        let loader = lib.join("ld.so");
        put(&loader, &library(&[]));
        let names: Vec<String> = (0..MAX_OBJECTS).map(|i| format!("lib{i}.so")).collect();
        for name in &names {
            put(&lib.join(name), &library(&[]));
        }
        let mut entries: Vec<(i64, &str)> =
            names.iter().map(|name| (DT_NEEDED, name.as_str())).collect();
        let runpath = text(&lib);
        entries.push((DT_RUNPATH, &runpath));
        let program = root.join("bin/many");
        put(&program, &object(ET_EXEC, X86_64, Some(&text(&loader)), &entries));
        assert!(
            loaded_by(&program)
                .expect_err("too many")
                .contains(&format!("more than {MAX_OBJECTS} objects"))
        );
        // A FIFO named as a library is not opened for reading at all: it is not a file.
        let pipe = lib.join("libpipe.so");
        let name = std::ffi::CString::new(text(&pipe)).expect("a path");
        // SAFETY: `mkfifo` reads one NUL-terminated path that lives for the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert!(read(&pipe).expect_err("a FIFO").contains("not a regular file"));
    }
}
