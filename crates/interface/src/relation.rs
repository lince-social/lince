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

pub fn relation(scene: &lince_scene::Scene) -> io::Result<Relation> {
    let area = scene
        .placements
        .values()
        .filter(|p| p.content == Shown::Area)
        .find(|p| matches!(scene.settings.get(&(p.pid, "area.layout".into())), Some(SceneValue::Text(t)) if &**t == "relation"))
        .ok_or_else(|| io::Error::other("the saved scene has no relation view: run `lince-interface fixtures` first"))?;
    let query = match scene.settings.get(&(area.pid, "area.protein".into())) {
        Some(SceneValue::Text(q)) => q.to_string(),
        _ => return Err(io::Error::other("the relation view has no query")),
    };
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
        query,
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
