use model::{Edge, Point3, Rad, Shell, Vector3, builder};

pub(super) fn revolve(line: &Edge) -> Shell {
    builder::rsweep(
        line,
        Point3::new(0., 0., 0.),
        Vector3::unit_z(),
        Rad(std::f64::consts::TAU),
    )
}
