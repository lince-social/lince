//! A value and its tangent along one covariance factor. Evaluating each factor
//! yields the first-order standard uncertainty without numerical differencing.
use std::ops::{Add, Div, Mul, Sub};
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Jet {
    pub v: f64,
    pub d: f64,
}
impl Jet {
    pub fn new(v: f64, d: f64) -> Self {
        Self { v, d }
    }
}
impl Add for Jet {
    type Output = Self;
    fn add(self, r: Self) -> Self {
        Self::new(self.v + r.v, self.d + r.d)
    }
}
impl Sub for Jet {
    type Output = Self;
    fn sub(self, r: Self) -> Self {
        Self::new(self.v - r.v, self.d - r.d)
    }
}
impl Mul for Jet {
    type Output = Self;
    fn mul(self, r: Self) -> Self {
        Self::new(self.v * r.v, self.v * r.d + self.d * r.v)
    }
}
impl Div for Jet {
    type Output = Self;
    fn div(self, r: Self) -> Self {
        let v = self.v / r.v;
        Self::new(v, (self.d - v * r.d) / r.v)
    }
}
impl Mul<f64> for Jet {
    type Output = Self;
    fn mul(self, r: f64) -> Self {
        Self::new(self.v * r, self.d * r)
    }
}
