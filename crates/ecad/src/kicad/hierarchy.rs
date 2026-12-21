//! Native reusable sheets. A preview is sealed to the complete original sheet set.
//! No per-page operation can be removed from the batch or replayed on another design.
mod ports;

use super::{
    Identities,
    circuit::ProjectSheet,
    edit::{Change, Edit, Target},
    nm_to_mm,
    sexpr::{Atom, Node, Rewrite, Source},
    sheet::{self, LabelKind, PinId, SheetFile, SubSheet, SymbolInstance},
};
use crate::{Point, Result};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

type Files = BTreeMap<String, Vec<u8>>;
/// Placement on the root sheet. Coordinates are in sheet nm.
pub struct Mount {
    /// Relative child file.
    pub file: String,
    /// Unique name of the occurrence.
    pub name: String,
    /// Top left of the sheet symbol.
    pub at: Point,
    /// Name → REF.PIN inside a new child. A placement may connect to REF.PIN or instance.port on the parent.
    pub ports: BTreeMap<String, String>,
}
/// Intent from the Sheet tools, before any file is touched.
pub enum Action {
    /// Move root references and their internal wiring.
    Extract(Mount, BTreeSet<String>, BTreeMap<String, String>),
    /// Another instance, with a fresh reference prefix.
    Place(Mount, String),
    /// Copy a single placement to a new file.
    Fork(String, String),
    /// Change a single parent placement name, preserving its UUID and paths.
    Rename(String, String),
    /// Rename the port of an independent leaf on both sides of its sheet boundary.
    Port { instance: String, from: String, to: String },
    /// Set the value of one symbol in every instance of its source sheet.
    Value(String, String),
}
/// The checks and all the changes of one reviewed operation.
#[derive(Clone, Debug)]
pub struct Preview {
    /// Complete impact, including every affected occurrence.
    pub impact: String,
    /// Apply together via the KiCad editor.
    pub changes: Vec<Edit>,
    /// Changes of pathname caused by moving a root component into a new sheet.
    pub moved: BTreeMap<PinId, PinId>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Batch {
    before: Files,
    after: Files,
}
/// A sheet change issued only by [preview].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    name: String,
    batch: Arc<Batch>,
}
impl Page {
    pub(super) fn apply(&self, name: &str, original: Option<&Source>) -> Result<Source> {
        if name != self.name
            || self.batch.before.get(name).map(Vec::as_slice) != original.map(Source::bytes)
        {
            return Err(format!("Preview {name} again. The sheet changed."));
        }
        if let Some(source) = original {
            writable(&SheetFile::parse(name, source.bytes())?)?;
        }
        let candidate = SheetFile::parse(name, self.bytes())?;
        writable(&candidate)?;
        Ok(candidate.source().clone())
    }
    pub(super) fn bytes(&self) -> &[u8] {
        &self.batch.after[&self.name]
    }
    pub(super) fn complete(
        &self,
        files: &BTreeMap<String, Source>,
        changes: &[Edit],
    ) -> Result<()> {
        let b = &self.batch;
        if changes.len() != b.after.len()
            || changes
                .iter()
                .any(|c| !matches!(&c.change,Change::Hierarchy(p) if p.batch==*b && p.name==c.file))
            || b.after
                .keys()
                .any(|f| !changes.iter().any(|e| &e.file == f))
            || files.values().filter(|s| s.kind() == "kicad_sch").count() != b.before.len()
            || b.before
                .iter()
                .any(|(n, v)| files.get(n).map(Source::bytes) != Some(v.as_slice()))
        {
            return Err("Preview the complete sheet change again. A drawing, placement or annotation changed.".into());
        }
        Ok(())
    }
}
fn writable(sheet: &SheetFile) -> Result<()> {
    if !sheet.writable() {
        return Err(format!(
            "{} is read only at its current version",
            sheet.source().file()
        ));
    }
    Ok(())
}
fn valid(text: &str) -> Result<()> {
    if text.is_empty()
        || text.len() > 120
        || !text
            .chars()
            .all(|c| c.is_alphanumeric() || "_-+.".contains(c))
        || text.contains("..")
    {
        return Err(format!(
            "Give {text:?} a short name using letters, numbers, dots, +, - or _"
        ));
    }
    Ok(())
}
fn new_file(name: &str, files: &Files) -> Result<()> {
    valid(
        name.strip_suffix(".kicad_sch")
            .ok_or("Use a .kicad_sch filename")?,
    )?;
    if files.keys().any(|k| name.eq_ignore_ascii_case(k)) {
        return Err(format!("{name} already exists"));
    }
    Ok(())
}
fn word(v: &str) -> Node {
    Node::Atom(Atom::string(v))
}
fn token(v: &str) -> Node {
    Node::Atom(Atom::symbol(v))
}
fn num(v: impl ToString) -> Node {
    Node::Atom(Atom::number(v.to_string()))
}
fn pair(k: &str, s: &str) -> Node {
    Node::list(k, vec![word(s)])
}
fn pos([x, y]: Point, r: i32) -> Node {
    Node::list("at", vec![num(nm_to_mm(x)), num(nm_to_mm(y)), num(r)])
}
fn font() -> Node {
    Node::list(
        "effects",
        vec![Node::list(
            "font",
            vec![Node::list("size", vec![num("1.27"), num("1.27")])],
        )],
    )
}
fn take(s: &SheetFile, index: usize) -> Result<Node> {
    s.source()
        .node(index)
        .cloned()
        .ok_or_else(|| format!("Lost node {index} in {}", s.source().file()))
}
fn append(node: Node) -> Rewrite {
    Rewrite::Append { parent: 0, node }
}
fn stage(s: &SheetFile, ops: Vec<Rewrite>, file: &str, after: &mut Files) -> Result<()> {
    writable(s)?;
    let mut source = s.source().clone();
    source.rewrite(&ops)?;
    after.insert(file.into(), source.bytes().to_vec());
    Ok(())
}
fn set_property(s: &SheetFile, index: usize, key: &str, value: &str) -> Result<Rewrite> {
    let mut found = None;
    for node in s.source().children_named(index, "property") {
        let mut with = take(s, node)?;
        if with.text(1) != Some(key) {
            continue;
        }
        if found.is_some() {
            return Err(format!("Duplicate {key} property"));
        }
        if let Node::List(parts) = &mut with {
            *parts.get_mut(2).ok_or("Incomplete property")? = word(value);
        }
        found = Some(Rewrite::Replace { node, with });
    }
    found.ok_or_else(|| format!("Missing {key} property"))
}
fn project(root: &SheetFile) -> &str {
    root.source().file().trim_end_matches(".kicad_sch")
}
fn annotation(path: &str, reference: &str, unit: u32) -> Node {
    Node::list(
        "path",
        vec![
            word(path),
            pair("reference", reference),
            Node::list("unit", vec![num(unit)]),
        ],
    )
}
fn install_path(s: &SheetFile, symbol: &SymbolInstance, project: &str, path: Node) -> Rewrite {
    if let Some(block) = s.source().child_named(symbol.node, "instances") {
        if let Some(parent) = s
            .source()
            .children_named(block, "project")
            .into_iter()
            .find(|&i| s.source().node(i).and_then(|n| n.text(1)) == Some(project))
        {
            Rewrite::Append { parent, node: path }
        } else {
            Rewrite::Append {
                parent: block,
                node: Node::list("project", vec![word(project), path]),
            }
        }
    } else {
        Rewrite::Append {
            parent: symbol.node,
            node: Node::list(
                "instances",
                vec![Node::list("project", vec![word(project), path])],
            ),
        }
    }
}
fn selected<'a>(s: &'a SheetFile, name: &str) -> Result<&'a SubSheet> {
    let mut candidates = s
        .sheets()
        .iter()
        .filter(|p| p.name == name || p.uuid == name.trim_start_matches('/'));
    match (candidates.next(), candidates.next()) {
        (Some(found), None) => Ok(found),
        (None, _) => Err(format!("No placement named {name}")),
        _ => Err(format!(
            "{name} names several placements. Give the instance path."
        )),
    }
}
fn leaf<'a>(p: &'a ProjectSheet, ch: &SubSheet) -> Result<&'a SheetFile> {
    let s = p
        .at(&format!("/{}", ch.uuid))
        .ok_or("Missing child sheet")?;
    writable(s)?;
    if !s.sheets().is_empty() {
        return Err(
            "Place or fork a leaf sheet. Its children need their own path annotations.".into(),
        );
    }
    Ok(s)
}
fn reference(p: &ProjectSheet, path: &str, sym: &SymbolInstance) -> String {
    p.reference(&PinId {
        path: path.into(),
        symbol: sym.uuid.clone(),
        number: String::new(),
    })
    .unwrap_or_else(|| sym.reference.clone())
}
fn root_terminal(p: &ProjectSheet, label: &str) -> Result<(PinId, Point)> {
    if let Some(port) = ports::parent(p, label)? {
        return Ok(port);
    }
    let pin = p.terminal(label)?;
    if pin.path != "/" || p.graph().open.contains(pin) {
        return Err(format!(
            "{label} must be a root pin without a no-connect marker"
        ));
    }
    let root = p.at("/").ok_or("Missing root sheet")?;
    let sym = root.symbol_by_uuid(&pin.symbol).ok_or("Unknown symbol")?;
    let (_, at, _) = root
        .pin_anchors(sym)?
        .into_iter()
        .find(|(n, _, _)| n == &pin.number)
        .ok_or("Missing pin")?;
    Ok((pin.clone(), at))
}
fn sheet_symbol(
    root: &SheetFile,
    m: &Mount,
    id: &str,
    ports: BTreeMap<String, Vec<Point>>,
    ids: &mut Identities,
) -> Result<Vec<Rewrite>> {
    valid(&m.name)?;
    if root.sheets().iter().any(|s| s.name == m.name) {
        return Err(format!(
            "Choose a new placement name. {} is already placed.",
            m.name
        ));
    }
    if ports.is_empty()
        || ports.len() > 128
        || m.at.iter().any(|x| x.unsigned_abs() > 1_000_000_000)
    {
        return Err("Use 1 to 128 ports and sheet coordinates inside ±1000 mm".into());
    }
    let [x, y] = m.at;
    let h = 2_540_000 * (ports.len() as i64 + 1);
    let mut fields = vec![
        pos(m.at, 0),
        Node::list("size", vec![num("30.48"), num(nm_to_mm(h))]),
        Node::list(
            "stroke",
            vec![
                Node::list("width", vec![num(0)]),
                Node::list("type", vec![token("default")]),
            ],
        ),
        Node::list(
            "fill",
            vec![Node::list("color", vec![num(0), num(0), num(0), num(0)])],
        ),
        pair("uuid", id),
    ];
    for (key, value, dy) in [
        ("Sheetname", &m.name, -1_270_000),
        ("Sheetfile", &m.file, h + 1_270_000),
    ] {
        fields.push(Node::list(
            "property",
            vec![word(key), word(value), pos([x, y + dy], 0), font()],
        ));
    }
    let mut edits = vec![];
    for (i, (name, links)) in ports.into_iter().enumerate() {
        valid(&name)?;
        let at = [x, y + 2_540_000 * (i as i64 + 1)];
        if root
            .wires()
            .iter()
            .any(|w| !w.bus && sheet::on_segment(w.a, w.b, at))
            || root.labels().iter().any(|l| l.at == at)
            || root
                .sheets()
                .iter()
                .flat_map(|s| &s.ports)
                .any(|pin| pin.at == at)
            || root.no_connects().iter().any(|n| n.at == at)
        {
            return Err(format!(
                "Port {name} would touch an existing connection. Move the sheet symbol."
            ));
        }
        for sym in root.symbols() {
            if root.pin_anchors(sym)?.iter().any(|(_, a, _)| *a == at) {
                return Err(format!(
                    "Port {name} would touch {}. Move the sheet symbol.",
                    sym.reference
                ));
            }
        }
        fields.push(Node::list(
            "pin",
            vec![
                word(&name),
                token("passive"),
                pos(at, 180),
                font(),
                pair("uuid", &ids.next()),
            ],
        ));
        if !links.is_empty() {
            let link = format!("{}_{}", m.name, name);
            if root.labels().iter().any(|l| l.text == link) {
                return Err(format!("The label {link} already exists"));
            }
            for p in links.into_iter().chain([at]).collect::<BTreeSet<_>>() {
                edits.push(append(sheet::label_node(
                    LabelKind::Local,
                    &link,
                    p,
                    0,
                    &ids.next(),
                )));
            }
        }
    }
    fields.push(Node::list(
        "instances",
        vec![Node::list(
            "project",
            vec![
                word(project(root)),
                Node::list(
                    "path",
                    vec![
                        word(&format!("/{}", root.uuid())),
                        pair("page", &(root.sheets().len() + 2).to_string()),
                    ],
                ),
            ],
        )],
    ));
    edits.push(append(Node::list("sheet", fields)));
    Ok(edits)
}

