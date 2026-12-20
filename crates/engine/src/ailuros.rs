// non-lean-yet

use crate::{Engine, EngineError, signal_endpoints, signal_streams::invalid};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use store::signal_endpoints::Endpoint;
pub mod receiver;
pub mod modules;

pub const STREAM_MAX_PAYLOAD: usize = ailuros_protocol::MAX_DATA;
pub const AUTH_MAX_PAYLOAD: usize = ailuros_protocol::MAX_AUTH_CONTROL;
pub const STREAM_MAX_FPS: u32 = 15;
pub const AUTH_TIMEOUT_SECONDS: u64 = 5;
pub const STREAM_MAX_BYTES_PER_SECOND: usize = 2 * 1024 * 1024;

pub struct StreamBudget {
    window: Instant,
    frames: u32,
    bytes: usize,
}

impl StreamBudget {
    pub fn new(now: Instant) -> Self {
        Self {
            window: now,
            frames: 0,
            bytes: 0,
        }
    }

    pub fn accept(&mut self, bytes: usize, now: Instant) -> Result<(), EngineError> {
        if now.saturating_duration_since(self.window) >= Duration::from_secs(1) {
            self.window = now;
            self.frames = 0;
            self.bytes = 0;
        }
        self.frames = self.frames.saturating_add(1);
        self.bytes = self.bytes.saturating_add(bytes);
        if bytes > STREAM_MAX_PAYLOAD
            || self.frames > STREAM_MAX_FPS
            || self.bytes > STREAM_MAX_BYTES_PER_SECOND
        {
            return Err(invalid("Ailuros stream budget exceeded"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamProof {
    pub audience: String,
    pub device: String,
    pub key_epoch: i64,
    pub signal: String,
    pub challenge: String,
    pub signature: String,
}

#[derive(Clone, Debug)]
pub struct StreamIdentity {
    device: String,
    signal: String,
    key_epoch: i64,
    public_key: String,
}

impl StreamIdentity {
    pub(crate) fn signal(&self) -> &str {
        &self.signal
    }

    /// The enrolled device whose key signed the stream.
    pub(crate) fn device(&self) -> &str {
        &self.device
    }

    /// The key epoch the stream was signed under.
    pub(crate) fn key_epoch(&self) -> i64 {
        self.key_epoch
    }
}

/// An enrolled device as this Cell knows it now, for resolving a project's binding locally
/// (Ailuros 03 "Resolve a live binding locally"). No key, token or grant is part of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Enrolled {
    pub device: String,
    pub signal: String,
    pub key_epoch: i64,
    pub enabled: bool,
    pub expired: bool,
}

/// The newest reading a scalar head sent, as [`Engine::ailuros_latest_reading`] reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct LatestReading {
    pub device: String,
    pub signal: String,
    pub key_epoch: i64,
    pub sequence: i64,
    /// The decimal the device signed.
    pub value: String,
    /// The device's own stamp, Unix seconds.
    pub issued_at: Option<i64>,
    /// When this Cell accepted it, Unix milliseconds on this Cell's clock.
    pub received_at_ms: i64,
    /// Its capture on the receiver's monotonic clock, with the clock mapping's offset, drift and
    /// bound, when this run of the receiver placed it (Ailuros 16); `None` for a reading it did
    /// not time, or that an earlier run timed on a clock this one does not continue.
    pub timing: Option<receiver::Timing>,
    /// Why the receiver holds it unusable for control, if it does.
    pub unusable: Option<String>,
}

fn hexadecimal(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl StreamProof {
    pub fn signing_payload(&self) -> Result<Vec<u8>, EngineError> {
        if !hexadecimal(&self.audience)
            || !hexadecimal(&self.challenge)
            || !nucleus::valid_uid(&self.device, "r")
            || !nucleus::valid_uid(&self.signal, "r")
            || self.key_epoch <= 0
        {
            return Err(invalid("Invalid ailuros stream proof"));
        }
        Ok(format!(
            "lince-ailuros-stream-v1\n{}\n{}\n{}\n{}\n{}\npublish\n",
            self.audience, self.device, self.key_epoch, self.signal, self.challenge
        )
        .into_bytes())
    }
}

impl Engine {
    /// The enrolled device `device` as this Cell holds it now, or `None` when this Cell never
    /// enrolled it: a binding saved elsewhere resolves here only against a local enrolment.
    pub async fn ailuros_enrolled(&self, device: &str) -> Result<Option<Enrolled>, EngineError> {
        let mut connection = self.store.pool.acquire().await?;
        let now = nucleus::execution::now().timestamp();
        Ok(store::signal_endpoints::get_on(&mut connection, device)
            .await?
            .map(|endpoint| Enrolled {
                device: endpoint.uid,
                signal: endpoint.signal_uid,
                key_epoch: endpoint.credential_epoch,
                enabled: endpoint.enabled,
                expired: endpoint.expires_at <= now,
            }))
    }

    /// The newest reading this Cell accepted from enrolled device `device` on
    /// `/ailuros/readings`, as its fact keeps it, or `None` when it has sent none (Ailuros 03, a
    /// scalar head's live observation). The value, sequence and device stamp are the signed
    /// request's; the receipt time and the receiver's timing are this Cell's.
    pub async fn ailuros_latest_reading(
        &self,
        device: &str,
    ) -> Result<Option<LatestReading>, EngineError> {
        let mut connection = self.store.pool.acquire().await?;
        let Some(endpoint) = store::signal_endpoints::get_on(&mut connection, device).await? else {
            return Ok(None);
        };
        let (Some(fact), Some(received_at_ms)) = (endpoint.last_fact_uid, endpoint.last_received_at)
        else {
            return Ok(None);
        };
        let payload: Option<String> =
            store::sqlx::query_scalar("SELECT payload FROM fact WHERE uid = ? AND record_uid = ?")
                .bind(&fact)
                .bind(&endpoint.signal_uid)
                .fetch_optional(&mut *connection)
                .await?
                .flatten();
        let Some(payload) = payload else {
            return Ok(None);
        };
        let payload: serde_json::Value = serde_json::from_str(&payload)
            .map_err(|_| invalid("A device reading's record does not read"))?;
        // The capture is read only on the run of the receiver's clock that placed it; a record
        // of an earlier run, or one with no whole timing, places none and says why.
        let receiver = payload.get("receiver");
        let placed = receiver.map(|record| self.ailuros_receiver.placed(record));
        let control = receiver
            .and_then(|record| record["control"].as_str())
            .map(str::to_owned);
        Ok(Some(LatestReading {
            device: endpoint.uid,
            signal: endpoint.signal_uid,
            key_epoch: payload["credential_epoch"].as_i64().unwrap_or(endpoint.credential_epoch),
            sequence: payload["sequence"].as_i64().unwrap_or(endpoint.last_sequence),
            value: payload["sample"].as_str().unwrap_or_default().to_owned(),
            issued_at: payload["issued_at"].as_i64(),
            received_at_ms,
            timing: placed.and_then(Result::ok),
            unusable: match placed {
                Some(Err(why)) => Some(why.to_owned()),
                _ => control,
            },
        }))
    }

    pub async fn ailuros_stream_challenge(&self) -> Result<(String, String), EngineError> {
        let mut nonce = [0_u8; 32];
        getrandom::fill(&mut nonce).map_err(|_| invalid("Secure randomness unavailable"))?;
        let mut connection = self.store.pool.acquire().await?;
        let audience = store::signal_endpoints::audience_on(&mut connection).await?;
        Ok((audience, signal_endpoints::hex(&nonce)))
    }

    pub async fn authenticate_ailuros_stream(
        &self,
        proof: &StreamProof,
        challenge: &str,
        signal: &str,
    ) -> Result<StreamIdentity, EngineError> {
        let payload = proof.signing_payload()?;
        if proof.challenge != challenge || proof.signal != signal {
            return Err(EngineError::Forbidden(
                "Ailuros stream proof refused".into(),
            ));
        }
        let mut connection = self.store.pool.acquire().await?;
        if store::signal_endpoints::audience_on(&mut connection).await? != proof.audience {
            return Err(EngineError::Forbidden(
                "Ailuros stream audience refused".into(),
            ));
        }
        let endpoint = store::signal_endpoints::get_on(&mut connection, &proof.device)
            .await?
            .ok_or_else(|| invalid("Ailuros device unavailable"))?;
        signal_endpoints::verify_proof(&endpoint.public_key, &payload, &proof.signature)?;
        let identity = StreamIdentity {
            device: proof.device.clone(),
            signal: proof.signal.clone(),
            key_epoch: proof.key_epoch,
            public_key: endpoint.public_key,
        };
        drop(connection);
        self.authorize_ailuros_stream(&identity).await?;
        Ok(identity)
    }

    pub async fn authorize_ailuros_stream(
        &self,
        identity: &StreamIdentity,
    ) -> Result<Endpoint, EngineError> {
        let mut connection = self.store.pool.acquire().await?;
        let endpoint = store::signal_endpoints::get_on(&mut connection, &identity.device)
            .await?
            .ok_or_else(|| invalid("Ailuros device unavailable"))?;
        if !endpoint.enabled
            || endpoint.signal_uid != identity.signal
            || endpoint.credential_epoch != identity.key_epoch
            || endpoint.public_key != identity.public_key
            || endpoint.expires_at <= nucleus::execution::now().timestamp()
            || !store::signal_endpoints::signal_available_on(&mut connection, &identity.signal)
                .await?
        {
            return Err(EngineError::Forbidden(
                "Ailuros stream access refused".into(),
            ));
        }
        Ok(endpoint)
    }
}
