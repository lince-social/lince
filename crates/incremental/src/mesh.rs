use crate::correspond::ElementMap;
use crate::placements::Aabb;

#[derive(Clone, PartialEq, Debug)]
pub struct Mesh {
    pub positions: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
    pub face_ids: Vec<u32>,
    pub next_id: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Mapped<T> {
    pub result: T,
    pub map: ElementMap,
}

const ENCODING: &[u8; 5] = b"LMSH1";

fn le_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let slice = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

fn le_f64(bytes: &[u8], at: usize) -> Option<f64> {
    let slice = bytes.get(at..at.checked_add(8)?)?;
    Some(f64::from_le_bytes(slice.try_into().ok()?))
}

impl Mesh {
    pub fn new(positions: Vec<[f64; 3]>, triangles: Vec<[u32; 3]>) -> Mesh {
        let count = u32::try_from(triangles.len()).unwrap_or(u32::MAX);
        Mesh {
            positions,
            triangles,
            face_ids: (0..count).collect(),
            next_id: count,
        }
    }

    pub fn face(&self, id: u32) -> Option<usize> {
        self.face_ids.iter().position(|&f| f == id)
    }

    pub fn bounds(&self) -> Aabb {
        let mut out = Aabb::EMPTY;
        for p in &self.positions {
            out = out.union(&Aabb { min: *p, max: *p });
        }
        out
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(
            ENCODING.len() + 12 + self.positions.len() * 24 + self.triangles.len() * 16,
        );
        out.extend_from_slice(ENCODING);
        out.extend_from_slice(&(self.positions.len() as u32).to_le_bytes());
        out.extend_from_slice(&(self.triangles.len() as u32).to_le_bytes());
        out.extend_from_slice(&self.next_id.to_le_bytes());
        for p in &self.positions {
            for c in p {
                out.extend_from_slice(&c.to_le_bytes());
            }
        }
        for (t, id) in self.triangles.iter().zip(&self.face_ids) {
            for v in t {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&id.to_le_bytes());
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Mesh> {
        if bytes.get(..ENCODING.len())? != ENCODING {
            return None;
        }
        let mut at = ENCODING.len();
        let vertices = le_u32(bytes, at)? as usize;
        let faces = le_u32(bytes, at + 4)? as usize;
        let next_id = le_u32(bytes, at + 8)?;
        at += 12;
        let mut positions = Vec::with_capacity(vertices.min(bytes.len() / 24));
        for _ in 0..vertices {
            positions.push([
                le_f64(bytes, at)?,
                le_f64(bytes, at + 8)?,
                le_f64(bytes, at + 16)?,
            ]);
            at += 24;
        }
        let mut triangles = Vec::with_capacity(faces.min(bytes.len() / 16));
        let mut face_ids = Vec::with_capacity(triangles.capacity());
        for _ in 0..faces {
            triangles.push([
                le_u32(bytes, at)?,
                le_u32(bytes, at + 4)?,
                le_u32(bytes, at + 8)?,
            ]);
            face_ids.push(le_u32(bytes, at + 12)?);
            at += 16;
        }
        (at == bytes.len()).then_some(Mesh {
            positions,
            triangles,
            face_ids,
            next_id,
        })
    }
}

pub fn reorder_faces(mesh: &Mesh, order: &[usize]) -> Option<Mapped<Mesh>> {
    let n = mesh.triangles.len();
    let mut seen = vec![false; n];
    for &i in order {
        if i >= n || std::mem::replace(&mut seen[i], true) {
            return None;
        }
    }
    if order.len() != n {
        return None;
    }
    let result = Mesh {
        positions: mesh.positions.clone(),
        triangles: order.iter().map(|&i| mesh.triangles[i]).collect(),
        face_ids: order.iter().map(|&i| mesh.face_ids[i]).collect(),
        next_id: mesh.next_id,
    };
    Some(Mapped {
        map: ElementMap::identity(mesh.face_ids.iter().copied()),
        result,
    })
}

pub fn split_face(mesh: &Mesh, id: u32) -> Option<Mapped<Mesh>> {
    let at = mesh.face(id)?;
    let [a, b, c] = mesh.triangles[at];
    let corners = [a, b, c].map(|v| mesh.positions[v as usize]);
    let centroid = std::array::from_fn(|k| (corners[0][k] + corners[1][k] + corners[2][k]) / 3.0);
    let mut result = mesh.clone();
    let middle = u32::try_from(result.positions.len()).ok()?;
    result.positions.push(centroid);
    let pieces = [mesh.next_id, mesh.next_id + 1, mesh.next_id + 2];
    result.next_id = mesh.next_id + 3;
    result.triangles[at] = [a, b, middle];
    result.face_ids[at] = pieces[0];
    result.triangles.extend([[b, c, middle], [c, a, middle]]);
    result.face_ids.extend([pieces[1], pieces[2]]);

    let mut map = ElementMap::new();
    for &face in &mesh.face_ids {
        if face == id {
            map.split(face, &pieces);
        } else {
            map.keep(face);
        }
    }
    Some(Mapped { result, map })
}
