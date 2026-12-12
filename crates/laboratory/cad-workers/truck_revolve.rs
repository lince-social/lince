use model::{Point3, Rad, Vector3, Vertex, Wire, builder};

pub(super) fn revolve(v: &Vertex) -> Wire {
    builder::rsweep(
        v,
        Point3::new(0., 0., 0.),
        Vector3::unit_z(),
        Rad(std::f64::consts::TAU),
    )
}
