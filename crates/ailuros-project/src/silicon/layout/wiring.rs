//! Orthogonal DEF routes in integer nanometres. A named single-cut via
//! expands to its cut and both landings. Reject unrepresented shapes and
//! routing conventions instead of leaving them out of the connectivity.
use super::*;
use crate::silicon::{
    geometry::{
        Drawing, Shape,
        check::{self, Finding, Islands, Kind},
    },
    library::Material,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Element {
    pub shape: Shape,
    /// The rectangular sheet model is local. A distributed network or
    /// equivalent circuit must be used for an end-to-end resistance.
    pub ohm: f64,
    pub ff: f64,
}
impl Element {
    pub fn read(shape: &Shape, t: &Technology) -> Result<Self, String> {
        shape.rect.check()?;
        let layer = t
            .stack
            .layers
            .get(&shape.layer)
            .ok_or_else(|| format!("Unknown layer {}.", shape.layer))?;
        let [w, h] = shape.rect.span().map(|n| f64::from(n) * 1e-3);
        let (ohm, ff) = match layer.material {
            Material::Conductor {
                sheet_ohm,
                area_ff_um2,
                edge_ff_um,
                ..
            } => (
                sheet_ohm * w.max(h) / w.min(h),
                w * h * area_ff_um2 + 2. * (w + h) * edge_ff_um,
            ),
            Material::Cut { ohm, .. } => (ohm, 0.),
        };
        Ok(Self {
            shape: shape.clone(),
            ohm,
            ff,
        })
    }
    pub fn describe(&self) -> String {
        format!(
            "{} · {:?} to {:?} nm · {:.6} Ω · {:.6} fF",
            self.shape.layer, self.shape.rect.lo, self.shape.rect.hi, self.ohm, self.ff
        )
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Piece {
    pub id: String,
    pub expected: String,
    pub owner: Option<String>,
    pub element: Element,
}
fn segment(a: XY, b: XY, width: u32, start: u32, end: u32) -> Result<Rect, String> {
    if a[0] != b[0] && a[1] != b[1] {
        return Err("Review diagonal routing separately.".into());
    }
    if width == 0 || width % 2 != 0 || width > 1_000_000 || start > 1_000_000 || end > 1_000_000 {
        return Err("Use a representable route width and extension.".into());
    }
    let mut rect = Rect {
        lo: [0; 2],
        hi: [0; 2],
    };
    for i in 0..2 {
        let (s, e) = if a[i] == b[i] {
            (width / 2, width / 2)
        } else if a[i] < b[i] {
            (start, end)
        } else {
            (end, start)
        };
        rect.lo[i] = a[i]
            .min(b[i])
            .checked_sub(s)
            .ok_or("Route extends below zero.")?;
        rect.hi[i] = a[i].max(b[i]).checked_add(e).ok_or("Route exceeds grid.")?;
    }
    rect.check()?;
    Ok(rect)
}
fn trace(data: &[String], dbu: u32, t: &Technology, supply: bool) -> Result<Vec<Shape>, String> {
    let mut route = vec![];
    let mut i = 0;
    let mut layer = "";
    let mut width = 0;
    let mut point = None::<(XY, u32)>;
    let mut used = false;
    let at = |index: usize| {
        data.get(index)
            .map(String::as_str)
            .ok_or("Truncated DEF wire.")
    };
    while i < data.len() {
        if route.len() > 65536 {
            return Err("Reduce the route size.".into());
        }
        match at(i)? {
            "+" => i += 1,
            "USE" | "SOURCE" | "SHAPE" | "WEIGHT" => {
                at(i + 1)?;
                i += 2;
            }
            "ROUTED" | "NEW" | "FIXED" | "COVER" => {
                if !layer.is_empty() && !used {
                    return Err("Empty routed path.".into());
                }
                layer = at(i + 1)?;
                if !t.stack.conductor(layer) {
                    return Err(format!("Unknown wire layer {layer}."));
                }
                i += 2;
                width = if supply {
                    let v = nm(at(i)?, dbu)?;
                    i += 1;
                    v
                } else {
                    t.stack.layers[layer].nominal_nm
                };
                point = None;
                used = false;
            }
            "(" if !layer.is_empty() => {
                let coord = |k: usize| -> Result<u32, String> {
                    let value = at(i + 1 + k)?;
                    if value == "*" {
                        point
                            .map(|(p, _)| p[k])
                            .ok_or("Missing previous point.".into())
                    } else {
                        nm(value, dbu)
                    }
                };
                let next = [coord(0)?, coord(1)?];
                i += 3;
                let extension = if at(i)? == ")" {
                    if supply { 0 } else { width / 2 }
                } else {
                    let e = nm(at(i)?, dbu)?;
                    i += 1;
                    e
                };
                if at(i)? != ")" {
                    return Err("Expected the end of a DEF wire point.".into());
                }
                i += 1;
                if let Some((prev, start)) = point {
                    let rect = segment(prev, next, width, start, extension)?;
                    route.push(Shape {
                        layer: layer.into(),
                        rect,
                    });
                    used = true;
                }
                point = Some((next, extension));
            }
            via if t.stack.vias.contains_key(via) => {
                let (xy, _) = point.ok_or("Via without a route point.")?;
                let name = &t.stack.vias[via];
                let cut = &t.stack.layers[name];
                let Material::Cut { joins, .. } = &cut.material else {
                    return Err("Expected a via cut.".into());
                };
                if !joins.iter().any(|n| n == layer) {
                    return Err(format!("{via} does not connect to {layer}."));
                }
                let size = cut.nominal_nm;
                let pad = size + 2 * t.rules.layers[name].enclosure_nm;
                route.push(Shape {
                    layer: name.clone(),
                    rect: segment(xy, xy, size, 0, 0)?,
                });
                for metal in joins {
                    route.push(Shape {
                        layer: metal.clone(),
                        rect: segment(xy, xy, pad, 0, 0)?,
                    });
                }
                layer = if joins[0] == layer {
                    &joins[1]
                } else {
                    &joins[0]
                };
                width = t.stack.layers[layer].nominal_nm;
                point = Some((xy, width / 2));
                used = true;
                i += 1;
                if data.get(i).is_some_and(|x| {
                    matches!(
                        x.as_str(),
                        "N" | "S" | "W" | "E" | "FN" | "FS" | "FW" | "FE"
                    )
                }) {
                    i += 1;
                }
            }
            other => return Err(format!("Unsupported routing geometry at {other}.")),
        }
    }
    if route.is_empty() || !used {
        return Err("No complete routed geometry.".into());
    }
    Ok(route)
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Survey {
    pub pieces: Vec<Piece>,
    pub findings: Vec<Finding>,
    pub omitted: usize,
    pub islands: usize,
    pub contacts: usize,
    pub exercise_masters: BTreeSet<String>,
}
impl Survey {
    fn issue(&mut self, kind: Kind, i: usize, j: Option<usize>, detail: impl Into<String>) {
        if self.findings.len() >= 512 {
            self.omitted += 1;
            return;
        }
        let p = &self.pieces[i];
        self.findings.push(Finding {
            kind,
            object: p.id.clone(),
            related: j.map(|n| self.pieces[n].id.clone()),
            at: p.element.shape.rect.centre(),
            detail: detail.into(),
        })
    }
    fn add(
        &mut self,
        t: &Technology,
        id: String,
        expected: String,
        owner: Option<String>,
        shape: Shape,
    ) -> Result<(), String> {
        if self.pieces.len() >= 100_000 {
            return Err(
                "Reduce the block to at most 100000 routed and transformed cell shapes.".into(),
            );
        }
        self.pieces.push(Piece {
            id,
            expected,
            owner,
            element: Element::read(&shape, t)?,
        });
        Ok(())
    }
    pub fn area(&self, q: &str) -> Result<Vec<&Piece>, String> {
        let point = q.split_once(',').and_then(|(x, y)| {
            Some([x.trim().parse::<u32>().ok()?, y.trim().parse::<u32>().ok()?])
        });
        let hits = self
            .pieces
            .iter()
            .filter(|p| {
                p.expected == q
                    || p.id == q
                    || p.owner.as_deref() == Some(q)
                    || point.is_some_and(|xy| p.element.shape.rect.contains(xy))
            })
            .collect::<Vec<_>>();
        if hits.is_empty() {
            return Err(format!(
                "No wire for {q}. Choose a net, gate, object or x,y in nm."
            ));
        }
        Ok(hits)
    }
    /// Net names play no role while discovering connectivity. Compare the
    /// resulting partition with the DEF and intended master connections
    /// only after discovering the physical islands.
    pub fn extract(&mut self, t: &Technology, die: Rect) -> Result<(), String> {
        let n = self.pieces.len();
        if n == 0 || n > 100_000 {
            return Err("Missing or oversize layout.".into());
        }
        let mut order = (0..n).collect::<Vec<_>>();
        order.sort_unstable_by_key(|i| self.pieces[*i].element.shape.rect.lo[0]);
        let reach = t
            .rules
            .layers
            .values()
            .map(|r| r.spacing_nm)
            .max()
            .ok_or("Missing spacing rules.")?;
        let mut links = Islands::new(n);
        let mut landing = vec![[false; 2]; n];
        let mut operations = 0;
        for (k, &i) in order.iter().enumerate() {
            let a = self.pieces[i].element.shape.clone();
            if !die.encloses(&a.rect, 0) {
                self.issue(Kind::Boundary, i, None, "outside die")
            }
            let rule = t.rules.layers.get(&a.layer).ok_or("No layer rules.")?;
            if a.rect.span().into_iter().any(|w| w < rule.width_nm) {
                self.issue(
                    Kind::Width,
                    i,
                    None,
                    format!("minimum {} nm", rule.width_nm),
                )
            }
            if a.rect
                .lo
                .into_iter()
                .chain(a.rect.hi)
                .any(|x| x % t.rules.grid_nm != 0)
            {
                self.issue(Kind::Grid, i, None, format!("grid {} nm", t.rules.grid_nm))
            }
            let left = &t.stack.layers[&a.layer].material;
            for &j in &order[k + 1..] {
                let b = &self.pieces[j].element.shape;
                if b.rect.lo[0] > a.rect.hi[0].saturating_add(reach) {
                    break;
                }
                operations += 1;
                if operations > 30_000_000 {
                    return Err(
                        "Reduce the density of the selected die for detailed checking.".into(),
                    );
                }
                if a.rect.gap2(b.rect) > u64::from(reach).pow(2) {
                    continue;
                }
                if a.layer == b.layer {
                    if t.stack.conductor(&a.layer) && a.rect.touches(&b.rect) {
                        links.join(i, j);
                    } else if a.rect.gap2(b.rect) < u64::from(rule.spacing_nm).pow(2) {
                        self.issue(
                            Kind::Spacing,
                            i,
                            Some(j),
                            format!("{} spacing below {} nm", a.layer, rule.spacing_nm),
                        )
                    }
                    continue;
                }
                if !a.rect.overlaps(&b.rect) {
                    continue;
                }
                let right = &t.stack.layers[&b.layer].material;
                let (cut, index, metal, joins) = match (left, right) {
                    (Material::Cut { joins, .. }, Material::Conductor { .. }) => (&a, i, b, joins),
                    (Material::Conductor { .. }, Material::Cut { joins, .. }) => (b, j, &a, joins),
                    _ => continue,
                };
                if let Some(level) = joins.iter().position(|l| l == &metal.layer) {
                    links.join(i, j);
                    landing[index][level] |= metal
                        .rect
                        .encloses(&cut.rect, t.rules.layers[&cut.layer].enclosure_nm)
                }
            }
        }
        let mut roots = BTreeMap::new();
        let mut by_net = BTreeMap::new();
        self.contacts = 0;
        for (i, metals) in landing.into_iter().enumerate() {
            if !t.stack.conductor(&self.pieces[i].element.shape.layer) {
                self.contacts += 1;
                if !metals.into_iter().all(|v| v) {
                    self.issue(
                        Kind::Enclosure,
                        i,
                        None,
                        "missing landing or insufficient metal enclosure",
                    )
                }
            }
            let root = links.root(i);
            let net = self.pieces[i].expected.clone();
            let first = *roots.entry(root).or_insert(i);
            if self.pieces[first].expected != net {
                self.issue(
                    Kind::Short,
                    i,
                    Some(first),
                    format!("{net} touches {}", self.pieces[first].expected),
                )
            }
            let start = *by_net.entry(net.clone()).or_insert(i);
            if links.root(start) != root {
                self.issue(
                    Kind::Open,
                    i,
                    Some(start),
                    format!("disconnected islands on {net}"),
                )
            }
        }
        self.islands = roots.len();
        Ok(())
    }
}

pub fn survey(
    l: &Layout,
    t: &Technology,
    masters: &BTreeMap<String, Drawing>,
) -> Result<Survey, String> {
    let mut result = Survey::default();
    for (name, net) in &l.nets {
        let shapes =
            trace(&net.route, l.dbu, t, net.supply).map_err(|e| format!("{name} · {e}"))?;
        for (index, shape) in shapes.into_iter().enumerate() {
            result.add(t, format!("wire/{name}/{index}"), name.clone(), None, shape)?
        }
    }
    for (id, pin) in &l.pins {
        for (i, contact) in pin.contacts.iter().enumerate() {
            result.add(
                t,
                format!("port/{id}/{i}"),
                pin.net.clone(),
                None,
                contact.clone(),
            )?
        }
    }
    let mut audits = BTreeMap::new();
    for (name, part) in &l.components {
        let d = masters
            .get(&part.cell)
            .ok_or_else(|| format!("Select an authorized geometry view for {}.", part.cell))?;
        if d.exercise_only {
            result.exercise_masters.insert(d.cell.clone());
        }
        if !audits.contains_key(&d.cell) {
            audits.insert(d.cell.clone(), check::inspect(d, t)?);
        }
        let audit = &audits[&d.cell];
        let c = d.circuit(t)?;
        let size = [c.width_nm, c.height_nm];
        for f in &audit.findings {
            if result.findings.len() >= 512 {
                result.omitted += 1;
                continue;
            }
            let at = part.at(size, f.at).unwrap_or(part.origin);
            result.findings.push(Finding {
                kind: f.kind,
                object: format!("{name}/{}", f.object),
                related: f.related.as_ref().map(|s| format!("{name}/{s}")),
                at,
                detail: f.detail.clone(),
            });
        }
        result.omitted += audit.omitted;
        let mut connection = BTreeMap::new();
        let k = &t.kit.routing;
        for pin in c.inputs.iter().chain([&c.output, &k.power, &k.ground]) {
            let end = End::new(name, pin);
            let net = if pin == &k.power || pin == &k.ground {
                if l.connected.get(&end).is_some_and(|n| n != pin) {
                    return Err(format!("{} does not reach {pin}.", end.key()));
                }
                pin.clone()
            } else {
                l.connected
                    .get(&end)
                    .ok_or_else(|| format!("Missing {} in DEF.", end.key()))?
                    .clone()
            };
            if let Some(group) = audit.bindings.get(pin) {
                connection.insert(group, net);
            }
        }
        for (id, shape) in &d.shapes {
            let group = &audit.component[id];
            let expected = connection
                .get(group)
                .cloned()
                .unwrap_or_else(|| format!("internal/{name}/{group}"));
            let moved = Shape {
                layer: shape.layer.clone(),
                rect: part.transform(size, shape.rect)?,
            };
            result.add(
                t,
                format!("{name}/{id}"),
                expected,
                Some(name.clone()),
                moved,
            )?
        }
    }
    result.extract(t, l.die)?;
    Ok(result)
}
