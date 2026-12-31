use lince_scene::{Content as Shown, Value as SceneValue};
use std::io;

pub struct Relation {
    pub area: lince_scene::Pid,
    pub title: String,
    pub pos: [f64; 2],
    pub size: [f32; 2],
    pub colour: u32,
    #[cfg(target_os = "linux")]
    pub query: String,
    pub camera: [f64; 2],
}

impl Relation {
    pub fn member_size(&self) -> [f32; 2] {
        crate::fixtures::CARD
    }
}

pub fn configured(scene: &lince_scene::Scene) -> Option<(&lince_scene::Placement, &str)> {
    scene.placements.values().find_map(|p| {
        if p.content != Shown::Area
            || !matches!(scene.settings.get(&(p.pid, "area.layout".into())), Some(SceneValue::Text(t)) if &**t == "relation")
        {
            return None;
        }
        match scene.settings.get(&(p.pid, crate::records::AREA_PROTEIN.into())) {
            Some(SceneValue::Text(q)) if !q.trim().is_empty() => Some((p, q.as_ref())),
            _ => None,
        }
    })
}

pub fn relation(scene: &lince_scene::Scene) -> io::Result<Relation> {
    let (area, query) = configured(scene)
        .ok_or_else(|| io::Error::other("the saved scene has no configured relation view"))?;
    #[cfg(not(target_os = "linux"))]
    let _ = query;
    let ws = scene
        .workspaces
        .get(&area.workspace)
        .ok_or_else(|| io::Error::other("the relation view has no workspace"))?;
    let centre = ws.cameras.flat.centre.to_units();
    let pos = area.pos.to_units();
    Ok(Relation {
        area: area.pid,
        title: area.summary.title.to_string(),
        pos: [pos[0], pos[1]],
        size: area.natural,
        colour: area.summary.colour,
        #[cfg(target_os = "linux")]
        query: query.to_string(),
        camera: [centre[0], centre[1]],
    })
}

pub fn relation_def(
    scene: &lince_scene::Scene,
    rel: &Relation,
) -> io::Result<lince_components::protein::ProteinDef> {
    crate::components::protein_def(scene, rel.area, 1, rel.member_size())
        .ok_or_else(|| io::Error::other("the relation view has no query"))
}
