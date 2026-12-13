//! An optional service replaces only the decision source. It cannot choose
//! the owner's inputs, mappings, command decoders, lifetime, or address.
use super::{
    Binding, Command, Controller, Decision, Deployment, Digest, Feature, Mode, Schema, fingerprint,
    service::{Endpoint, Session},
    store,
};
use std::{path::Path, time::Instant};

pub enum Policy {
    Local(Box<Controller>),
    Service(Box<Session>, Endpoint),
}

impl store::Installed {
    pub fn identity(&self, path: &str) -> Result<Digest, String> {
        match self {
            Self::Local(d, ..) => Policy::identity(d, path),
            Self::Service(p) => {
                if path.is_empty() {
                    return Err("This mapping needs an explicit model socket".into());
                }
                Ok(fingerprint(&("lince.service-mapping/1", p.as_ref(), path), 64 << 20)?.0)
            }
        }
    }

    pub fn controller(
        &self,
        feature: &(impl Feature + ?Sized),
        mode: Mode,
        path: &str,
    ) -> Result<Policy, String> {
        match self {
            Self::Local(d, ..) => Policy::new(d, feature, mode, path),
            Self::Service(p) => {
                Policy::service(&p.snapshot.schema, &p.binding, feature, mode, path)
            }
        }
    }
}

impl Policy {
    /// Attach at the current offer, never by the last viewed library entry.
    /// A service path is explicit operator input and is never restored from
    /// the model package, imported annotations or a saved scene.
    pub fn installed(
        dir: &Path,
        feature: &(impl Feature + ?Sized),
        mode: Mode,
        path: &str,
    ) -> Result<Self, String> {
        store::attached(dir, &feature.schema()?)?.controller(feature, mode, path)
    }
    /// Check the replacement before releasing a working activation. Nothing
    /// is applied until the owner advances the replacement at a boundary.
    pub fn replace(
        &mut self,
        next: &Deployment,
        feature: &mut (impl Feature + ?Sized),
        mode: Mode,
        path: &str,
    ) -> Result<(), String> {
        let prepared = Self::new(next, feature, mode, path)?;
        self.release(feature)?;
        *self = prepared;
        Ok(())
    }
    pub fn next_deadline(&self) -> u64 {
        match self {
            Self::Local(c) => c.next_deadline(),
            Self::Service(s, _) => s.next_deadline(),
        }
    }
    pub fn input(&self) -> &[f64] {
        match self {
            Self::Local(c) => c.input(),
            Self::Service(s, _) => s.input(),
        }
    }

    pub fn identity(d: &Deployment, path: &str) -> Result<Digest, String> {
        let policy = d.digest()?;
        if path.is_empty() {
            return Ok(policy);
        }
        let mut digest = blake3::Hasher::new();
        digest.update(b"lince.external-controller/1");
        digest.update(&policy);
        digest.update(path.as_bytes());
        Ok(*digest.finalize().as_bytes())
    }

    pub fn new(
        d: &Deployment,
        feature: &(impl Feature + ?Sized),
        mode: Mode,
        path: &str,
    ) -> Result<Self, String> {
        if path.is_empty() {
            return Ok(Self::Local(Box::new(Controller::new(d, feature, mode)?)));
        }
        Self::service(&d.schema, &d.binding, feature, mode, path)
    }

    pub fn service(
        schema: &Schema,
        binding: &Binding,
        feature: &(impl Feature + ?Sized),
        mode: Mode,
        path: &str,
    ) -> Result<Self, String> {
        if path.is_empty() {
            return Err("This mapping needs an explicit model socket".into());
        }
        binding.validate(schema)?;
        let service = Endpoint::new(path, binding.period_ns.div_ceil(1_000_000).min(30_000))?;
        let session = Session::new(schema.clone(), binding.clone(), feature, mode)?;
        Ok(Self::Service(Box::new(session), service))
    }

    pub fn tick(
        &mut self,
        feature: &mut (impl Feature + ?Sized),
        time: u64,
        stop: impl Fn() -> bool,
    ) -> Result<Decision, String> {
        if stop() {
            self.release(feature)?;
            return Err("Controller released".into());
        }
        match self {
            Self::Local(c) => c.tick(feature, time),
            Self::Service(s, endpoint) => {
                let start = Instant::now();
                let Some(request) = s.request(feature, time)? else {
                    return Ok(Decision::Waiting);
                };
                let response = match endpoint.decide(&request, &stop) {
                    Ok(reply) => reply,
                    Err(reason) => {
                        s.cancel(feature, time, request.ticket)?;
                        return Err(reason);
                    }
                };
                if stop() {
                    s.release(feature)?;
                    return Err("Controller released".into());
                }
                let elapsed = u64::try_from(start.elapsed().as_nanos())
                    .map_err(|_| "Service clock overflow")?;
                // The owner clock is frozen during this synchronous call.
                // Check wall latency independently without advancing it.
                if elapsed >= request.deadline_ns - time {
                    s.cancel(feature, time, request.ticket)?;
                    return Err("External policy exceeded the decision interval".into());
                }
                s.reply(feature, time, response)
            }
        }
    }

    pub fn commands(&self) -> &[Command] {
        match self {
            Self::Local(c) => c.commands(),
            Self::Service(s, _) => s.commands(),
        }
    }

    pub fn release(&mut self, feature: &mut (impl Feature + ?Sized)) -> Result<(), String> {
        match self {
            Self::Local(c) => c.release(feature),
            Self::Service(s, _) => s.release(feature),
        }
    }
}