fn extract(
    p: &ProjectSheet,
    root: &SheetFile,
    m: &Mount,
    selection: BTreeSet<String>,
    locals: BTreeMap<String, String>,
    after: &mut Files,
    ids: &mut Identities,
) -> Result<String> {
    let picked = root
        .symbols()
        .iter()
        .filter(|s| selection.contains(&reference(p, "/", s)))
        .collect::<Vec<_>>();
    if picked.is_empty()
        || picked
            .iter()
            .map(|s| reference(p, "/", s))
            .collect::<BTreeSet<_>>()
            != selection
    {
        return Err("Select existing root references separated by commas".into());
    }
    let chosen = picked
        .iter()
        .map(|s| s.uuid.clone())
        .collect::<BTreeSet<_>>();
    let selected = |pin: &PinId| pin.path == "/" && chosen.contains(&pin.symbol);
    let id = ids.next();
    let path = format!("/{}/{id}", root.uuid());
    let (_, child) = sheet::blank_seeded(m.file.trim_end_matches(".kicad_sch"), ids);
    let mut add = vec![];
    let mut remove = vec![];
    let parent = child
        .source()
        .child_named(0, "lib_symbols")
        .ok_or("Missing library")?;
    let mut definitions = picked
        .iter()
        .map(|s| s.lib_id.clone())
        .collect::<BTreeSet<_>>();
    let mut copied = BTreeSet::new();
    while let Some(lib) = definitions.pop_first() {
        if !copied.insert(lib.clone()) {
            continue;
        }
        let def = root
            .lib_symbols()
            .iter()
            .find(|d| d.name == lib)
            .ok_or_else(|| format!("No definition of {lib}"))?;
        if let Some(base) = &def.extends {
            definitions.insert(base.clone());
        }
        add.push(Rewrite::Append {
            parent,
            node: take(root, def.node)?,
        });
    }
    // A label at either end of each parent connection leaves the original
    // external wiring intact even when several selected pins joined it.
    let sites = root.site_pins()?;
    let inside = |at: Point| {
        sites
            .get(&at)
            .is_some_and(|g| !g.is_empty() && g.iter().all(selected))
    };
    let mut boundary = BTreeMap::new();
    let mut links = BTreeMap::new();
    let mut local_groups = BTreeMap::new();
    for (kind, list) in [
        (LabelKind::Hierarchical, &m.ports),
        (LabelKind::Local, &locals),
    ] {
        for (name, label) in list {
            valid(name)?;
            let (pin, at) = root_terminal(p, label)?;
            if !selected(&pin) {
                return Err(format!("Select {label} before naming its connection"));
            }
            let group = sites.get(&at).ok_or("No pin site")?;
            if kind == LabelKind::Local {
                if !inside(at)
                    || group.iter().any(|pin| boundary.contains_key(pin))
                    || m.ports.contains_key(name)
                {
                    return Err(format!(
                        "{name} on {label} crosses the selection. Give it a port."
                    ));
                }
                for pin in group.iter() {
                    if local_groups.insert(pin.clone(), name).is_some() {
                        return Err(format!("Give the group at {label} just one local name"));
                    }
                }
                add.push(append(sheet::label_node(kind, name, at, 0, &ids.next())));
            } else {
                links.insert(name.clone(), vec![]);
                for pin in group.iter().filter(|pin| selected(pin)) {
                    if boundary.insert(pin.clone(), name).is_some() {
                        return Err(format!("Two ports would name the same group at {label}"));
                    }
                }
            }
        }
    }
    let mut labelled = BTreeSet::new();
    for sym in picked {
        for (number, at, _) in root.pin_anchors(sym)? {
            let pin = PinId::root(&sym.uuid, &number);
            if let Some(&name) = boundary.get(&pin) {
                if labelled.insert((at, name)) {
                    add.push(append(sheet::label_node(
                        LabelKind::Hierarchical,
                        name,
                        at,
                        0,
                        &ids.next(),
                    )));
                    if !inside(at) {
                        links.get_mut(name).ok_or("Port vanished")?.push(at);
                    }
                }
            } else if !inside(at) {
                return Err(format!(
                    "{} leaves the selection. Give it a named port.",
                    p.label(&pin).unwrap_or(pin.number)
                ));
            }
        }
        let mut symbol = take(root, sym.node)?;
        if sym
            .instances
            .iter()
            .any(|i| i.path != "/" && i.path != format!("/{}", root.uuid()))
        {
            return Err(format!(
                "{} is also annotated outside the root. Resolve that occurrence before extraction.",
                sym.reference
            ));
        }
        if let Node::List(parts) = &mut symbol {
            parts.retain(|n| n.head() != Some("instances"));
            let reference = reference(p, "/", sym);
            parts.push(Node::list(
                "instances",
                vec![Node::list(
                    "project",
                    vec![word(project(root)), annotation(&path, &reference, sym.unit)],
                )],
            ));
        }
        add.push(append(symbol));
        remove.push(Rewrite::Delete { node: sym.node });
    }
    let mut transfer = |node, at| -> Result<()> {
        if inside(at) {
            add.push(append(take(root, node)?));
            remove.push(Rewrite::Delete { node });
        }
        Ok(())
    };
    for wire in root.wires().iter().filter(|w| !w.bus) {
        transfer(wire.node, wire.a)?;
    }
    for j in root.junctions() {
        transfer(j.node, j.at)?;
    }
    for nc in root.no_connects() {
        transfer(nc.node, nc.at)?;
    }
    for label in root.labels().iter().filter(|l| inside(l.at)) {
        let rename = sites[&label.at]
            .iter()
            .find_map(|pin| local_groups.get(pin));
        if let Some(local) = rename {
            // All anchors previously joined by these labels stay joined,
            // including disconnected stubs of a global label made local.
            add.push(append(sheet::label_node(
                LabelKind::Local,
                local,
                label.at,
                label.rotation_mdeg,
                &label.uuid,
            )));
        } else {
            if label.kind == LabelKind::Hierarchical {
                return Err(format!("{} already exits this sheet", label.text));
            }
            add.push(append(take(root, label.node)?));
        }
        remove.push(Rewrite::Delete { node: label.node });
    }
    remove.extend(sheet_symbol(root, m, &id, links, ids)?);
    stage(root, remove, p.root(), after)?;
    stage(&child, add, &m.file, after)?;
    Ok(format!(
        "Move {} into {} · {} /{id} · ports {} · local names {}",
        selection.into_iter().collect::<Vec<_>>().join(", "),
        m.file,
        m.name,
        m.ports.keys().cloned().collect::<Vec<_>>().join(", "),
        locals.keys().cloned().collect::<Vec<_>>().join(", ")
    ))
}

