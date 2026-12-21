use super::*;
use crate::driver::ailuros_project::sample_archive;
use lince_ailuros_package::{Limits, read::Archive};
use lince_ailuros_project::units;
use lince_mixed_signal::hdl::capture;
use lince_scene::doc::Pose;

fn apply(s: &mut Session, change: Edit) {
    let p = s.preview(&change).unwrap();
    s.apply(p).unwrap();
}

#[test]
fn measured_pixels_pin_the_fitted_host_and_locate_a_lost_carry_in_the_vcd() {
    let home = tempfile::tempdir().unwrap();
    let path = sample_archive::pixels::place(home.path()).unwrap();
    let mut file = Archive::open_path(&path).unwrap();
    let (mut s, _) = Session::open(&mut file, Limits::DEFAULT).unwrap();
    let slot = s.scene().installed_at("PX-03").unwrap();
    let spec = Spec {
        run: "pixels".into(),
        host: "PX-03".into(),
        module: "camera".into(),
        slot: slot.to_string(),
        source: "logic/wrap.sv".into(),
        top: "correct_pixel".into(),
        ports: names("pixel,bias,result").unwrap(),
        pins: names("sample,offset,corrected").unwrap(),
        mode: "measured".into(),
        tolerance: 0,
        boundary: "whole module".into(),
    };
    let k = Key::new("logic", "wrapped").unwrap();
    apply(&mut s, k.edit(&spec).unwrap());
    let job = Native.prepare(&s, k.clone(), spec.clone()).unwrap();
    job().unwrap().stage(&mut s).unwrap();
    let field = k.result::<Analysis>(&s).unwrap();
    assert!(field.inputs.0.contains_key(&campaign::Run::path("pixels")));
    assert!(field.inputs.0.contains_key(scene::PATH));
    assert_eq!(field.data.report.failed, 2);
    let first = field.data.report.first.as_ref().unwrap();
    assert_eq!((first.index, first.line, first.ns, first.expected), (2, 3, 20, 255));
    assert_eq!(first.observed, "00000100");
    let vcd = "logic/wrapped/native.vcd";
    let wave = capture::read(&s.require_current(vcd).unwrap().bytes, Default::default()).unwrap();
    assert_eq!(wave.tick_fs, 1_000_000);
    for (ns, a, b, result) in [(0, 1, 2, 3), (10, 250, 5, 255), (20, 250, 10, 4), (340, 255, 3, 2)] {
        for (signal, value) in [("pixel", a), ("bias", b), ("result", result)] {
            assert_eq!(wave.at(&format!("correct_pixel.{signal}"), ns).unwrap().number(), Some(value));
        }
    }
    let mut wrong = spec.clone();
    wrong.pins.swap(0, 2);
    assert!(wrong.paths(&s, &mut Inputs::default()).unwrap_err().contains("needs a whole-number in"));
    wrong = spec.clone();
    wrong.run = "consumption".into();
    assert!(wrong.vectors(&s).unwrap_err().contains("pair8"));
    wrong = spec.clone();
    wrong.host = "other".into();
    assert!(wrong.paths(&s, &mut Inputs::default()).unwrap_err().contains("Fit unit other"));
    assert_eq!(s.scene().installed_at("PX-03"), Some(slot));
    let mut moved = Pose::IDENTITY;
    moved.at.offset[0] = 0.002;
    let ops = units::calibrate(s.scene(), slot, moved).unwrap();
    apply(&mut s, Edit::Scene(ops));
    assert!(s.require_current(vcd).is_err());
    assert!(k.result::<Analysis>(&s).is_err());
    assert!(spec.paths(&s, &mut Inputs::default()).unwrap_err().contains("changed after revision"));
    assert!(Native.prepare(&s, k, spec).is_err());
    assert_eq!(s.scene().installed_at("PX-03"), Some(slot));
}
