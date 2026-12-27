use nucleus::{
    canvas::{Component, Geometry, Mutation, Placement, Request, Response, Snapshot, State},
    component::ComponentState,
};
use std::time::Instant;

#[test]
#[ignore = "paired optimized measurement with the same workload on main"]
fn workspace_receipts() {
    for count in [10, 100, 1000, 10000] {
        let snapshot = Snapshot {
            revision: 0,
            active_workspace: 1,
            workspaces: vec![
                serde_json::from_str(
                    r#"{"id":1,"name":"Desk","center":[0,0],"zoom":1,"view":null}"#,
                )
                .unwrap(),
            ],
            next_offset: None,
            placements: (0..count)
                .map(|i| Placement {
                    id: nucleus::new_uid("placement"),
                    workspace: 1,
                    component: Component::Builtin {
                        state: ComponentState::Text {
                            text: format!("Note {i}"),
                        },
                    },
                    geometry: Geometry {
                        position: [(i % 100) as f64 * 180., (i / 100) as f64 * 80.],
                        size: [160., 60.],
                    },
                    selected: false,
                    group: None,
                    metadata: Default::default(),
                })
                .collect(),
        };
        let mut state = State::new(snapshot, Vec::new()).unwrap();
        let id = state.snapshot.placements[count / 2].id.clone();
        let mut timings = Vec::new();
        for i in 0..136 {
            let request = Request::Mutate {
                request_id: nucleus::new_uid("request"),
                expected_revision: i,
                mutation: Mutation::Move {
                    placement: id.clone(),
                    workspace: 1,
                    position: [i as f64 * 1.25, 31.5],
                },
            };
            let start = Instant::now();
            let response = state.handle(&request).unwrap();
            let ns = start.elapsed().as_nanos();
            assert!(
                matches!(response, Response::Receipt{receipt} if receipt.revision==i+1 && receipt.affected_placements.as_slice()==std::slice::from_ref(&id))
            );
            if i >= 16 {
                timings.push(ns);
            }
        }
        timings.sort_unstable();
        println!(
            "WORKSPACE receipt {count} {} {}",
            timings[113], timings[118]
        );
    }
}
