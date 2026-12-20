//! Thermal boundary for one driven winding. The powered experiment owns
//! the clock and supplies the losses, the heat study owns the mesh, material
//! evidence and cooling. Display resources are independent of this boundary.
use super::*;
use crate::driver::ailuros_project::studies::Point;

pub(crate) struct Winding {
    pub slab: Slab,
    pub nodes: usize,
    pub start: f64,
    pub face: usize,
    material: MaterialRevision,
}
impl Winding {
    pub fn admit(&self, t: f64) -> Result<(), String> {
        uniform(&self.material, self.start, t).map_err(|e| format!("Winding at {t:.5} K · {e}"))
    }
}
pub(crate) fn read(
    s: &Session,
    id: &str,
    site: &Point,
    inputs: &mut Inputs,
) -> Result<Winding, String> {
    let key = Key::new(Thermal::KIND, id)?;
    let c = key.read::<Config>(s)?;
    inputs.add(s, &key.path())?;
    let [part] = c.parts.as_slice() else {
        return Err("Use a one-region Heat network for each winding.".into());
    };
    if part.slot.as_deref() != Some(&site.occurrence) {
        return Err(format!(
            "Use @{} for {} in Heat network {id}.",
            site.occurrence, site.site
        ));
    }
    if !c.sources.is_empty() || !c.contacts.is_empty() {
        return Err(format!(
            "Remove the sources and contacts in {id}. The winding supplies its own loss once."
        ));
    }
    let mut m = assemble(s, &c, inputs)?;
    let body = &m.network.regions[0];
    let mut slab = body.slab;
    match c.surfaces.as_slice() {
        [] => {}
        [a, b] if a.film_w_m2k == b.film_w_m2k && a.emissivity == b.emissivity => {
            slab.film = a.film_w_m2k;
            slab.emissivity = a.emissivity;
        }
        _ => return Err("Choose identical films on the two ends of this winding slab.".into()),
    }
    let geometry = spatial::geometry(s, &part.path)?;
    let face = if sites::on_face(site, &geometry, "bottom").is_ok() {
        0
    } else {
        sites::on_face(site, &geometry, "top")?;
        1
    };
    Ok(Winding {
        slab,
        nodes: body.cells + 1,
        start: body.start_k,
        face,
        material: m
            .materials
            .remove(&part.name)
            .ok_or("Missing winding material.")?,
    })
}

/// No change of view edits the experiment or acquires device authority.
/// Replacing the displayed solid drops the previous mesh immediately.
pub(crate) fn camera(w: &mut World, parent: NodeIdx, view: &Rc<Castle>, names: [NodeIdx; 2]) {
    let which = w.signal(None::<usize>);
    let row = look::wrap_row(w, parent);
    for (label, index) in [
        ("View left housing", Some(0)),
        ("View right housing", Some(1)),
        ("Look away", None),
    ] {
        look::button(w, row, label, move |w| w.set(which, index));
    }
    let picture = w.image_from_bytes(png(&section_pixels(None)));
    let node = w.image(
        row,
        LayoutStyle::default().fixed(SECTION[0] as f32, SECTION[1] as f32),
        Visual::NONE,
        picture,
        ImageFit::Fill,
    );
    w.semantics(
        node,
        Semantics {
            role: Role::Image,
            name: Some("Drive housing section".into()),
            ..Default::default()
        },
    );
    let status = w.signal(Arc::<str>::from("Housings unloaded"));
    look::status(w, parent, "Drive camera", move |w| w.get(status));
    let v = view.clone();
    let mut visible = None;
    w.effect(move|w|{
        drop(visible.take());
        let shown=(||->Result<Option<(String,Built)>,String>{
            let Some(i)=w.get(which) else{return Ok(None)};
            let shared=v.shared(w).ok_or("Open an assembly.")?;
            let _=w.get(shared.turn);
            let s=shared.session.borrow();
            let id=forms::text(w,names[i]);
            let c=Key::new(Thermal::KIND,id.trim())?.read::<Config>(&s)?;
            let [part]=c.parts.as_slice() else{return Err("Choose a single housing region.".into())};
            Ok(Some((part.path.clone(),spatial::geometry(&s,&part.path)?)))
        })();
        let label=match &shown{
            Ok(Some((path,_)))=>format!("Section of {path} · other housing unloaded · drive computation independent of this view"),
            Ok(None)=>"Both housings unloaded · the rail and stop remain connected".into(),
            Err(e)=>e.clone(),
        };
        visible=shown.ok().flatten().map(|(_,built)|built);
        w.set_image_pixels(picture,SECTION,section_pixels(visible.as_ref()));
        w.set(status,Arc::from(label));
    });
}
