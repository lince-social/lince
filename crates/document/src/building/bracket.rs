//! Single-part IFC4 exchange for the native bracket. Geometry uses the
//! IFC4 ADD2 TC1 IfcTriangulatedFaceSet with one-based CoordIndex.
//! Only this writer's entity layout is admitted on import. Other IFC and
//! BCF files retain the general identity/quantity path in the parent.
use super::{Exchange, split, string};
use std::collections::BTreeSet;

pub const MAX_FILE: usize = 1 << 20;
const LENGTHS: [&str; 6] = [
    "Width",
    "Depth",
    "Height",
    "BoreDiameter",
    "CornerRadius",
    "ShellThickness",
];
const ALPHABET: &[u8; 64] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz_$";

#[derive(PartialEq)]
pub struct Bracket {
    pub id: u128,
    pub designation: String,
    pub revision: String,
    pub material: String,
    /// Width, depth, height, bore diameter, fillet radius, shell thickness.
    pub mm: [f64; 6],
    pub top_scale: f64,
    pub net_m3: f64,
    pub xyz_mm: Vec<[f64; 3]>,
    /// Zero-based native indices.
    pub triangles: Vec<[u32; 3]>,
}

fn guid(id: u128) -> String {
    (0..22)
        .rev()
        .map(|k| ALPHABET[((id >> (k * 6)) & 63) as usize] as char)
        .collect()
}

fn label(s: &str) -> Result<String, String> {
    if s.trim().is_empty()
        || s.len() > 128
        || !s.bytes().all(|b| (32..=126).contains(&b) && b != b'\\')
    {
        return Err(
            "Use 1–128 printable ASCII characters without backslashes for IFC labels.".into(),
        );
    }
    Ok(format!("'{}'", s.replace('\'', "''")))
}

fn real(n: f64) -> String {
    let mut s = n.to_string();
    if !s.contains('.') {
        s.push('.');
    }
    s
}

impl Bracket {
    pub fn global_id(&self) -> String {
        guid(self.id)
    }

    fn validate(&self) -> Result<(), String> {
        if self.id == 0
            || !(4..=1024).contains(&self.xyz_mm.len())
            || !(4..=2048).contains(&self.triangles.len())
            || self.mm.iter().any(|&x| !(0.0..=1e5).contains(&x))
            || self.mm[..4].contains(&0.)
            || !(0.1..=10.).contains(&self.top_scale)
            || !self.net_m3.is_finite()
            || self.net_m3 <= 0.
            || self
                .xyz_mm
                .iter()
                .flatten()
                .any(|&x| !x.is_finite() || x.abs() > 1e6)
        {
            return Err("Invalid identity, dimensions or bracket mesh size.".into());
        }
        // Every oriented edge of the closed body has exactly one reverse.
        let mut edges = BTreeSet::<(u32, u32)>::new();
        for &[a, b, c] in &self.triangles {
            for (i, j) in [(a, b), (b, c), (c, a)] {
                if i == j || i as usize >= self.xyz_mm.len() || !edges.insert((i, j)) {
                    return Err("Invalid or repeated bracket edge.".into());
                }
            }
        }
        if edges.iter().any(|&(i, j)| !edges.contains(&(j, i))) {
            return Err("Open bracket mesh.".into());
        }
        Ok(())
    }

