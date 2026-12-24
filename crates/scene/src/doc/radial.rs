use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    Given = 1,
    Edge = 2,
    Copy = 3,
    Side = 4,
    Cap = 5,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Name {
    pub op: u64,
    pub parents: Vec<Key>,
    pub role: Role,
}

impl Name {
    pub fn given(op: u64, index: u64) -> Name {
        Name {
            op,
            parents: vec![Key(index)],
            role: Role::Given,
        }
    }

    pub fn key(&self) -> Key {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut eat = |v: u64| {
            for b in v.to_le_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        };
        eat(self.op);
        eat(self.parents.len() as u64);
        for p in &self.parents {
            eat(p.0);
        }
        eat(self.role as u64);
        Key(h)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Vertex {
    pub at: [f64; 3],
    pub name: Name,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Use {
    pub face: usize,
    pub forward: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    pub ends: [usize; 2],
    pub name: Name,
    pub uses: Vec<Use>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub corners: Vec<usize>,
    pub edges: Vec<usize>,
    pub name: Name,
    pub alive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Element {
    Vertex(usize),
    Edge(usize),
    Face(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeshError {
    BadLoop,
    Missing,
    NotFinite,
    Exists,
}

impl std::fmt::Display for MeshError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            MeshError::BadLoop => "a face needs three distinct corners that exist",
            MeshError::Missing => "no such element",
            MeshError::NotFinite => "coordinates and offsets are finite and an offset is not zero",
            MeshError::Exists => "an element with this name exists already",
        })
    }
}

impl std::error::Error for MeshError {}

#[derive(Clone, Debug, PartialEq)]
pub struct Extruded {
    pub cap: usize,
    pub sides: Vec<usize>,
    pub copies: Vec<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct RadialMesh {
    pub vertices: Vec<Vertex>,
    pub edges: Vec<Edge>,
    pub faces: Vec<Face>,
    keys: BTreeMap<Key, Element>,
}

impl RadialMesh {
    pub fn find(&self, key: Key) -> Option<Element> {
        self.keys.get(&key).copied()
    }

    pub fn vertex(&mut self, at: [f64; 3], name: Name) -> Result<usize, MeshError> {
        if !at.iter().all(|v| v.is_finite()) {
            return Err(MeshError::NotFinite);
        }
        let key = name.key();
        if self.keys.contains_key(&key) {
            return Err(MeshError::Exists);
        }
        let i = self.vertices.len();
        self.vertices.push(Vertex { at, name });
        self.keys.insert(key, Element::Vertex(i));
        Ok(i)
    }

    pub fn edge_between(&self, a: usize, b: usize) -> Option<usize> {
        self.edges
            .iter()
            .position(|e| e.ends == [a, b] || e.ends == [b, a])
    }

    pub fn radial(&self, edge: usize) -> &[Use] {
        self.edges.get(edge).map_or(&[], |e| e.uses.as_slice())
    }

    pub fn manifold(&self, edge: usize) -> bool {
        matches!(self.radial(edge), [a, b] if a.forward != b.forward)
    }

    pub fn face(&mut self, corners: &[usize], name: Name) -> Result<usize, MeshError> {
        let n = corners.len();
        let distinct = corners
            .iter()
            .enumerate()
            .all(|(i, c)| !corners[..i].contains(c));
        if n < 3 || !distinct || corners.iter().any(|c| *c >= self.vertices.len()) {
            return Err(MeshError::BadLoop);
        }
        let key = name.key();
        if self.keys.contains_key(&key) {
            return Err(MeshError::Exists);
        }
        let face = self.faces.len();
        let mut edges = Vec::with_capacity(n);
        for i in 0..n {
            let (a, b) = (corners[i], corners[(i + 1) % n]);
            let e = match self.edge_between(a, b) {
                Some(e) => e,
                None => {
                    let mut parents = [self.vertices[a].name.key(), self.vertices[b].name.key()];
                    parents.sort();
                    let name = Name {
                        op: name.op,
                        parents: parents.to_vec(),
                        role: Role::Edge,
                    };
                    let e = self.edges.len();
                    self.keys.insert(name.key(), Element::Edge(e));
                    self.edges.push(Edge {
                        ends: [a, b],
                        name,
                        uses: Vec::new(),
                    });
                    e
                }
            };
            let forward = self.edges[e].ends == [a, b];
            self.edges[e].uses.push(Use { face, forward });
            edges.push(e);
        }
        self.faces.push(Face {
            corners: corners.to_vec(),
            edges,
            name,
            alive: true,
        });
        self.keys.insert(key, Element::Face(face));
        Ok(face)
    }

    pub fn remove_face(&mut self, face: usize) -> Result<(), MeshError> {
        let f = self
            .faces
            .get_mut(face)
            .filter(|f| f.alive)
            .ok_or(MeshError::Missing)?;
        f.alive = false;
        let key = f.name.key();
        let edges = f.edges.clone();
        for e in edges {
            if let Some(edge) = self.edges.get_mut(e) {
                edge.uses.retain(|u| u.face != face);
            }
        }
        self.keys.remove(&key);
        Ok(())
    }

    pub fn move_vertices(
        &mut self,
        selection: &[usize],
        delta: [f64; 3],
        snap: Option<f64>,
    ) -> Result<(), MeshError> {
        if !delta.iter().all(|v| v.is_finite()) || snap.is_some_and(|s| !(s.is_finite() && s > 0.0))
        {
            return Err(MeshError::NotFinite);
        }
        if selection.iter().any(|v| *v >= self.vertices.len()) {
            return Err(MeshError::Missing);
        }
        for &v in selection {
            let at = &mut self.vertices[v].at;
            for axis in 0..3 {
                let moved = at[axis] + delta[axis];
                at[axis] = match snap {
                    Some(s) => (moved / s).round() * s,
                    None => moved,
                };
            }
        }
        Ok(())
    }

    pub fn extrude(
        &mut self,
        face: usize,
        offset: [f64; 3],
        op: u64,
    ) -> Result<Extruded, MeshError> {
        if !offset.iter().all(|v| v.is_finite()) || offset == [0.0; 3] {
            return Err(MeshError::NotFinite);
        }
        let base = self
            .faces
            .get(face)
            .filter(|f| f.alive)
            .cloned()
            .ok_or(MeshError::Missing)?;
        let face_key = base.name.key();
        let n = base.corners.len();
        let mut names = vec![
            Name {
                op,
                parents: vec![face_key],
                role: Role::Cap,
            }
            .key(),
        ];
        for i in 0..n {
            let corner = self.vertices[base.corners[i]].name.key();
            names.push(
                Name {
                    op,
                    parents: vec![face_key, corner],
                    role: Role::Copy,
                }
                .key(),
            );
            let edge = self
                .edges
                .get(base.edges[i])
                .ok_or(MeshError::Missing)?
                .name
                .key();
            names.push(
                Name {
                    op,
                    parents: vec![face_key, edge],
                    role: Role::Side,
                }
                .key(),
            );
        }
        if names.iter().any(|k| self.keys.contains_key(k)) {
            return Err(MeshError::Exists);
        }
        let mut copies = Vec::with_capacity(n);
        for &c in &base.corners {
            let v = &self.vertices[c];
            let at = [
                v.at[0] + offset[0],
                v.at[1] + offset[1],
                v.at[2] + offset[2],
            ];
            let name = Name {
                op,
                parents: vec![face_key, v.name.key()],
                role: Role::Copy,
            };
            copies.push(self.vertex(at, name)?);
        }
        self.remove_face(face)?;
        let mut sides = Vec::with_capacity(n);
        for i in 0..n {
            let j = (i + 1) % n;
            let (a, b) = (base.corners[i], base.corners[j]);
            let edge_key = self.edges[base.edges[i]].name.key();
            let name = Name {
                op,
                parents: vec![face_key, edge_key],
                role: Role::Side,
            };
            sides.push(self.face(&[a, b, copies[j], copies[i]], name)?);
        }
        let cap = self.face(
            &copies,
            Name {
                op,
                parents: vec![face_key],
                role: Role::Cap,
            },
        )?;
        Ok(Extruded { cap, sides, copies })
    }
}

pub fn slab_and_wall() -> (RadialMesh, usize) {
    let mut m = RadialMesh::default();
    let points = [
        [-2.0, -1.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0],
        [-2.0, 1.0, 0.0],
        [2.0, -1.0, 0.0],
        [2.0, 1.0, 0.0],
        [0.0, -1.0, 2.5],
        [0.0, 1.0, 2.5],
    ];
    let mut v = Vec::with_capacity(points.len());
    for (i, p) in (0u64..).zip(points) {
        if let Ok(k) = m.vertex(p, Name::given(1, i)) {
            v.push(k);
        }
    }
    let faces: [(&[usize], u64); 3] = [
        (&[0, 1, 2, 3], 100),
        (&[1, 4, 5, 2], 101),
        (&[1, 2, 7, 6], 102),
    ];
    for (corners, index) in faces {
        let corners: Vec<usize> = corners.iter().filter_map(|c| v.get(*c).copied()).collect();
        let _ = m.face(&corners, Name::given(1, index));
    }
    let shared = v
        .get(1)
        .zip(v.get(2))
        .and_then(|(a, b)| m.edge_between(*a, *b))
        .unwrap_or(0);
    (m, shared)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slab_edge_under_a_zero_thickness_wall_bounds_three_faces() {
        let (m, shared) = slab_and_wall();
        assert_eq!(m.faces.len(), 3);
        let uses = m.radial(shared);
        assert_eq!(uses.len(), 3, "{uses:?}");
        assert!(!m.manifold(shared));
        let forward = uses.iter().filter(|u| u.forward).count();
        assert!(forward == 1 || forward == 2, "{uses:?}");
        let outline = m.edge_between(0, 1).expect("edge");
        assert_eq!(m.radial(outline).len(), 1);
    }

    #[test]
    fn an_extrusion_names_what_it_makes_from_the_operation_and_its_parents() {
        let (mut m, shared) = slab_and_wall();
        let wall = m.radial(shared)[2].face;
        let wall_key = m.faces[wall].name.key();
        let out = m.extrude(wall, [0.2, 0.0, 0.0], 7).expect("extruded");
        assert_eq!(out.sides.len(), 4);
        assert!(!m.faces[wall].alive);
        assert_eq!(m.find(wall_key), None, "the extruded face left the mesh");
        let cap_name = Name {
            op: 7,
            parents: vec![wall_key],
            role: Role::Cap,
        };
        assert_eq!(m.find(cap_name.key()), Some(Element::Face(out.cap)));
        let uses = m.radial(shared);
        assert_eq!(uses.len(), 3);
        let shared_key = m.edges[shared].name.key();
        let side_name = Name {
            op: 7,
            parents: vec![wall_key, shared_key],
            role: Role::Side,
        };
        let Some(Element::Face(side)) = m.find(side_name.key()) else {
            panic!("the side raised from the shared edge is found by its name");
        };
        assert!(uses.iter().any(|u| u.face == side));
        let (mut twin, twin_shared) = slab_and_wall();
        let twin_wall = twin.radial(twin_shared)[2].face;
        let twin_out = twin
            .extrude(twin_wall, [0.2, 0.0, 0.0], 7)
            .expect("extruded");
        let names = |m: &RadialMesh, faces: &[usize]| {
            faces
                .iter()
                .map(|f| m.faces[*f].name.key())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&m, &out.sides), names(&twin, &twin_out.sides));
        let f = &m.faces[side];
        assert_eq!(f.corners.len(), 4);
    }

    #[test]
    fn a_selection_moves_numerically_and_snaps_keeping_names() {
        let (mut m, _) = slab_and_wall();
        let top = [6usize, 7];
        let names: Vec<Key> = top.iter().map(|v| m.vertices[*v].name.key()).collect();
        m.move_vertices(&top, [0.0, 0.0, 0.123], None)
            .expect("moved");
        assert!((m.vertices[6].at[2] - 2.623).abs() < 1e-12);
        m.move_vertices(&top, [0.0, 0.0, 0.0], Some(0.05))
            .expect("snapped");
        assert!((m.vertices[6].at[2] - 2.6).abs() < 1e-12);
        assert!((m.vertices[7].at[2] - 2.6).abs() < 1e-12);
        let after: Vec<Key> = top.iter().map(|v| m.vertices[*v].name.key()).collect();
        assert_eq!(names, after);
        assert_eq!(m.find(names[0]), Some(Element::Vertex(6)));
        assert_eq!(
            m.move_vertices(&top, [f64::NAN, 0.0, 0.0], None),
            Err(MeshError::NotFinite)
        );
        assert_eq!(
            m.move_vertices(&[99], [0.0; 3], None),
            Err(MeshError::Missing)
        );
        assert_eq!(
            m.face(&[0, 1, 1], Name::given(9, 0)),
            Err(MeshError::BadLoop)
        );
        assert_eq!(
            m.face(&[0, 1, 2], Name::given(1, 100)),
            Err(MeshError::Exists)
        );
    }
}
