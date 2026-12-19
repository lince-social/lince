// non-lean-yet

//! `/ailuros/readings` on the receiver's clock (Ailuros 16, "Map device capture times into the
//! receiver's monotonic clock. Bound offset, drift and timestamp error ... On clock reset,
//! missing bounds or sequence reversal mark the observation unusable for control and explain
//! why. Receiving an old frame again leaves its capture time unchanged.").
//!
//! Every reading here goes through the engine's signed endpoint path, under a deterministic
//! execution whose clock the test sets, so the receiver's clock is the test's.

#![cfg(test)]

use engine::{
    Engine,
    actions::Action,
    signal_endpoints::{Reading, Request, hex},
};
use nucleus::execution::Execution;
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use serde_json::{Value, json};
use store::signal_endpoints::Endpoint;

mod support;

/// The test's clock: a whole second plus 250 ms, so the device's whole-second stamp is placed
/// 250 ms before the arrival.
const T0_MS: i64 = 1_900_000_000_250;
const T0_S: i64 = 1_900_000_000;
const MS: u64 = 1_000_000;

fn key() -> SigningKey {
    SigningKey::from_slice(&[41; 32]).unwrap()
}

async fn enroll(engine: &Engine, key: &SigningKey) -> (String, Endpoint) {
    let data = engine
        .act(
            Action::SignalEndpoints {
                request: Request::Save {
                    endpoint: None,
                    expected_revision: None,
                    name: "bench-head".into(),
                    public_key: hex(key.verifying_key().to_encoded_point(true).as_bytes()),
                    signal_slug: "bench-head".into(),
                    enabled: false,
                    cooldown_seconds: 1,
                    minimum: "0".into(),
                    maximum: "4095".into(),
                    expires_at: (nucleus::execution::now() + chrono::Duration::days(1))
                        .to_rfc3339(),
                },
            },
            None,
        )
        .await
        .unwrap()
        .data
        .unwrap();
    let endpoint: Endpoint = serde_json::from_value(
        data["endpoints"]
            .as_array()
            .unwrap()
            .iter()
            .find(|endpoint| endpoint["uid"] == data["saved"])
            .unwrap()
            .clone(),
    )
    .unwrap();
    let data = engine
        .act(
            Action::SignalEndpoints {
                request: Request::SetEnabled {
                    endpoint: endpoint.uid.clone(),
                    expected_revision: endpoint.revision,
                    enabled: true,
                },
            },
            None,
        )
        .await
        .unwrap()
        .data
        .unwrap();
    let enabled: Endpoint = serde_json::from_value(
        data["endpoints"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["uid"] == endpoint.uid)
            .unwrap()
            .clone(),
    )
    .unwrap();
    (data["audience"].as_str().unwrap().into(), enabled)
}

fn reading(audience: &str, endpoint: &Endpoint, sequence: i64, issued_at: i64) -> Reading {
    let mut reading = Reading {
        audience: audience.into(),
        endpoint: endpoint.uid.clone(),
        credential_epoch: endpoint.credential_epoch,
        signal: endpoint.signal_uid.clone(),
        sequence,
        issued_at,
        value: "1365".into(),
        signature: String::new(),
    };
    let signature: Signature = key().sign(&reading.signing_payload().unwrap());
    reading.signature = hex(&signature.to_bytes());
    reading
}

async fn receiver_record(engine: &Engine, fact: &str) -> Value {
    let payload: String = store::sqlx::query_scalar("SELECT payload FROM fact WHERE uid = ?")
        .bind(fact)
        .fetch_one(&engine.store.pool)
        .await
        .unwrap();
    serde_json::from_str::<Value>(&payload).unwrap()["receiver"].clone()
}

#[test]
fn signed_readings_are_placed_on_the_receivers_clock_with_their_bounds() {
    support::run_async_test("ailuros_readings", || async {
        let clock = Execution::new([17; 32], T0_MS).unwrap();
        clock
            .scope(async {
                let mut engine = support::engine().await;
                let (audience, endpoint) = enroll(&engine, &key()).await;

                // A whole-second stamp, arriving 250 ms after it: offset 250 ms, error 500 ms.
                let first = engine
                    .accept_signal_endpoint_reading(reading(&audience, &endpoint, 1, T0_S))
                    .await
                    .unwrap();
                let placed = receiver_record(&engine, &first.fact).await;
                assert_eq!(placed["order"], json!("advanced"));
                assert_eq!(placed["device_ns"], json!(T0_S as u64 * 1_000 * MS));
                // One arrival: the least delay is the only one, so the capture is placed at it.
                assert_eq!(
                    placed["captured_ns"],
                    json!((T0_S as u64 * 1_000 + 250) * MS)
                );
                assert_eq!(placed["offset_ns"], json!(250 * MS));
                assert_eq!(placed["error_ns"], json!(500 * MS));
                assert_eq!(placed["control"], json!(null));
                // The record names the run of the receiver's clock it lies on, and a bench
                // session reads the capture back on that run.
                assert!(placed["clock"].is_string(), "{placed}");
                let latest = engine
                    .ailuros_latest_reading(&endpoint.uid)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    latest.timing.map(|t| (t.monotonic_ns, t.error_ns)),
                    Some(((T0_S as u64 * 1_000 + 250) * MS, 500 * MS))
                );
                assert_eq!(latest.unusable, None);

                // Sent again unchanged: the same fact and the capture recorded for it.
                clock.set_time(T0_MS + 500).unwrap();
                let again = engine
                    .accept_signal_endpoint_reading(reading(&audience, &endpoint, 1, T0_S))
                    .await
                    .unwrap();
                assert_eq!(again.fact, first.fact);
                assert_eq!(receiver_record(&engine, &again.fact).await, placed);

                // The device clock jumps back ten seconds: accepted as a reading, but marked
                // unusable for control, with the reason.
                clock.set_time(T0_MS + 2_000).unwrap();
                let reset = engine
                    .accept_signal_endpoint_reading(reading(&audience, &endpoint, 2, T0_S - 10))
                    .await
                    .unwrap();
                let marked = receiver_record(&engine, &reset.fact).await;
                assert!(
                    marked["control"]
                        .as_str()
                        .unwrap()
                        .contains("device clock went backwards"),
                    "{marked}"
                );

                // The next reading on the new fit is usable again.
                clock.set_time(T0_MS + 4_000).unwrap();
                let next = engine
                    .accept_signal_endpoint_reading(reading(&audience, &endpoint, 3, T0_S - 8))
                    .await
                    .unwrap();
                assert_eq!(receiver_record(&engine, &next.fact).await["control"], json!(null));

                // A lower sequence never reaches the receiver: the endpoint refuses it by name.
                clock.set_time(T0_MS + 6_000).unwrap();
                let refused = engine
                    .accept_signal_endpoint_reading(reading(&audience, &endpoint, 2, T0_S - 6))
                    .await
                    .unwrap_err();
                assert!(format!("{refused:?}").contains("signal_endpoint_replay"));

                // The Cell starts again: its receiver's clock is a new run, which does not
                // continue the one the newest reading was timed on, so that reading keeps no
                // capture time and is unusable for control, with the reason.
                engine.ailuros_receiver = engine::ailuros::receiver::Receiver::default();
                let restarted = engine
                    .ailuros_latest_reading(&endpoint.uid)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(restarted.sequence, 3);
                assert_eq!(restarted.timing, None);
                assert_eq!(
                    restarted.unusable.as_deref(),
                    Some(engine::ailuros::receiver::ANOTHER_RUN)
                );
            })
            .await;
    });
}
