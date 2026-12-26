use std::io::{Cursor, Read as _, Write as _};

use lince_world::cad::exchange::{
    self as x, BuildExport, BuildSettings, ExportRequest, Layer, Measured, Mesh, Recheck,
};
use lince_world::cad::solid::BodyMeasure;

type Attempt<T> = Result<T, Box<dyn std::error::Error>>;

fn package(model: &str) -> Attempt<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = || {
        zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default())
    };
    for (name, text) in [
        ("[Content_Types].xml", x::CONTENT_TYPES),
        ("_rels/.rels", x::RELATIONSHIPS),
        ("3D/3dmodel.model", model),
    ] {
        zip.start_file(name, options())?;
        zip.write_all(text.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}

fn model_of(bytes: &[u8]) -> Attempt<String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
    let mut file = archive.by_name("3D/3dmodel.model")?;
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    Ok(text)
}

pub(super) fn build(
    request: &ExportRequest,
    settings: &BuildSettings,
    measures: &[BodyMeasure],
    mut meshes: Vec<Mesh>,
    section_tolerance_mm: f64,
    read_meshes: impl FnOnce(&[u8]) -> Attempt<Vec<Mesh>>,
    mut section_area: impl FnMut([f64; 3], [f64; 3]) -> Attempt<f64>,
) -> Attempt<BuildExport> {
    let mut extent = [[f64::INFINITY, f64::NEG_INFINITY]; 3];
    for b in measures {
        for k in 0..3 {
            extent[k][0] = extent[k][0].min(b.extent_mm[k][0]);
            extent[k][1] = extent[k][1].max(b.extent_mm[k][1]);
        }
    }
    let transform = x::placement(settings.orientation, extent);
    for mesh in &mut meshes {
        if x::mesh_volume(&mesh.vertices, &mesh.triangles) < 0. {
            for triangle in &mut mesh.triangles {
                triangle.swap(1, 2);
            }
        }
    }
    let model = x::model_xml(
        &request.part,
        &request.revision,
        settings,
        &transform,
        &meshes,
    );
    let bytes = package(&model)?;

    let facts = x::model_facts(&model_of(&bytes)?)?;
    let mut read = read_meshes(&bytes)?;
    if read.len() != meshes.len() || facts.items.len() != read.len() {
        return Err(format!(
            "the build reads back {} object(s) and {} item(s) for {} body(ies)",
            read.len(),
            facts.items.len(),
            meshes.len()
        )
        .into());
    }
    for (k, mesh) in read.iter_mut().enumerate() {
        let (object, t) = facts.items[k];
        if object as usize != k + 1 {
            return Err(format!("build item {} places object {object}", k + 1).into());
        }
        for vertex in &mut mesh.vertices {
            *vertex = x::apply(&t, *vertex);
        }
    }
    let all: Vec<_> = read
        .iter()
        .flat_map(|mesh| mesh.vertices.iter().copied())
        .collect();
    let volume = read
        .iter()
        .map(|mesh| x::mesh_volume(&mesh.vertices, &mesh.triangles))
        .sum();
    let expected_extent = x::placed_extent(&transform, extent);
    let expected_volume: f64 = measures.iter().map(|b| b.volume_mm3).sum();
    let volume_bound: f64 = measures
        .iter()
        .map(|b| b.area_mm2 * settings.tolerance_mm + b.volume_error_mm3)
        .sum::<f64>()
        + 1e-6;

    let up = x::unturn(&transform, [0., 0., 1.]);
    let floor = expected_extent[2][0];
    let mut layers = Vec::with_capacity(3);
    for z in x::layer_heights(expected_extent[2][1] - floor) {
        let z = floor + z;
        let (mut mesh_area, mut length) = (0., 0.);
        for mesh in &read {
            let (a, l) = x::mesh_section(&mesh.vertices, &mesh.triangles, z);
            mesh_area += a;
            length += l;
        }
        let origin = x::unapply(&transform, [0., 0., z]);
        let exact = section_area(origin, up)?;
        layers.push(Layer {
            z_mm: z,
            mesh_area_mm2: mesh_area,
            exact_area_mm2: exact,
            bound_mm2: length * (settings.tolerance_mm + section_tolerance_mm) + 1e-6,
        });
    }
    let recheck = Recheck::compare(
        Measured {
            unit: facts.unit,
            extent_mm: x::mesh_extent(&all),
            expected_extent_mm: expected_extent,
            volume_mm3: volume,
            expected_volume_mm3: expected_volume,
            volume_bound_mm3: volume_bound,
            layers,
        },
        settings.tolerance_mm,
    );
    Ok(BuildExport {
        hex: x::hex(&bytes),
        settings: settings.clone(),
        extensions: settings.used(),
        transform,
        triangles: meshes.iter().map(|m| m.triangles.len()).sum(),
        recheck,
    })
}
