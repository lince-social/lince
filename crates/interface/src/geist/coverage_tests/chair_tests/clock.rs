use super::*;
use nucleus::execution::Execution;
use std::f64::consts::{PI, TAU};

fn close(a: f64, b: f64) {
    assert!((a-b).abs() <= 1e-6, "{a} differs from {b}");
}

pub(super) fn trajectory(trace: &Value) -> String {
    let comparison = &trace["effects"][0]["outcome"]["comparison"];
    let motion = &comparison["motion"]["motions"][0];
    assert_eq!(motion["accepted"],3);
    assert_eq!(motion["cancelled"],0);
    close(motion["accumulated_turn_rad"].as_f64().unwrap(), TAU);
    let samples = samples(comparison,600,20_000_000);
    let path = [[0.,0.], [2.,0.], [0.,2.], [0.,0.]];
    for pair in samples {
        let sample = &pair[0];
        let seconds = sample["at_ns"].as_u64().unwrap() as f64 / 1e9;
        let leg = ((seconds/4.) as usize).min(2);
        let t = seconds/4. - leg as f64;
        for axis in 0..2 {
            close(sample["xyz_m"][axis].as_f64().unwrap(),
                path[leg][axis]*(1.-t)+path[leg+1][axis]*t);
        }
        close(sample["xyz_m"][2].as_f64().unwrap(),1.);
        let angle=seconds*TAU/12.;
        close(sample["forward"][0].as_f64().unwrap(),angle.cos());
        close(sample["forward"][1].as_f64().unwrap(),angle.sin());
    }
    // Two displays sample the same sealed clock. Unwrap the measured
    // orientation, including the turn crossing -pi, before comparing.
    for hz in [30u64, 120] {
        let (mut yaw, mut prior, mut read) = (0., 0., 0);
        for frame in 0..=12*hz {
            let at = frame * 1_000_000_000 / hz;
            // Match playback's latest completed sample, never a future pose.
            let pair = &samples[samples.partition_point(|p|p[0]["at_ns"].as_u64().unwrap()<=at)-1];
            let sample = &pair[0];
            let shown = sample["at_ns"].as_u64().unwrap();
            assert!(at-shown < 100_000_000);
            let f = &sample["forward"];
            let angle = f[1].as_f64().unwrap().atan2(f[0].as_f64().unwrap());
            yaw += (angle - prior + PI).rem_euclid(TAU) - PI;
            prior = angle;
            close(yaw,shown as f64 * TAU / 12e9);
            if at % 2_000_000_000 != 0 { continue; }
            read += 1;
        }
        assert_eq!(read,7);
        close(yaw,TAU);
    }
    nucleus::json::sha256_hex(&samples).unwrap()
}

pub(super) async fn schedule(f: &mut Fixture, action: &Call, expected: &str, late: NativeEvent) {
    let start = chrono::Utc::now().timestamp_millis();
    let clock = Execution::new([23;32], start).unwrap();
    clock.scope(async {
        let anchor = start + 12_000;
        ::store::frequency::create(&f.engine.store.pool, ::store::frequency::NewFrequency {
            slug:"path", head:"Repeat the private path", request_id:"private-frequency",
            every:nucleus::karma::CadenceStep {seconds:12,..Default::default()},
            anchor_at:chrono::DateTime::from_timestamp_millis(anchor).unwrap(),
            actor_uid:None,
        }, clock.now()).await.unwrap();
        let binding = f.link(action,"freq(@path)","always").await;
        for item in [2,3] { f.stage.w().remove_item(item); }
        f.stage.pump();
        let stale = f.deliver(late).await;
        assert!(stale[0]["refused"].is_string());
        let inspect = f.ok(json!({"do":"inspect","binding":binding})).await;
        assert!(inspect["draft"]["wake"].is_null());
        assert_eq!(inspect["draft"]["runtime"],"rule");
        f.engine.advance_karma_time(clock.now()).await.unwrap();
        assert!(f.engine.run_due_effects().await.unwrap().is_empty());
        let mut receipts = std::collections::BTreeSet::new();
        let mut occurrences = std::collections::BTreeSet::new();
        let mut previous_end = 0;
        for offset in [0i64,12,24] {
            clock.set_time(anchor + offset*1000).unwrap();
            f.engine.advance_karma_time(clock.now()).await.unwrap();
            let trace = f.consequence(&binding,action).await;
            assert!(receipts.insert(trace["ticket"].as_str().unwrap().to_owned()));
            assert_eq!(trajectory(&trace), expected);
            // The first accepted occurrence maps to simulation zero.
            let source = trace["issued_at_ms"].as_i64().unwrap() - anchor;
            let simulation_ns = source * 1_000_000;
            assert!(occurrences.insert(trace["event"]["occurrence"].as_str().unwrap().to_owned()));
            assert_eq!(simulation_ns,offset*1_000_000_000);
            assert_eq!(simulation_ns,previous_end);
            let samples = trace["effects"][0]["outcome"]["comparison"]["samples"].as_array().unwrap();
            previous_end = simulation_ns + samples.last().unwrap()[0]["at_ns"].as_i64().unwrap();
            f.engine.advance_karma_time(clock.now()).await.unwrap();
            assert!(f.engine.run_due_effects().await.unwrap().is_empty());
            f.discard(&trace).await;
        }
        assert_eq!(receipts.len(),3);
        assert_eq!(previous_end,36_000_000_000);
        f.ok(json!({"do":"change","change":"pause","binding":binding})).await;
        clock.set_time(anchor+36_000).unwrap();
        f.engine.advance_karma_time(clock.now()).await.unwrap();
        let skipped = pump(&mut f.stage, f.engine.run_due_effects()).await.unwrap();
        assert!(skipped.iter().all(|outcome| !outcome.ok));
        f.ok(json!({"do":"change","change":"resume","binding":binding})).await;
        assert!(f.engine.run_due_effects().await.unwrap().is_empty());
        let history = f.ok(json!({"do":"history","binding":binding})).await;
        assert_eq!(history.as_array().unwrap().iter().filter(|t|t["status"]=="committed").count(),3);
    }).await;
}
