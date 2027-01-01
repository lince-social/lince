use super::{Frame, Lynx, Model, Skeleton, Style, gait};

impl Frame {
    pub fn resting(lying: bool) -> Self {
        let mut frame = Lynx::default().view();
        frame.scene.show_objects = false;
        frame.scene.sample = gait::Sample {
            frame: if lying { 261. } else { 375. },
            ..Default::default()
        };
        frame.scene.gaze = if lying { 0.16 } else { 0.47 };
        frame.yaw = if lying { -0.85 } else { -0.38 };
        frame
    }

    pub fn jump_phase(phase: f32, side: bool, ghost: bool) -> Self {
        let mut frame = Lynx::default().view();
        let m = Model::get();
        let [start, end] = [m.score.starts[3], m.score.starts[4]];
        let t = if phase.is_finite() {
            phase.clamp(0., 1.)
        } else {
            0.
        };
        frame.scene.show_objects = false;
        frame.scene.sample = gait::Sample {
            frame: start as f32 + t * (end - start - 1) as f32,
            ..Default::default()
        };
        frame.yaw = if side { -1.57 } else { -0.78 };
        frame.style = if ghost { Style::Ghost } else { Style::White };
        frame
    }
    pub fn paw_centres(&self) -> [[f32; 3]; 4] {
        let m = Model::get();
        let mut pose = Skeleton::default();
        pose.perform(m, self.scene.sample, self.scene.gaze, self.scene.blink);
        std::array::from_fn(|i| {
            let x = if i % 2 == 0 { 0.084 } else { -0.084 };
            let y = if i < 2 { -0.3 } else { 0.314 };
            let [a, b, z] =
                pose.joints[m.paws[i]].map(|[u, v, w, d]| x * u + y * v + 0.045 * w + d);
            let [x, y] = gait::add(
                self.scene.position,
                gait::rotate([a, b], self.scene.heading),
            );
            [x, y, z]
        })
    }
}
