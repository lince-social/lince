//! Diagonalize the symmetric inertia about the body's centre. The quaternion
//! turns principal-frame vectors into the chosen study frame.
use lince_scene::doc::{multiply, normalized, rotate};

#[derive(Clone, Copy, Debug)]
pub struct Principal {
    pub inertia: [f64; 3],
    pub rotation: [f64; 4],
}

pub fn principal(tensor: [[f64; 3]; 3]) -> Result<Principal, String> {
    let scale = tensor.iter().flatten().map(|v| v.abs()).fold(0., f64::max);
    if !scale.is_finite() || scale == 0. || tensor.iter().flatten().any(|v| !v.is_finite()) {
        return Err(
            "A finite inertia tensor with positive moments is required for a rigid body".into(),
        );
    }
    for i in 0..3 {
        for j in 0..i {
            if (tensor[i][j] - tensor[j][i]).abs() > scale * 1e-10 {
                return Err("Inertia tensor is not symmetric".into());
            }
        }
    }
    let mut rotation = [0., 0., 0., 1.];
    for _ in 0..32 {
        let axes = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]].map(|v| rotate(rotation, v));
        let rot = axes.map(|v| tensor.map(|row| dot(row, v)));
        let a = axes.map(|v| rot.map(|w| dot(v, w)));
        let mut largest = 0.;
        let mut pair = (0, 1);
        for (i, j) in [(0, 1), (1, 2), (2, 0)] {
            if a[i][j].abs() > largest {
                largest = a[i][j].abs();
                pair = (i, j)
            }
        }
        if largest <= scale * 1e-13 {
            let inertia = [a[0][0], a[1][1], a[2][2]];
            let sum = inertia.iter().sum::<f64>();
            if !sum.is_finite()
                || inertia
                    .iter()
                    .any(|v| *v <= 0. || 2. * v > sum + scale * 1e-10)
            {
                return Err("Principal moments must be positive and satisfy the inertia triangle inequalities".into());
            }
            return Ok(Principal { inertia, rotation });
        }
        let (i, j) = pair;
        let theta = (2. * a[i][j]).atan2(a[i][i] - a[j][j]) * 0.5;
        let mut delta = [0., 0., 0., (theta / 2.).cos()];
        delta[3 - i - j] = (theta / 2.).sin();
        rotation = normalized(multiply(rotation, delta));
    }
    Err("Principal axes did not converge".into())
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn turned_moments_return_to_their_tensor() {
        let tensor = [[3., -1., 0.], [-1., 3., 0.], [0., 0., 5.]];
        let p = principal(tensor).unwrap();
        let basis = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]].map(|x| rotate(p.rotation, x));
        for i in 0..3 {
            for j in 0..3 {
                let got = (0..3)
                    .map(|k| basis[k][i] * basis[k][j] * p.inertia[k])
                    .sum::<f64>();
                assert!((got - tensor[i][j]).abs() < 1e-10)
            }
        }
        assert!(principal([[1., 0., 0.], [0., 1., 0.], [0., 0., 3.]]).is_err());
        assert!(principal([[1., 2., 0.], [0., 1., 0.], [0., 0., 1.]]).is_err());
    }
}