    pub fn write(&self, created: &str) -> Result<String, String> {
        self.validate()?;
        let name = label(&self.designation)?;
        let revision = label(&self.revision)?;
        let material = label(&self.material)?;
        let stamp = label(created)?;
        let id = self.id;
        let accessory = self.global_id();
        // Domain-separated, stable IFC relationship IDs. Never replace the
        // native product ID with a STEP line number or a geometry hash.
        let related = |key: u128| guid(id ^ (key.wrapping_mul(0x9e3779b97f4a7c15) << 64) ^ key);
        let points = self
            .xyz_mm
            .iter()
            .map(|p| format!("({})", p.map(real).join(",")))
            .collect::<Vec<_>>()
            .join(",");
        let indices = self
            .triangles
            .iter()
            .map(|[a, b, c]| format!("({},{},{})", a + 1, b + 1, c + 1))
            .collect::<Vec<_>>()
            .join(",");
        let mut out = format!(
            "ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('Lince bracket tessellation v1'),'2;1');
FILE_NAME('bracket.ifc',{stamp},('Lince'),('Lince'),'Lince','Lince','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1=IFCCARTESIANPOINT((0.,0.,0.));
#2=IFCAXIS2PLACEMENT3D(#1,$,$);
#3=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,0.00001,#2,$);
#4=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#5=IFCSIUNIT(*,.VOLUMEUNIT.,$,.CUBIC_METRE.);
#6=IFCUNITASSIGNMENT((#4,#5));
#7=IFCPROJECT('{}',$,'Bracket exchange',$,$,$,$,(#3),#6);
#8=IFCLOCALPLACEMENT($,#2);
#9=IFCBUILDING('{}',$,'Component context',$,$,#8,$,$,.ELEMENT.,$,$,$);
#10=IFCRELAGGREGATES('{}',$,$,$,#7,(#9));
#11=IFCLOCALPLACEMENT(#8,#2);
#12=IFCCARTESIANPOINTLIST3D(({points}));
#13=IFCTRIANGULATEDFACESET(#12,$,.T.,({indices}),$);
#14=IFCSHAPEREPRESENTATION(#3,'Body','Tessellation',(#13));
#15=IFCPRODUCTDEFINITIONSHAPE($,$,(#14));
#16=IFCDISCRETEACCESSORY('{accessory}',$,{name},$,$,#11,#15,'{id:032x}',.BRACKET.);
#17=IFCRELCONTAINEDINSPATIALSTRUCTURE('{}',$,$,$,(#16),#9);
#18=IFCMATERIAL({material},$,$);
#19=IFCRELASSOCIATESMATERIAL('{}',$,$,$,(#16),#18);
",
            related(1),
            related(2),
            related(3),
            related(4),
            related(5)
        );
        for (i, key) in LENGTHS.iter().enumerate() {
            out.push_str(&format!(
                "#{}=IFCQUANTITYLENGTH('{key}',$,#4,{},$);\n",
                20 + i,
                real(self.mm[i])
            ));
        }
        out.push_str(&format!(
            "#26=IFCQUANTITYVOLUME('NetVolume',$,#5,{},$);
#27=IFCELEMENTQUANTITY('{}',$,'Bracket dimensions',$,$,(#20,#21,#22,#23,#24,#25,#26));
#28=IFCRELDEFINESBYPROPERTIES('{}',$,$,$,(#16),#27);
#29=IFCPROPERTYSINGLEVALUE('Revision',$,IFCIDENTIFIER({revision}),$);
#30=IFCPROPERTYSINGLEVALUE('TopScale',$,IFCREAL({}),$);
#31=IFCPROPERTYSET('{}',$,'LinceBracket',$,(#29,#30));
#32=IFCRELDEFINESBYPROPERTIES('{}',$,$,$,(#16),#31);
ENDSEC;
END-ISO-10303-21;
",
            real(self.net_m3),
            related(6),
            related(7),
            real(self.top_scale),
            related(8),
            related(9)
        ));
        if out.len() > MAX_FILE {
            return Err("IFC exceeds 1 MiB.".into());
        }
        Ok(out)
    }

    pub fn read(text: &str) -> Result<Self, String> {
        if text.len() > MAX_FILE {
            return Err("IFC exceeds 1 MiB.".into());
        }
        // Check cardinalities before general relationship expansion. The
        // two mesh rows alone can exceed a kilobyte in this exchange.
        let rows = split(text, b';')?;
        if rows.len() != 42
            || rows.iter().any(|r| {
                r.len() > 1024
                    && !r.starts_with("#12=IFCCARTESIANPOINTLIST3D(")
                    && !r.starts_with("#13=IFCTRIANGULATEDFACESET(")
            })
        {
            return Err("Expected one Lince IFC4 bracket.".into());
        }
        let fields = |prefix: &str| -> Result<Vec<&str>, String> {
            let args = rows
                .iter()
                .find_map(|line| line.strip_prefix(prefix))
                .and_then(|s| s.strip_suffix(')'))
                .ok_or_else(|| format!("Missing IFC entity {prefix}"))?;
            split(args, b',')
        };
        let attr = |prefix: &str, i: usize| -> Result<&str, String> {
            fields(prefix)?
                .get(i)
                .copied()
                .ok_or_else(|| format!("Missing attribute of {prefix}"))
        };
        let created = string(attr("FILE_NAME(", 1)?)?;
        let tag = string(attr("#16=IFCDISCRETEACCESSORY(", 7)?)?;
        let id = u128::from_str_radix(&tag, 16).map_err(|_| "Invalid native ID")?;
        let model = Exchange::read(text)?;
        let item = model
            .elements
            .get(&guid(id))
            .ok_or("GlobalId does not match native ID")?;
        let quantity = |key: &str| -> Result<f64, String> {
            model
                .relationships
                .get(&item.step)
                .into_iter()
                .flatten()
                .filter_map(|n| model.quantities.get(n))
                .find(|q| q.name == key)
                .map(|q| q.value)
                .ok_or_else(|| format!("Missing quantity {key}"))
        };
        let mut mm = [0.; 6];
        for (i, name) in LENGTHS.iter().enumerate() {
            mm[i] = quantity(name)?;
        }
        let revision = attr("#29=IFCPROPERTYSINGLEVALUE(", 2)?
            .strip_prefix("IFCIDENTIFIER(")
            .and_then(|v| v.strip_suffix(')'))
            .ok_or("Missing design revision")?;
        let scale = attr("#30=IFCPROPERTYSINGLEVALUE(", 2)?
            .strip_prefix("IFCREAL(")
            .and_then(|v| v.strip_suffix(')'))
            .ok_or("Missing loft scale")?;
        let part = Self {
            id,
            designation: item.name.clone(),
            revision: string(revision)?,
            material: string(attr("#18=IFCMATERIAL(", 0)?)?,
            mm,
            top_scale: scale.parse().map_err(|_| "Invalid top scale")?,
            net_m3: quantity("NetVolume")?,
            xyz_mm: triples(attr("#12=IFCCARTESIANPOINTLIST3D(", 0)?, 1024, |n| {
                n.parse::<f64>().ok()
            })?,
            triangles: triples(attr("#13=IFCTRIANGULATEDFACESET(", 3)?, 2048, |n| {
                n.parse::<u32>().ok()?.checked_sub(1)
            })?,
        };
        // Reject changed placements, units, relation targets, unrecognized
        // attributes and extra entities instead of silently losing them.
        if part.write(&created)? != text {
            return Err(
                "Unsupported IFC layout or inconsistent references. Use the native bracket export."
                    .into(),
            );
        }
        Ok(part)
    }
}

fn triples<T>(
    s: &str,
    max: usize,
    parse: impl Fn(&str) -> Option<T>,
) -> Result<Vec<[T; 3]>, String> {
    fn body(s: &str) -> Result<&str, String> {
        s.strip_prefix('(')
            .and_then(|v| v.strip_suffix(')'))
            .ok_or_else(|| "Expected an IFC list".into())
    }
    let rows = split(body(s)?, b',')?;
    if rows.len() > max {
        return Err("Bracket mesh exceeds its row limit".into());
    }
    rows.into_iter()
        .map(|s| {
            let values = split(body(s)?, b',')?;
            let [a, b, c] = values.as_slice() else {
                return Err("Each mesh row needs three values.".into());
            };
            let read = |s| parse(s).ok_or("Invalid bracket mesh value");
            Ok([read(a)?, read(b)?, read(c)?])
        })
        .collect()
}
