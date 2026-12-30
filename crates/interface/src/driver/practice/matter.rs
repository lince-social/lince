use super::*;
use lince_specimen::properties::elastic::Stiffness;

#[derive(Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Sample {
    angle: u8,
    isotropic: bool,
    heavy: bool,
    pinned: Option<(u8, bool, bool)>,
    tick: u8,
    relaxed: bool,
    reaction: bool,
    quenched: bool,
    skin: bool,
    heated: bool,
    release: bool,
    split: bool,
    short: bool,
    thin: bool,
}

pub(super) fn modulus(angle: u8, isotropic: bool) -> f64 {
    let (s, c) = (angle as f64).to_radians().sin_cos();
    let material = if isotropic {
        Stiffness::cubic(100., 40., 30., "GPa")
    } else {
        Stiffness::cubic(165.7, 63.9, 79.6, "GPa")
    }
    .unwrap();
    let mut compliance = material
        .rotate([[c, -s, 0.], [s, c, 0.], [0., 0., 1.]])
        .unwrap()
        .kelvin_pa();
    let mut eps = [1., 0., 0., 0., 0., 0.];
    for j in 0..6 {
        let pivot = compliance[j][j];
        for x in &mut compliance[j] {
            *x /= pivot;
        }
        eps[j] /= pivot;
        for i in 0..6 {
            if i == j {
                continue;
            }
            let factor = compliance[i][j];
            for k in j..6 {
                compliance[i][k] -= factor * compliance[j][k];
            }
            eps[i] -= factor * eps[j];
        }
    }
    1. / eps[0]
}
pub(super) fn deflection(angle: u8, iso: bool, load: f64) -> f64 {
    let i = 0.02 * 0.004_f64.powi(3) / 12.;
    load * 0.2_f64.powi(3) / (3. * modulus(angle, iso) * i) * 1000.
}
impl Sample {
    fn beam(&self, u: &mut Screen<Self>) {
        let theta = self.angle % 180;
        let load = if self.heavy { 20. } else { 10. };
        let disp = deflection(theta, self.isotropic, load);
        let original = deflection(0, self.isotropic, load);
        u.group("Crystal about Z");
        u.button("Rotate 45°", |s| {
            s.angle = ((s.angle as u16 + 45) % 180) as u8
        });
        u.button("Original axis", |s| s.angle = 0);
        u.button(
            if self.isotropic {
                "Use silicon"
            } else {
                "Isotropic control"
            },
            |s| s.isotropic = !s.isotropic,
        );
        u.group("Cantilever");
        u.button(if self.heavy { "Load 10 N" } else { "Load 20 N" }, |s| {
            s.heavy = !s.heavy
        });
        u.button("Pin result", |s| {
            s.pinned = Some((s.angle, s.isotropic, s.heavy))
        });
        let compare = match self.pinned {
            None => "Pin a reading, rotate, then change only the load.".into(),
            Some((deg, iso, h)) => {
                let m = deflection(deg, iso, if h { 20. } else { 10. });
                let mark = if h != self.heavy {
                    "Unmatched load"
                } else if iso != self.isotropic {
                    "Different material"
                } else {
                    "Matched load"
                };
                format!(
                    "{mark}   ·   Pinned {}-{deg}-{}   ·   {m:.3} mm",
                    if iso { "ISO" } else { "Si" },
                    if h { 20 } else { 10 }
                )
            }
        };
        u.hint("Fixed root. Length 200 mm, width 20 mm, thickness 4 mm. Vertical tip force. Uniform section, small deflections and no plasticity.");
        u.tool("Periodic crystal cell");
        u.tool("Oriented elastic properties");
        let mut a = Art::new();
        a.text(
            18.,
            27.,
            if self.isotropic {
                "ISO   /   100 · 40 · 30 GPa"
            } else {
                "Si   /   165.7 · 63.9 · 79.6 GPa"
            },
            MINT,
            16,
        );
        a.raw(&format!(r#"<g transform="rotate({theta} 98 106)">"#));
        for k in 0..4 {
            let t = k as f64 * 32.;
            a.line(50. + t, 58., 50. + t, 154., SKY, 1.8);
            a.line(50., 58. + t, 146., 58. + t, SKY, 1.8);
            for j in 0..4 {
                a.circle(
                    50. + t,
                    58. + j as f64 * 32.,
                    6.,
                    if j == k { GOLD } else { MINT },
                );
            }
        }
        a.raw("</g>");
        a.text(
            210.,
            72.,
            &format!(
                "{theta}°    /    E(x) = {:.2} GPa",
                modulus(theta, self.isotropic) * 1e-9
            ),
            WHITE,
            21,
        );
        a.label(210., 106., "Zero degrees");
        a.bar(321., 94., 228., 13., original / 7., DIM);
        a.label(210., 137., "Current");
        a.bar(321., 125., 228., 13., disp / 7., MINT);
        a.rect(22., 180., 29., 102., PANEL);
        for (v, c, w) in [(original, DIM, 3.), (disp, MINT, 9.)] {
            let mut d = "M51 204".to_string();
            for i in 1..51 {
                let r = i as f64 / 50.;
                d.push_str(&format!(
                    " L{} {}",
                    51. + r * 523.,
                    204. + v * 13. * r * r * (3. - r) / 2.
                ));
            }
            a.path(&d, "none", c, w);
        }
        let y = 194. + disp * 13.;
        a.line(574., 152., 574., y, GOLD, 3.);
        a.path(&format!("M564 {}l10 12 10 -12", y - 12.), "none", GOLD, 3.);
        a.text(552., 141., &format!("{load} N"), GOLD, 16);
        a.label(
            20.,
            303.,
            "Fixed    /    200 mm          Vertical displacement exaggerated",
        );
        u.chart("Orientation    /    Tip displacement",a,"Beam result",format!("{theta}°   ·   {load} N   ·   {disp:.3} mm   ·   Change {:+.3} mm\n{compare}",disp-original),"Reference constants C11, C12, C44 in GPa. Axial compliance comes from Lince’s rotated Kelvin tensor. Grey shows the 0° beam at equal load.");
    }
    fn sample(&self, u: &mut Screen<Self>) {
        let t = self.tick.min(100) as f64 * 0.05;
        let separation = if self.relaxed {
            2_f64.powf(1. / 6.)
        } else {
            1.5
        };
        let v = 4. * (separation.powi(-12) - separation.powi(-6));
        let left = if self.reaction {
            (1000. * (-t).exp()).round()
        } else {
            1000.
        };
        u.group("Two particles");
        u.button(
            if self.relaxed {
                "Stretch pair"
            } else {
                "Relax pair"
            },
            |s| s.relaxed = !s.relaxed,
        );
        u.hint(&format!(
            "Lennard-Jones potential\nr = {separation:.4} σ    ·    U = {v:.4} ε"
        ));
        u.group("Tracer A → B");
        u.button("Start reaction", |s| {
            s.reaction = true;
            s.tick = 0
        });
        u.hint("Scrub the first-order reaction in steps of 0.05 s. The closed sample starts with 1,000 A tracers. Rate constant 1/s.");
        for name in [
            "laboratory.hydrogen_orbital",
            "laboratory.lj_minimum",
            "laboratory.lj_motion",
            "laboratory.conformation_score",
            "laboratory.reaction_crossing",
            "laboratory.phase_exchange",
        ] {
            u.tool(name);
        }
        let mut a = Art::new();
        for j in 0..2 {
            let x = 140. + j as f64 * separation * 190.;
            for i in (1..8).rev() {
                a.circle(
                    x,
                    92.,
                    i as f64 * 9.,
                    [
                        "", MINT, "#269e98", "#1d716e", "#235564", "#193d52", "#182f43", "#14283b",
                    ][i],
                );
            }
            a.circle(x, 92., 12., WHITE);
        }
        a.line(140., 160., 140. + separation * 190., 160., GOLD, 2.);
        a.label(20., 193., "A    /    unconverted");
        a.label(384., 193., "B    /    converted");
        a.rect(20., 207., 610., 46., GOLD);
        a.rect(20., 207., 610. * left / 1000., 46., MINT);
        a.text(
            20.,
            291.,
            &format!(
                "t = {t:.2} s      ·      A = {left}      ·      B = {}      ·      sum = 1000",
                1000. - left
            ),
            WHITE,
            18,
        );
        u.chart("Pair energy    /    Tracer balance",a,"Mass balance",format!("A {left}   ·   B {}   ·   Total 1000   ·   Residual 0",1000.-left),"The particle pair and the reaction are independent reference models. Open the orbital, conformation and phase tools for other length scales.");
    }
    fn stress(&self, u: &mut Screen<Self>) {
        u.group("Three equal layers");
        u.button("Swap layup", |s| s.skin = !s.skin);
        u.button("Open interface", |s| s.split = !s.split);
        u.group("Thermal cycle");
        u.button("Heat to 180 °C", |s| {
            s.heated = true;
            s.release = false;
            s.tick = 0
        });
        u.button("Release", |s| s.release = true);
        u.button(if self.quenched { "Air cool" } else { "Quench" }, |s| {
            s.quenched = !s.quenched
        });
        for n in [
            "Laminate layup",
            "Steady heat flow",
            "Thermal history",
            "science.cohesive_opening",
        ] {
            u.tool(n);
        }
        let (outer, core) = if self.skin { (180., 35.) } else { (35., 180.) };
        let de = if self.split {
            (2. * outer + core) / 27.
        } else {
            (26. * outer + core) / 27.
        };
        let temp = |i: f64, q: bool| {
            if self.heated {
                20. + 160. * (-i / if q { 14. } else { 55. }).exp()
            } else {
                20.
            }
        };
        let current = temp(self.tick as f64, self.quenched);
        let length = if self.release {
            (current - 20.) * 12e-6 * 200.
        } else {
            0.
        };
        let mut a = Art::new();
        a.label(19., 28., "SKINS     /     180 GPa gold, 35 GPa teal");
        for (j, e) in [outer, core, outer].iter().enumerate() {
            let y = 50. + (if self.split { 38. } else { 24. }) * j as f64;
            a.rect(
                45.,
                y,
                540. + length * 80.,
                21.,
                if *e > 100. { GOLD } else { MINT },
            );
        }
        for (q, c) in [(false, GOLD), (true, SKY)] {
            let mut d = "M40 171".to_string();
            for i in 0..=100 {
                d.push_str(&format!(
                    " L{} {}",
                    40. + i as f64 * 5.6,
                    285. - (temp(i as f64, q) - 20.) * 0.71
                ));
            }
            a.path(&d, "none", c, if q == self.quenched { 3.5 } else { 1. });
        }
        let x = 40. + self.tick.min(100) as f64 * 5.6;
        a.line(x, 170., x, 287., WHITE, 1.);
        a.label(
            43.,
            306.,
            "Air cool    /    Quench                     0–100 seconds",
        );
        u.chart("Heat and release    /    Layers",a,"Layup",format!("Equivalent bending modulus {de:.2} GPa   ·   {current:.1} °C\nFree growth {length:.3} mm   ·   {}",if self.split{"Delaminated"}else{"Bonded"}),"Three equal plies. An open interface removes composite action. Lumped cooling toward 20 °C and linear expansion at 12 µm/m·K.");
    }
    fn duct(&self, u: &mut Screen<Self>) {
        let l = if self.short { 0.5 } else { 1. };
        let r = if self.thin { 0.01 } else { 0.02 };
        let hz = 343. / (2. * l);
        let speed = 0.0001 / (std::f64::consts::PI * r * r);
        u.group("Open duct");
        u.button("Change length", |s| s.short = !s.short);
        u.button("Change bore", |s| s.thin = !s.thin);
        u.hint("Keep the volume flow at 0.10 L/s. Change the length to move the first mode. Change the bore to compare the mean air speed.");
        for n in [
            "science.acoustic_duct",
            "science.laminar_channel",
            "Photon transmission in water",
            "Decay inventory",
        ] {
            u.tool(n);
        }
        let mut a = Art::new();
        let len = 520. * l;
        a.rect(60., 160. - r * 3000., len, r * 6000., PANEL);
        for i in 0..=60 {
            let x = 60. + len * i as f64 / 60.;
            let amp = 0.85 * r * 3000. * (std::f64::consts::PI * i as f64 / 60.).sin();
            a.line(x, 160. - amp, x, 160. + amp, SKY, 2.);
        }
        a.label(57., 54., "Open ends   /   pressure nodes");
        a.label(
            58.,
            270.,
            "Speed of sound   343 m/s     ·     no end correction",
        );
        u.chart("Duct    /    Equal flow",a,"Duct flow",format!("Length {l:.2} m   ·   Bore {:.0} mm   ·   {speed:.3} m/s   ·   {hz:.1} Hz",r*2000.),"Air at room temperature. Mode shape is normalized. Flow and pressure response use separate models.");
    }
}
impl Lesson for Sample {
    const NAME: &'static str = "Matter";
    const TABS: &'static [&'static str] = &["Beam", "Particles", "Stress", "Duct"];
    fn clock(&self, page: usize) -> Option<Clock> {
        matches!(page, 1 | 2).then_some(Clock {
            label: "Sample",
            first: 0,
            last: 100,
            tick: self.tick.min(100) as u16,
            ms: 100,
        })
    }
    fn seek(&mut self, _: usize, t: u16) {
        self.tick = t.min(100) as u8;
    }
    fn show(&self, u: &mut Screen<Self>) {
        match u.page {
            0 => self.beam(u),
            1 => self.sample(u),
            2 => self.stress(u),
            _ => self.duct(u),
        }
    }
}
#[test]
fn orientation_and_control() {
    let mm = |a, i| deflection(a, i, 10.);
    assert!(mm(45, false) < mm(0, false));
    assert!((mm(45, true) - mm(0, true)).abs() < 1e-9);
    assert!((mm(0, false) - mm(90, false)).abs() < 1e-9);
}
