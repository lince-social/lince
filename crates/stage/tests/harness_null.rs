use lince_stage::harness::{NullStageConfig, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};

#[test]
fn null_stage_reports_the_created_view_and_stops() {
    let (stage_ends, _content, _dynamics) = lince_wire::channels().unwrap();
    let (mut stage, _grants, view) = spawn_null(NullStageConfig::default(), stage_ends, |stage| {
        let workspace = stage.add_workspace();
        let view = stage.add_view(0, workspace);
        stage.set_camera(view, [0.0, 0.0], 1.0);
        stage.add_item(
            workspace,
            Pose::flat(0.0, 0.0),
            [100.0, 40.0, 0.0],
            0xFF20_2020,
            Authority::Authored,
        );
        view
    })
    .unwrap();
    let probe = stage.probe(view).unwrap();
    let report = stage.stop().unwrap();
    assert_eq!(probe.view, view);
    assert!(probe.output < report.outputs.len());
}