fn place(
    p: &ProjectSheet,
    root: &SheetFile,
    m: &Mount,
    prefix: &str,
    after: &mut Files,
    ids: &mut Identities,
) -> Result<String> {
    valid(prefix)?;
    let template = root
        .sheets()
        .iter()
        .find(|s| s.file == m.file)
        .ok_or("Choose a child sheet already placed on the root")?;
    let s = leaf(p, template)?;
    let mut ports = s
        .labels()
        .iter()
        .filter(|l| l.kind == LabelKind::Hierarchical)
        .map(|l| (l.text.clone(), vec![]))
        .collect::<BTreeMap<_, _>>();
    for (name, label) in &m.ports {
        let (_, at) = root_terminal(p, label)?;
        ports
            .get_mut(name)
            .ok_or_else(|| format!("No port {name} on {}", m.file))?
            .push(at);
    }
    let id = ids.next();
    let path = format!("/{}/{id}", root.uuid());
    let mut annotate = vec![];
    let mut refs = BTreeSet::new();
    for sym in s.symbols() {
        let r = format!("{prefix}{}", sym.reference);
        valid(&r)?;
        refs.insert(r.clone());
        annotate.push(install_path(
            s,
            sym,
            project(root),
            annotation(&path, &r, sym.unit),
        ));
    }
    stage(s, annotate, &m.file, after)?;
    stage(
        root,
        sheet_symbol(root, m, &id, ports, ids)?,
        p.root(),
        after,
    )?;
    Ok(format!(
        "Place {} as {} /{id} · {} · parent links {:?} · local nets use the new path",
        m.file,
        m.name,
        refs.into_iter().collect::<Vec<_>>().join(", "),
        m.ports
    ))
}
fn fork(
    p: &ProjectSheet,
    root: &SheetFile,
    name: &str,
    file: &str,
    after: &mut Files,
    ids: &mut Identities,
) -> Result<String> {
    let ch = selected(root, name)?;
    let s = leaf(p, ch)?;
    let path = format!("/{}/{}", root.uuid(), ch.uuid);
    let mut duplicate = vec![Rewrite::Replace {
        node: s
            .source()
            .child_named(0, "uuid")
            .ok_or("Sheet without a UUID")?,
        with: pair("uuid", &ids.next()),
    }];
    let mut keep = vec![];
    for sym in s.symbols() {
        let mut annotated = false;
        if let Some(index) = s.source().child_named(sym.node, "instances") {
            for proj in s.source().children_named(index, "project") {
                for node in s.source().children_named(proj, "path") {
                    if s.source().node(node).and_then(|n| n.text(1)) == Some(path.as_str()) {
                        keep.push(Rewrite::Delete { node });
                        annotated = true;
                    } else {
                        duplicate.push(Rewrite::Delete { node });
                    }
                }
            }
        }
        let reference = reference(p, &format!("/{}", ch.uuid), sym);
        if !annotated {
            duplicate.push(install_path(
                s,
                sym,
                project(root),
                annotation(&path, &reference, sym.unit),
            ));
        }
        if reference != sym.reference {
            duplicate.push(set_property(s, sym.node, "Reference", &reference)?);
        }
    }
    stage(s, duplicate, file, after)?;
    if !keep.is_empty() {
        stage(s, keep, &ch.file, after)?;
    }
    stage(
        root,
        vec![set_property(root, ch.node, "Sheetfile", file)?],
        p.root(),
        after,
    )?;
    Ok(format!(
        "Fork only {} /{} · {} → {file} · keep pin identities and board paths",
        ch.name, ch.uuid, ch.file
    ))
}
fn occurrences<'a>(p: &'a ProjectSheet) -> Result<Vec<(String, String, &'a SheetFile)>> {
    let mut stack = vec![("/".to_owned(), "Root".to_owned())];
    let mut all = vec![];
    while let Some((path, name)) = stack.pop() {
        let sheet = p.at(&path).ok_or_else(|| format!("Unknown path {path}"))?;
        for ch in sheet.sheets().iter().rev() {
            stack.push((
                format!("{}/{}", path.trim_end_matches('/'), ch.uuid),
                format!("{name}/{}", ch.name),
            ));
        }
        all.push((path, name, sheet));
    }
    Ok(all)
}
/// Display all sheet occurrences, including port names and instance-specific references.
pub fn inventory(p: &ProjectSheet) -> Result<String> {
    let mut lines = vec![];
    for (path, name, s) in occurrences(p)?.into_iter().skip(1) {
        let refs = s
            .symbols()
            .iter()
            .map(|sym| format!("{} {}", reference(p, &path, sym), sym.value))
            .collect::<Vec<_>>();
        let ports = s
            .labels()
            .iter()
            .filter(|l| l.kind == LabelKind::Hierarchical)
            .map(|l| l.text.clone())
            .collect::<BTreeSet<_>>();
        lines.push(format!(
            "{name} · {} · {path} · {} · ports {}",
            s.source().file(),
            refs.join(", "),
            ports.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    Ok(if lines.is_empty() {
        "No reusable sheets placed.".into()
    } else {
        lines.join("\n")
    })
}
fn value(p: &ProjectSheet, r: &str, new: &str, after: &mut Files) -> Result<String> {
    if new.trim().is_empty() || new.len() > 512 || new.chars().any(char::is_control) {
        return Err("Give the new symbol value".into());
    }
    let parts = p.parts()?;
    let mut candidates = parts.iter().filter(|part| part.reference == r);
    let part = candidates
        .next()
        .ok_or_else(|| format!("No occurrence {r}"))?;
    if candidates.next().is_some() {
        return Err(format!("Annotate {r} separately first"));
    }
    let pin = part.pins.values().next().ok_or("Part has no pin")?;
    let s = p.at(&pin.path).ok_or("No sheet")?;
    let mut updates = vec![];
    let mut report = vec![];
    // Units of one symbol share an occurrence. Update every unit, but
    // count the annotated part once per path, just as projection does.
    let mut affected = BTreeSet::new();
    let instances = occurrences(p)?;
    for sym in s
        .symbols()
        .iter()
        .filter(|sym| reference(p, &pin.path, sym) == r)
    {
        for (path, name, other) in &instances {
            if other.source().file() == s.source().file() {
                let part = reference(p, path, sym);
                if affected.insert((path, part.clone())) {
                    report.push(format!("{name} {path} · {part} · {} → {new}", sym.value));
                }
            }
        }
        updates.push(set_property(s, sym.node, "Value", new)?);
    }
    stage(s, updates, s.source().file(), after)?;
    Ok(format!(
        "{} · {} affected {}\n{}",
        s.source().file(),
        report.len(),
        if report.len() == 1 { "occurrence" } else { "occurrences" },
        report.join("\n")
    ))
}

/// Trace both component pins and intervening sheet ports through native file paths.
pub fn trace(p: &ProjectSheet, label: &str) -> Result<String> {
    let target = p.terminal(label)?;
    let graph = p.graph();
    let Some(index) = graph.group_of(target) else {
        return Ok(format!(
            "{label} · {} · {}",
            target.path,
            if graph.open.contains(target) {
                "intentionally open"
            } else {
                "dangling"
            }
        ));
    };
    let paths = occurrences(p)?
        .into_iter()
        .map(|(path, name, s)| (path, (name, s)))
        .collect::<BTreeMap<_, _>>();
    let mut lines = vec![format!(
        "{} · {}",
        label,
        graph
            .net_names
            .get(&index)
            .map(|n| n.iter().cloned().collect::<Vec<_>>().join(" / "))
            .unwrap_or_else(|| "unnamed net".into())
    )];
    for pin in &graph.groups[index] {
        let (name, file) = paths.get(&pin.path).ok_or("Lost occurrence")?;
        if let Some(text) = p.label(pin) {
            lines.push(format!(
                "{name} · {} · {}/{} · {text}",
                file.source().file(),
                pin.path.trim_end_matches('/'),
                pin.symbol
            ));
        } else if let Some(s) = file.sheets().iter().find(|s| s.uuid == pin.symbol) {
            lines.push(format!(
                "{name} → {} · port {} · {} · {}/{}",
                s.name,
                pin.number,
                s.file,
                pin.path.trim_end_matches('/'),
                s.uuid
            ));
        }
    }
    Ok(lines.join("\n"))
}

// Compare real terminals, with a separate check for no-connect markers.
// A placement can add new pins to a group but cannot short old groups.
fn partition(
    p: &ProjectSheet,
    restrict: Option<&BTreeSet<String>>,
) -> Result<(BTreeSet<BTreeSet<String>>, BTreeSet<String>)> {
    let mut all = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut open = BTreeSet::new();
    let g = p.graph();
    for group in g
        .groups
        .iter()
        .map(|g| g.iter().collect::<Vec<_>>())
        .chain(g.open.iter().chain(&g.dangling).map(|p| vec![p]))
    {
        let mut set = BTreeSet::new();
        for pin in group {
            if let Some(label) = p.label(pin) {
                if !names.insert(label.clone()) {
                    return Err(format!(
                        "Duplicate {label}. Give each occurrence a separate annotation."
                    ));
                }
                if restrict.is_some_and(|r| !r.contains(&label)) {
                    continue;
                }
                if g.open.contains(pin) {
                    open.insert(label.clone());
                }
                set.insert(label);
            }
        }
        if !set.is_empty() {
            all.insert(set);
        }
    }
    Ok((all, open))
}
/// Stage, re-read and compare before offering the user an atomic edit.
pub fn preview(files: &Files, action: Action, ids: &mut Identities) -> Result<Preview> {
    let p = ProjectSheet::read(files)?;
    let root = p.at("/").ok_or("Missing root")?;
    let mut after = BTreeMap::new();
    let mut expected_links = None;
    let impact = match action {
        Action::Extract(m, selection, locals) => {
            new_file(&m.file, files)?;
            extract(&p, root, &m, selection, locals, &mut after, ids)?
        }
        Action::Place(m, prefix) => {
            let change = place(&p, root, &m, &prefix, &mut after, ids)?;
            expected_links = Some((m.name, m.ports));
            change
        }
        Action::Rename(name, to) => ports::rename(&p, root, &name, &to, &mut after)?,
        Action::Port { instance, from, to } => {
            ports::change(&p, root, &instance, &from, &to, &mut after)?
        }
        Action::Value(r, v) => value(&p, &r, &v, &mut after)?,
        Action::Fork(name, file) => {
            new_file(&file, files)?;
            fork(&p, root, &name, &file, &mut after, ids)?
        }
    };
    let before = files
        .iter()
        .filter(|(name, _)| name.ends_with(".kicad_sch"))
        .map(|(n, v)| (n.clone(), v.clone()))
        .collect::<Files>();
    let mut combined = before.clone();
    combined.extend(after.clone());
    for name in files.keys().filter(|n| n.ends_with(".kicad_pro")) {
        combined.insert(name.clone(), vec![]);
    }
    let reopened = ProjectSheet::read(&combined)?;
    let original = partition(&p, None)?;
    let names = original
        .0
        .iter()
        .flatten()
        .cloned()
        .collect::<BTreeSet<_>>();
    if partition(&reopened, Some(&names))? != original {
        return Err("The proposed change shorts, disconnects or loses an existing pin. Review port names, global labels and sheet placement.".into());
    }
    let mut moved = BTreeMap::new();
    for name in names {
        let old = p.terminal(&name)?;
        let new = reopened.terminal(&name)?;
        if old.symbol != new.symbol
            || old.number != new.number
            || (old.path != "/" && old.path != new.path)
        {
            return Err(format!("Pin identity changed unexpectedly at {name}"));
        }
        if old.path != new.path {
            moved.insert(old.clone(), new.clone());
        }
    }
    if let Some((name, links)) = expected_links {
        let ch = selected(reopened.at("/").ok_or("Missing parent")?, &name)?;
        for (port, label) in links {
            let g = reopened.graph();
            let id = PinId::root(&ch.uuid, &port);
            if g.group_of(&id).is_none()
                || g.group_of(&id) != g.group_of(&root_terminal(&reopened, &label)?.0)
            {
                return Err(format!("Could not connect {name}.{port} to {label}"));
            }
        }
    }
    let batch = Arc::new(Batch { before, after });
    let changes = batch
        .after
        .keys()
        .map(|file| Edit {
            file: file.clone(),
            target: Target::Root,
            change: Change::Hierarchy(Page {
                name: file.clone(),
                batch: batch.clone(),
            }),
        })
        .collect();
    Ok(Preview { impact, changes, moved })
}
