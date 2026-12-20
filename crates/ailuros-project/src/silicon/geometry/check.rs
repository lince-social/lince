//! Geometric and terminal checks on a small editable master. Only actual
//! overlaps connect a cut to its landing layers. Missing enclosure is
//! reported even when the remaining metal still conducts.
use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Grid,
    Boundary,
    Layer,
    Width,
    Spacing,
    Enclosure,
    Open,
    Short,
    Terminal,
    Floating,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub kind: Kind,
    pub object: String,
    pub related: Option<String>,
    pub at: XY,
    pub detail: String,
}
#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Audit {
    /// Every shape id maps to the first shape in its connected component.
    pub component: BTreeMap<String, String>,
    /// Physical terminal -> component, before the comparison with intent.
    pub bindings: BTreeMap<String, String>,
    pub findings: Vec<Finding>,
    pub omitted: usize,
}
impl Audit {
    fn issue(
        &mut self,
        kind: Kind,
        id: &str,
        related: Option<&str>,
        at: XY,
        detail: impl Into<String>,
    ) {
        if self.findings.len() >= 256 {
            self.omitted += 1;
            return;
        }
        self.findings.push(Finding {
            kind,
            object: id.into(),
            related: related.map(str::to_owned),
            at,
            detail: detail.into(),
        })
    }
    pub fn describe(&self) -> String {
        let mut rows = vec![format!(
            "{} terminals · {} connected groups · {} findings",
            self.bindings.len(),
            self.component.values().collect::<BTreeSet<_>>().len(),
            self.findings.len() + self.omitted
        )];
        for f in self.findings.iter().take(32) {
            rows.push(format!(
                "{:?} · {}{} at {}, {} nm · {}",
                f.kind,
                f.object,
                f.related
                    .as_ref()
                    .map_or_else(String::new, |r| format!(" and {r}")),
                f.at[0],
                f.at[1],
                f.detail
            ))
        }
        rows.join("\n")
    }
    pub fn highlight(
        &self,
        d: &Drawing,
        tech: &Technology,
        query: &str,
    ) -> Result<BTreeSet<String>, String> {
        let mut groups = BTreeSet::new();
        if let Some(id) = self.component.get(query) {
            groups.insert(id.clone());
        }
        let terminals = d.circuit(tech)?.terminals(&tech.kit);
        for (term, node) in &terminals {
            if (term == query
                || node == query
                || term.split_once('.').is_some_and(|(m, _)| m == query))
                && let Some(connected) = self.bindings.get(term)
            {
                groups.insert(connected.clone());
            }
        }
        if let Some((x, y)) = query.split_once(',') {
            let xy = [
                x.trim().parse().map_err(|_| "Enter x,y in nm.")?,
                y.trim().parse().map_err(|_| "Enter x,y in nm.")?,
            ];
            for (name, v) in &d.shapes {
                if v.rect.contains(xy) {
                    groups.insert(self.component[name].clone());
                }
            }
        }
        if query == "all" || query.is_empty() {
            return Ok(d.shapes.keys().cloned().collect());
        }
        let out = self
            .component
            .iter()
            .filter(|(_, net)| groups.contains(*net))
            .map(|(id, _)| id.clone())
            .collect::<BTreeSet<_>>();
        if out.is_empty() {
            return Err(format!(
                "No conductor at {query}. Choose a local net, transistor, tap, shape or x,y."
            ));
        }
        Ok(out)
    }
}
pub(crate) struct Islands(Vec<usize>);
impl Islands {
    pub fn new(n: usize) -> Self {
        Self((0..n).collect())
    }
    pub fn root(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            let next = self.0[i];
            self.0[i] = self.0[next];
            i = next;
        }
        i
    }
    pub fn join(&mut self, a: usize, b: usize) {
        let a = self.root(a);
        let b = self.root(b);
        self.0[a.max(b)] = a.min(b);
    }
}
pub fn inspect(d: &Drawing, t: &Technology) -> Result<Audit, String> {
    d.bounded()?;
    t.stack.validate(&t.kit, &t.rules)?;
    let cell = d.circuit(t)?;
    let mut out = Audit::default();
    let shapes = d.shapes.iter().collect::<Vec<_>>();
    let mut links = Islands::new(shapes.len());
    let grid = t.rules.grid_nm;
    let bounds = Rect {
        lo: [0, 0],
        hi: [cell.width_nm, cell.height_nm],
    };
    for (i, &(id, a)) in shapes.iter().enumerate() {
        let pos = a.rect.centre();
        if !bounds.encloses(&a.rect, 0) {
            out.issue(Kind::Boundary, id, None, pos, "outside the cell")
        }
        if a.rect
            .lo
            .into_iter()
            .chain(a.rect.hi)
            .any(|n| n % grid != 0)
        {
            out.issue(Kind::Grid, id, None, pos, format!("snap to {grid} nm"))
        }
        let Some(layer) = t.stack.layers.get(&a.layer) else {
            out.issue(
                Kind::Layer,
                id,
                None,
                pos,
                format!("undeclared layer {}", a.layer),
            );
            continue;
        };
        let rule = &t.rules.layers[&a.layer];
        if a.rect.span().iter().any(|w| *w < rule.width_nm) {
            out.issue(
                Kind::Width,
                id,
                None,
                pos,
                format!("{} needs {} nm", a.layer, rule.width_nm),
            )
        }
        for (j, &(other, b)) in shapes.iter().take(i).enumerate() {
            if a.layer != b.layer {
                continue;
            }
            if matches!(layer.material, Material::Conductor { .. }) && a.rect.touches(&b.rect) {
                links.join(i, j);
            } else if a.rect.gap2(b.rect) < u64::from(rule.spacing_nm).pow(2) {
                out.issue(
                    Kind::Spacing,
                    id,
                    Some(other),
                    pos,
                    format!(
                        "{} gap {:.2} nm below {} nm",
                        a.layer,
                        (a.rect.gap2(b.rect) as f64).sqrt(),
                        rule.spacing_nm
                    ),
                )
            }
        }
        if let Material::Cut { joins, .. } = &layer.material {
            for metal in joins {
                let mut lands = false;
                for (j, &(_, b)) in shapes.iter().enumerate() {
                    if metal == &b.layer && a.rect.overlaps(&b.rect) {
                        links.join(i, j);
                        lands |= b.rect.encloses(&a.rect, rule.enclosure_nm);
                    }
                }
                if !lands {
                    out.issue(
                        Kind::Enclosure,
                        id,
                        None,
                        pos,
                        format!("{metal} needs {} nm surround", rule.enclosure_nm),
                    )
                }
            }
        }
    }
    for (i, &(id, _)) in shapes.iter().enumerate() {
        out.component
            .insert(id.clone(), shapes[links.root(i)].0.clone());
    }
    let expected = cell.terminals(&t.kit);
    let mut assigned = BTreeMap::<String, String>::new();
    let mut nets = BTreeMap::<String, String>::new();
    for (pin, tap) in &d.terminals {
        let pos = tap.xy;
        if !bounds.contains(pos) || pos.iter().any(|v| v % grid != 0) {
            out.issue(
                Kind::Terminal,
                pin,
                None,
                pos,
                "terminal off grid or outside the cell",
            )
        }
        let Some(net) = expected.get(pin) else {
            out.issue(Kind::Terminal, pin, None, pos, "unknown terminal");
            continue;
        };
        let at = shapes
            .iter()
            .filter(|(_, a)| {
                tap.layer == a.layer && t.stack.conductor(&a.layer) && a.rect.contains(pos)
            })
            .map(|(id, _)| out.component[*id].clone())
            .collect::<BTreeSet<_>>();
        if at.len() != 1 {
            out.issue(
                Kind::Terminal,
                pin,
                None,
                pos,
                "select exactly one connected metal island",
            );
            continue;
        }
        let group = at.into_iter().next().ok_or("Missing contact group.")?;
        out.bindings.insert(pin.clone(), group.clone());
        if let Some(first) = assigned.get(&group) {
            if expected[first] != *net {
                out.issue(
                    Kind::Short,
                    pin,
                    Some(first),
                    pos,
                    format!("{} touches {net}", expected[first]),
                )
            }
        } else {
            assigned.insert(group.clone(), pin.clone());
        }
        if let Some(first) = nets.get(net) {
            if out.bindings[first] != group {
                out.issue(
                    Kind::Open,
                    pin,
                    Some(first),
                    pos,
                    format!("separated terminals of {net}"),
                )
            }
        } else {
            nets.insert(net.clone(), pin.clone());
        }
    }
    for pin in expected.keys().filter(|p| !d.terminals.contains_key(*p)) {
        out.issue(
            Kind::Terminal,
            pin,
            None,
            [0, 0],
            "missing terminal location",
        )
    }
    for (id, shape) in &d.shapes {
        if !assigned.contains_key(&out.component[id]) {
            out.issue(
                Kind::Floating,
                id,
                None,
                shape.rect.centre(),
                "no terminal reaches this shape",
            )
        }
    }
    Ok(out)
}
