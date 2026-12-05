//! Versioned study descriptors used by the native editor and the existing Laboratory worker.
use serde_json::{Value, json};
pub struct Profile {
    pub worker: lince_worker::Method,
    pub title: &'static str,
    pub scope: &'static str,
    pub fixture: &'static str,
}
pub fn report<T: serde::de::DeserializeOwned>(
    bytes: &[u8],
    profile: &Profile,
    evaluate: fn(T) -> Result<Value, String>,
) -> Result<Vec<u8>, String> {
    if bytes.len() > 512 * 1024 {
        return Err("Study input exceeds 512 KiB".into());
    }
    let parsed =
        serde_json::from_slice(bytes).map_err(|e| format!("Invalid study conditions: {e}"))?;
    let result = evaluate(parsed)?;
    let blob=serde_json::to_vec_pretty(&json!({"schema":"laboratory.specialist-result/v1","method":profile.worker.name,"title":profile.title,"validity":profile.scope,"inputBlake3":blake3::hash(bytes).to_hex().to_string(),"result":result})).map_err(|e|e.to_string())?;
    if blob.len() > 192 * 1024 {
        return Err("Study report exceeds 192 KiB".into());
    }
    Ok(blob)
}
#[macro_export]
macro_rules! study_profile {
    ($id:literal,$title:literal,$scope:literal,$fixture:expr,$input:ty,$evaluate:ident) => {
        pub const PROFILE: $crate::specialist::Profile = $crate::specialist::Profile {
            worker: lince_worker::Method {
                name: concat!("laboratory.", $id, "/1"),
                run: method,
            },
            title: $title,
            scope: $scope,
            fixture: $fixture,
        };
        fn method(input: &[u8], _: &[u8]) -> Result<Vec<u8>, String> {
            $crate::specialist::report::<$input>(input, &PROFILE, $evaluate)
        }
        #[cfg(test)]
        mod profile_replay {
            #[test]
            fn evaluate_fixture_and_refuse_missing_conditions() {
                let profile = &super::PROFILE;
                let run = profile.worker.run;
                let bytes = run(profile.fixture.as_bytes(), &[]).expect("reference specimen");
                let report: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(report["method"], profile.worker.name);
                assert!(report["result"]["summary"].is_string());
                assert!(report["result"]["comparison"].is_object());
                assert!(run(b"{}", &[]).is_err());
            }
        }
    };
}
