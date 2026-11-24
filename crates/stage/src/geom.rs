//! Small geometry types shared by the scene, the shell and the hosts.

/// Axis-aligned rectangle in `f32`, min/max form. Used for item-local bounds.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Rect {
    pub const EMPTY: Rect = Rect { x0: f32::MAX, y0: f32::MAX, x1: f32::MIN, y1: f32::MIN };

    #[inline]
    pub fn from_xywh(x: f32, y: f32, w: f32, h: f32) -> Self {
        Rect { x0: x, y0: y, x1: x + w, y1: y + h }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }

    #[inline]
    pub fn union(&self, o: &Rect) -> Rect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        Rect { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }

    #[inline]
    pub fn width(&self) -> f32 {
        self.x1 - self.x0
    }

    #[inline]
    pub fn height(&self) -> f32 {
        self.y1 - self.y0
    }
}

/// Axis-aligned rectangle in world units (`f64`), min/max form.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct DRect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl DRect {
    #[inline]
    pub fn contains_rect(&self, o: &DRect) -> bool {
        o.x0 >= self.x0 && o.y0 >= self.y0 && o.x1 <= self.x1 && o.y1 <= self.y1
    }

    #[inline]
    pub fn intersects(&self, o: &DRect) -> bool {
        o.x1 >= self.x0 && o.x0 <= self.x1 && o.y1 >= self.y0 && o.y0 <= self.y1
    }

    /// Grows the rectangle by `f` times its size on every side.
    #[inline]
    pub fn inflate_frac(&self, f: f64) -> DRect {
        let dx = (self.x1 - self.x0) * f;
        let dy = (self.y1 - self.y0) * f;
        DRect { x0: self.x0 - dx, y0: self.y0 - dy, x1: self.x1 + dx, y1: self.y1 + dy }
    }
}

/// Axis-aligned rectangle in device pixels, half-open: `[x0, x1) × [y0, y1)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct IRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl IRect {
    #[inline]
    pub fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        IRect { x0, y0, x1, y1 }
    }

    #[inline]
    pub fn from_size(w: u32, h: u32) -> Self {
        IRect { x0: 0, y0: 0, x1: w as i32, y1: h as i32 }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }

    #[inline]
    pub fn width(&self) -> i32 {
        (self.x1 - self.x0).max(0)
    }

    #[inline]
    pub fn height(&self) -> i32 {
        (self.y1 - self.y0).max(0)
    }

    #[inline]
    pub fn area(&self) -> i64 {
        self.width() as i64 * self.height() as i64
    }

    #[inline]
    pub fn intersect(&self, o: &IRect) -> IRect {
        IRect { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) }
    }

    #[inline]
    pub fn intersects(&self, o: &IRect) -> bool {
        self.x0 < o.x1 && o.x0 < self.x1 && self.y0 < o.y1 && o.y0 < self.y1
    }

    #[inline]
    pub fn union(&self, o: &IRect) -> IRect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        IRect { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }

    #[inline]
    pub fn contains_rect(&self, o: &IRect) -> bool {
        o.x0 >= self.x0 && o.y0 >= self.y0 && o.x1 <= self.x1 && o.y1 <= self.y1
    }

    #[inline]
    pub fn inflate(&self, d: i32) -> IRect {
        IRect { x0: self.x0 - d, y0: self.y0 - d, x1: self.x1 + d, y1: self.y1 + d }
    }
}

/// Splits a world coordinate into the pair the GPU sees: an integer cell and a small float offset
/// inside it. `CELL` is 64 units (02e §11.2). The split is exact for every `f64` whose cell fits
/// an `i32`.
pub const CELL: f64 = 64.0;

#[inline]
pub fn split_cell(p: f64) -> (i32, f32) {
    let cell = (p / CELL).floor();
    (cell as i32, (p - cell * CELL) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_cell_is_exact_and_in_range() {
        for &p in &[0.0, 63.999, 64.0, -0.001, -64.0, 1.0e7 + 0.125, -3.0e8 - 17.5] {
            let (c, o) = split_cell(p);
            assert!((0.0..64.0).contains(&o), "offset {o} for {p}");
            let back = c as f64 * CELL + o as f64;
            assert!((back - p).abs() < 1e-4, "{p} -> {back}");
        }
    }

    #[test]
    fn irect_ops() {
        let a = IRect::new(0, 0, 10, 10);
        let b = IRect::new(5, 5, 20, 20);
        assert!(a.intersects(&b));
        assert_eq!(a.intersect(&b), IRect::new(5, 5, 10, 10));
        assert_eq!(a.union(&b), IRect::new(0, 0, 20, 20));
        assert!(!a.intersects(&IRect::new(10, 0, 12, 10)));
        assert_eq!(IRect::new(3, 3, 2, 5).area(), 0);
    }
}
