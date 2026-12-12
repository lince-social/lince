//! Read-only city index. Hilbert-packed point leaves and interior envelopes share an mmap with
//! a minimized acyclic name dictionary. State counts convert lexical prefixes to posting ranges.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    path::Path,
};
const FAN: usize = 32;
const HEADER: usize = 28;
const MAGIC: &[u8; 8] = b"LINCITY1";
#[derive(Clone, Debug)]
pub struct Feature {
    pub id: u32,
    pub name: String,
    pub xy: [i32; 2],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub id: u32,
    pub xy: [i32; 2],
}
fn put(b: &mut Vec<u8>, v: u32) {
    b.extend(v.to_le_bytes())
}
fn word(b: &[u8], pos: usize) -> Result<u32, String> {
    Ok(u32::from_le_bytes(
        b.get(pos..pos + 4)
            .ok_or("Truncated index")?
            .try_into()
            .unwrap(),
    ))
}
fn hilbert(xy: [i32; 2]) -> u32 {
    let [mut x, mut y] = xy.map(|v| ((v as u32 ^ 0x80000000) >> 16) as i64);
    let mut d = 0i64;
    for bit in (0..16).rev() {
        let s = 1i64 << bit;
        let rx = i64::from(x & s != 0);
        let ry = i64::from(y & s != 0);
        d += s * s * ((3 * rx) ^ ry);
        if ry == 0 {
            if rx == 1 {
                x = s - 1 - x;
                y = s - 1 - y
            }
            std::mem::swap(&mut x, &mut y)
        }
    }
    d as u32
}
#[derive(Default)]
struct Node {
    end: bool,
    children: BTreeMap<u8, usize>,
}
type Signature = (bool, Vec<(u8, u32)>);
fn state(
    tree: &[Node],
    id: usize,
    memo: &mut BTreeMap<Signature, (u32, u32)>,
    out: &mut Vec<u8>,
) -> (u32, u32) {
    let mut edges = Vec::new();
    let mut count = u32::from(tree[id].end);
    for (&c, &child) in &tree[id].children {
        let (offset, n) = state(tree, child, memo, out);
        edges.push((c, offset));
        count += n
    }
    let key = (tree[id].end, edges);
    if let Some(&old) = memo.get(&key) {
        return old;
    }
    let offset = out.len() as u32;
    put(out, count);
    out.push(u8::from(key.0));
    out.extend((key.1.len() as u16).to_le_bytes());
    for &(c, to) in &key.1 {
        out.push(c);
        put(out, to)
    }
    memo.insert(key, (offset, count));
    (offset, count)
}
/// Builder only; a query opens the resulting file without rebuilding either index.
pub fn encode(mut features: Vec<Feature>, cancelled: impl Fn() -> bool) -> Result<Vec<u8>, String> {
    if features.len() > 250_000 {
        return Err("City feature limit exceeded".into());
    }
    let mut ids = BTreeSet::new();
    for f in &features {
        if !ids.insert(f.id) || f.name.trim().is_empty() || f.name.len() > 96 {
            return Err("Invalid feature id or name".into());
        }
    }
    features.sort_by_key(|f| (hilbert(f.xy), f.id));
    let mut bytes = vec![0; HEADER];
    bytes[..8].copy_from_slice(MAGIC);
    let mut names = BTreeMap::<String, Vec<u32>>::new();
    let mut bounds = Vec::new();
    for (row, f) in features.iter().enumerate() {
        if row % 1024 == 0 && cancelled() {
            return Err("Index cancelled".into());
        }
        put(&mut bytes, f.id);
        for c in f.xy {
            put(&mut bytes, c as u32)
        }
        let [x, y] = f.xy;
        bounds.push([x, y, x, y]);
        names
            .entry(f.name.trim().to_lowercase())
            .or_default()
            .push(row as u32);
    }
    while bounds.len() > 1 {
        let mut upper = Vec::new();
        for group in bounds.chunks(FAN) {
            let mut b = group[0];
            for r in group {
                for i in 0..2 {
                    b[i] = b[i].min(r[i]);
                    b[i + 2] = b[i + 2].max(r[i + 2]);
                }
            }
            for c in b {
                put(&mut bytes, c as u32)
            }
            upper.push(b)
        }
        bounds = upper;
    }
    let postings = bytes.len() as u32;
    let mut flat = Vec::new();
    let mut trie = vec![Node::default()];
    for (name, rows) in &names {
        if cancelled() {
            return Err("Index cancelled".into());
        }
        put(&mut bytes, flat.len() as u32);
        flat.extend_from_slice(rows);
        let mut n = 0;
        for byte in name.as_bytes() {
            let child = trie[n].children.get(byte).copied().unwrap_or_else(|| {
                let child = trie.len();
                trie.push(Node::default());
                trie[n].children.insert(*byte, child);
                child
            });
            n = child
        }
        trie[n].end = true;
    }
    put(&mut bytes, flat.len() as u32);
    for row in flat {
        put(&mut bytes, row)
    }
    let states = bytes.len() as u32;
    let (root, _) = state(&trie, 0, &mut BTreeMap::new(), &mut bytes);
    for (i, v) in [
        features.len() as u32,
        names.len() as u32,
        postings,
        states,
        root,
    ]
    .into_iter()
    .enumerate()
    {
        bytes[8 + i * 4..12 + i * 4].copy_from_slice(&v.to_le_bytes())
    }
    Ok(bytes)
}
pub struct City {
    bytes: memmap2::Mmap,
    n: usize,
    names: usize,
    post: usize,
    states: usize,
    root: usize,
    levels: Vec<(usize, usize)>,
}
impl City {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| e.to_string())?;
        if file.metadata().map_err(|e| e.to_string())?.len() > 256 << 20 {
            return Err("Index exceeds size limit".into());
        }
        // Files are published under new names; mappings are read only.
        let bytes = unsafe { memmap2::Mmap::map(&file) }.map_err(|e| e.to_string())?;
        if bytes.get(..8) != Some(MAGIC.as_slice()) {
            return Err("Unrecognized city index".into());
        }
        let n = word(&bytes, 8)? as usize;
        let names = word(&bytes, 12)? as usize;
        let post = word(&bytes, 16)? as usize;
        let states = word(&bytes, 20)? as usize;
        let root = word(&bytes, 24)? as usize;
        if n > 250_000 || names > n {
            return Err("Invalid feature count".into());
        }
        let mut levels = vec![(HEADER, n)];
        let (mut pos, mut count) = (HEADER + 12 * n, n);
        while count > 1 {
            count = count.div_ceil(FAN);
            levels.push((pos, count));
            pos += 16 * count
        }
        if post != pos
            || states != post + 4 * (names + 1 + n)
            || root < states
            || root.checked_add(7).is_none_or(|r| r > bytes.len())
        {
            return Err("Invalid index sections".into());
        }
        Ok(Self {
            bytes,
            n,
            names,
            post,
            states,
            root,
            levels,
        })
    }
    pub fn len(&self) -> usize {
        self.n
    }
    pub fn is_empty(&self) -> bool {
        self.n == 0
    }
    fn hit(&self, i: usize) -> Result<Hit, String> {
        if i >= self.n {
            return Err("Invalid feature posting".into());
        }
        let p = HEADER + i * 12;
        Ok(Hit {
            id: word(&self.bytes, p)?,
            xy: [
                word(&self.bytes, p + 4)? as i32,
                word(&self.bytes, p + 8)? as i32,
            ],
        })
    }
    /// Materialize the table only for a local revision. Names in the compact
    /// automaton are already case-folded. Each posting must name one unique row.
    pub fn features(&self) -> Result<Vec<Feature>, String> {
        let mut stack = vec![(self.root, Vec::new())];
        let mut rows = Vec::with_capacity(self.n);
        let mut rank = 0;
        let mut visited = 0;
        while let Some((at, name)) = stack.pop() {
            visited += 1;
            if visited > 1 + self.names * 96
                || at < self.states
                || at + 7 > self.bytes.len()
                || name.len() > 96
            {
                return Err("Invalid city name tree".into());
            }
            if self.bytes[at + 4] != 0 {
                if rank >= self.names {
                    return Err("Excess city names".into());
                }
                let key = String::from_utf8(name.clone()).map_err(|e| e.to_string())?;
                let start = word(&self.bytes, self.post + 4 * rank)? as usize;
                let end = word(&self.bytes, self.post + 4 * (rank + 1))? as usize;
                if start != rows.len() || end > self.n || start >= end {
                    return Err("Invalid posting span".into());
                }
                for j in start..end {
                    let h = self
                        .hit(word(&self.bytes, self.post + 4 * (self.names + 1 + j))? as usize)?;
                    rows.push(Feature {
                        id: h.id,
                        xy: h.xy,
                        name: key.clone(),
                    });
                }
                rank += 1;
            }
            let count = u16::from_le_bytes([self.bytes[at + 5], self.bytes[at + 6]]) as usize;
            if count > 256 || stack.len() > 24576 {
                return Err("Invalid name fanout".into());
            }
            for j in (0..count).rev() {
                let p = at + 7 + 5 * j;
                let to = word(&self.bytes, p + 1)? as usize;
                if to >= at {
                    return Err("Invalid name transition".into());
                }
                let mut child = name.clone();
                child.push(self.bytes[p]);
                stack.push((to, child));
            }
        }
        if rank != self.names || rows.len() != self.n {
            return Err("Incomplete city table".into());
        }
        Ok(rows)
    }

    /// Render a table row by stable id from exactly the same revision as the searches.
    pub fn by_id(&self, id: u32) -> Result<Option<Hit>, String> {
        for i in 0..self.n {
            if word(&self.bytes, HEADER + 12 * i)? == id {
                return self.hit(i).map(Some);
            }
        }
        Ok(None)
    }

    pub fn prefix(&self, text: &str, limit: usize) -> Result<Vec<Hit>, String> {
        let mut at = self.root;
        let mut rank = 0usize;
        for c in text.trim().to_lowercase().bytes() {
            rank += usize::from(self.bytes[at + 4] != 0);
            let n = u16::from_le_bytes(self.bytes[at + 5..at + 7].try_into().unwrap()) as usize;
            let mut found = None;
            for j in 0..n {
                let p = at + 7 + 5 * j;
                let edge = *self.bytes.get(p).ok_or("Truncated edge")?;
                let to = word(&self.bytes, p + 1)? as usize;
                if to < self.states || to + 7 > at {
                    return Err("Invalid name automaton".into());
                }
                if edge == c {
                    found = Some(to);
                    break;
                }
                if edge > c {
                    break;
                }
                rank = rank
                    .checked_add(word(&self.bytes, to)? as usize)
                    .ok_or("Invalid rank")?;
            }
            let Some(next) = found else {
                return Ok(Vec::new());
            };
            at = next;
        }
        let end = rank
            .checked_add(word(&self.bytes, at)? as usize)
            .filter(|v| *v <= self.names)
            .ok_or("Invalid name range")?;
        let first = word(&self.bytes, self.post + 4 * rank)? as usize;
        let stop = word(&self.bytes, self.post + 4 * end)? as usize;
        if stop > self.n || first > stop {
            return Err("Invalid postings".into());
        }
        (first..stop)
            .take(limit.min(256))
            .map(|j| self.hit(word(&self.bytes, self.post + 4 * (self.names + 1 + j))? as usize))
            .collect()
    }
    pub fn region(&self, min: [i32; 2], max: [i32; 2], limit: usize) -> Result<Vec<Hit>, String> {
        let mut out = Vec::new();
        if self.n == 0 {
            return Ok(out);
        }
        let mut stack = vec![(self.levels.len() - 1, 0usize)];
        while let Some((level, i)) = stack.pop() {
            if out.len() >= limit.min(256) {
                break;
            }
            if level == 0 {
                let h = self.hit(i)?;
                if (0..2).all(|k| h.xy[k] >= min[k] && h.xy[k] <= max[k]) {
                    out.push(h)
                }
                continue;
            }
            let at = self.levels[level].0 + 16 * i;
            let b = [
                word(&self.bytes, at)? as i32,
                word(&self.bytes, at + 4)? as i32,
                word(&self.bytes, at + 8)? as i32,
                word(&self.bytes, at + 12)? as i32,
            ];
            if (0..2).any(|k| b[k] > max[k] || b[k + 2] < min[k]) {
                continue;
            }
            for child in (i * FAN..((i + 1) * FAN).min(self.levels[level - 1].1)).rev() {
                stack.push((level - 1, child))
            }
        }
        Ok(out)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_city_queries_names_and_boxes() {
        let rows = (0..100_000)
            .map(|id| Feature {
                id,
                name: format!("Lane {id:05}"),
                xy: [id as i32, 4],
            })
            .collect();
        let bytes = encode(rows, || false).unwrap();
        assert!(bytes.len() < 3_200_000);
        let scratch = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(scratch.path(), bytes).unwrap();
        let city = City::open(scratch.path()).unwrap();
        assert_eq!(
            city.prefix("LANE 00017", 8).unwrap(),
            city.region([17, 4], [17, 4], 8).unwrap()
        );
        assert_eq!(city.prefix("Lane 123", 7).unwrap().len(), 7);
    }
}
