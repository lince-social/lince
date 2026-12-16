//! A host-local cache of verified numerical programs. Verification (including
//! import probes) stays in Laboratory's confined worker. Only the bounded
//! numerical interpreter is prepared here. No provider, command, trainer,
//! executable loader or foreign runtime runs in a cached call.
use super::*;
use lince_laboratory::geist::control::model::{Prepared, Requirements};
use std::{
    collections::HashMap,
    os::unix::fs::MetadataExt,
    sync::{Condvar, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};

const SLOTS: usize = 32;
const LANES: usize = 2;
const RESIDENT: usize = 192 << 20;
const IDLE: Duration = Duration::from_secs(300);
const VERSION: &str = "lab-static-cpu/native/v1";

/// The artifact path also selects the private principal. A new inode or any
/// modification invalidates prior verification, even when the name matches.
#[derive(Clone, Eq, PartialEq, Hash)]
struct Key {
    path: PathBuf,
    contract: String,
    file: (u64, u64, u64, i64, i64),
}

impl Key {
    fn new(store: &Private, artifact: &str, contract: String) -> Result<Self, String> {
        let path = store.artifact(artifact)?;
        let file = Self::stamp(&path)?;
        Ok(Self { path, contract, file })
    }

    fn stamp(path: &std::path::Path) -> Result<(u64, u64, u64, i64, i64), String> {
        let m = std::fs::symlink_metadata(path).map_err(error)?;
        if !m.is_file() || m.len() > 64 << 20 {
            return Err("Expected a bounded regular artifact".into());
        }
        Ok((m.dev(), m.ino(), m.len(), m.ctime(), m.ctime_nsec()))
    }

    fn current(&self) -> bool {
        Self::stamp(&self.path).is_ok_and(|m| m == self.file)
    }
}

struct Program {
    // Every lane owns a scratch arena. Prepared::fork shares read-only code,
    // weights and graphs. Committed memory lives in the binding, never here.
    lanes: Mutex<Vec<Prepared>>,
    requirements: Requirements,
    shape: (usize, usize),
    bytes: usize,
    retired: AtomicBool,
}

impl Program {
    // Charge shared immutable code and tensors once. Every lane needs its
    // own scratch, current and rollback state, and component allocations.
    fn bytes(r: Requirements, file_bytes: usize) -> Result<usize, String> {
        let lane = r.scratch_bytes
            .saturating_add(r.registers.saturating_mul(16))
            .saturating_add(r.components.saturating_mul(4096));
        let bytes = file_bytes
            .saturating_add(r.parameters.saturating_mul(8))
            .saturating_add(r.work.saturating_mul(24))
            .saturating_add(LANES.saturating_mul(lane))
            .saturating_add(4096);
        if r.components == 0 || bytes > RESIDENT {
            return Err("The numerical program exceeds the prepared memory limit".into());
        }
        Ok(bytes)
    }

    fn new(machine: Prepared, expected: Requirements, bytes: usize) -> Result<Self, String> {
        let r = machine.requirements();
        if r != expected {
            return Err("The prepared model differs from its worker admission".into());
        }
        let shape = machine.shape();
        let mut lanes = Vec::with_capacity(LANES);
        for _ in 1..LANES {
            lanes.push(machine.fork());
        }
        lanes.push(machine);
        Ok(Self {
            lanes: Mutex::new(lanes), requirements: r, shape, bytes,
            retired: AtomicBool::new(false),
        })
    }

    fn infer(&self, input: &[f64], memory: &[f64]) -> Result<(Vec<f64>, Vec<f64>), String> {
        if self.retired.load(Ordering::Acquire) {
            return Err("Numerical program retired".into());
        }
        let mut machine = self.lanes.lock().map_err(error)?.pop()
            .ok_or("All prepared numerical lanes are busy")?;
        let result = (|| {
            if !memory.is_empty() {
                machine.restore(memory)?;
            }
            let mut output = vec![0.; self.shape.1];
            #[cfg(feature="measure")]
            let started = Instant::now();
            machine.infer(input, &mut output)?;
            #[cfg(feature="measure")]
            crate::geist::metering::inferred(started,
                (2*memory.len()+machine.state().len()) * size_of::<f64>());
            Ok((output, machine.state().to_vec()))
        })();
        machine.reset();
        self.lanes.lock().map_err(error)?.push(machine);
        if self.retired.load(Ordering::Acquire) {
            return Err("Discarded a retired numerical reply".into());
        }
        result
    }
}

struct Slot {
    // None reserves a cold load. Compatible waiters share this load and have
    // separate cancellation/deadline checks. Only one cold load at a time
    // reserves transient file, serialization and verification buffers.
    program: Option<Arc<Program>>,
    // A cold reservation becomes the resident charge on publication.
    // Never charge a second copy while promoting the reserved slot.
    bytes: usize,
    last: Instant,
    retired: bool,
}

impl Slot {
    fn retire(&mut self) {
        self.retired = true;
        if let Some(program) = &self.program {
            program.retired.store(true, Ordering::Release);
        }
    }

    fn idle(&self) -> bool {
        self.program.as_ref().is_some_and(|p| Arc::strong_count(p) == 1)
    }
}

struct Pool {
    entries: HashMap<Key, Slot>,
    stopped: bool,
    limit: usize,
}

impl Default for Pool {
    fn default() -> Self {
        Self { entries: HashMap::new(), stopped: false, limit: RESIDENT }
    }
}

impl Pool {
    fn reclaim(&mut self, additional_bytes: usize, count: usize) -> Result<(), String> {
        self.entries.retain(|_, slot| {
            !slot.idle() || (!slot.retired && slot.last.elapsed() < IDLE)
        });
        // A cache hit or retirement only removes idle slots. Only a new
        // reservation or growth of an existing one needs a capacity scan.
        if additional_bytes == 0 && count == 0 {
            return Ok(());
        }
        // Leave idle entries intact when active leases alone make admission
        // impossible. A pending load holds its reservation until it unwinds.
        let pinned = self.entries.values().filter(|s| !s.idle()).map(|s| s.bytes).sum::<usize>();
        if pinned.saturating_add(additional_bytes) > self.limit {
            return Err("Insufficient memory for the prepared program alongside active leases".into());
        }
        while self.entries.len() + count > SLOTS
            || self.entries.values().map(|s| s.bytes).sum::<usize>() + additional_bytes > self.limit
        {
            let key = self.entries.iter().filter(|(_, slot)| slot.idle())
                .min_by_key(|(_, slot)| slot.last)
                .map(|(key, _)| key.clone())
                .ok_or("Prepared programs are leased. Retry after an active decision finishes")?;
            self.entries.remove(&key);
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Cache {
    inner: Mutex<Pool>,
    ready: Condvar,
}

// Declared before any host model or lanes. On failure their allocations
// drop before this guard frees the reservation and wakes another loader.
struct Reservation<'a> {
    cache: &'a Cache,
    key: &'a Key,
    pending: bool,
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        if self.pending {
            let mut pool = self.cache.inner.lock().unwrap_or_else(|e| e.into_inner());
            pool.entries.remove(self.key);
            self.cache.ready.notify_all();
        }
    }
}

fn verified_model(result: ResultData, artifact: &str) -> Result<(Model, Requirements), String> {
    let ResultData::Policy { model, requirements: Some(requirements), .. } = result else {
        return Err("Worker did not return numerical admission requirements".into());
    };
    if digest(&model)? != artifact {
        return Err("Worker returned a different artifact".into());
    }
    Ok((model, requirements))
}

fn available(cancel: &Cancel, deadline: Instant) -> Result<(), String> {
    if cancel.is_cancelled() || Instant::now() >= deadline {
        return Err("Numerical request cancelled or past its deadline".into());
    }
    Ok(())
}

impl Cache {
    pub(super) fn stop(&self) {
        let mut pool = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        pool.stopped = true;
        for slot in pool.entries.values_mut() {
            slot.retire();
        }
        self.ready.notify_all();
    }

    fn retire(&self, key: &Key) -> Result<bool, String> {
        let mut pool = self.inner.lock().map_err(error)?;
        let found = if let Some(slot) = pool.entries.get_mut(key) {
            slot.retire();
            true
        } else {
            false
        };
        pool.reclaim(0, 0)?;
        self.ready.notify_all();
        Ok(found)
    }

    fn acquire(
        &self,
        key: &Key,
        cancel: &Cancel,
        deadline: Instant,
        verify: impl FnOnce() -> Result<(Model, Requirements), String>,
        prepare: impl FnOnce(&Model) -> Result<Prepared, String>,
    ) -> Result<(Arc<Program>, bool), String> {
        let file_bytes = key.file.2 as usize;
        let mut pool = self.inner.lock().map_err(error)?;
        loop {
            available(cancel, deadline)?;
            if pool.stopped {
                return Err("Model host stopped".into());
            }
            for (k, slot) in &mut pool.entries {
                if k.path == key.path && k.file != key.file {
                    slot.retire();
                }
            }
            pool.reclaim(0, 0)?;
            if let Some(slot) = pool.entries.get_mut(key) {
                if slot.retired {
                    return Err("A previous numerical revision is retiring".into());
                }
                if let Some(p) = &slot.program {
                    slot.last = Instant::now();
                    return Ok((p.clone(), true));
                }
            }
            if pool.entries.values().all(|s| s.program.is_some()) {
                pool.reclaim(file_bytes, 1)?;
                pool.entries.insert(key.clone(), Slot {
                    program: None, bytes: file_bytes, last: Instant::now(), retired: false,
                });
                break;
            }
            pool = self.ready.wait_timeout(pool, Duration::from_millis(5)).map_err(error)?.0;
        }
        drop(pool);
        let mut reservation = Reservation { cache: self, key, pending: true };
        // Worker verification has separate process and transfer limits. Its
        // typed report lets us admit both host lanes before compiling either.
        let (model, requirements) = verify()?;
        available(cancel, deadline)?;
        if !key.current() {
            return Err("Model artifact changed during verification".into());
        }
        let bytes = Program::bytes(requirements, file_bytes)?;
        {
            let mut pool = self.inner.lock().map_err(error)?;
            if pool.stopped || pool.entries.get(key).is_none_or(|s| s.retired) {
                return Err("Numerical preparation retired".into());
            }
            pool.reclaim(bytes - file_bytes, 0)?;
            pool.entries.get_mut(key).ok_or("Lost numerical reservation")?.bytes = bytes;
        }
        let machine = prepare(&model)?;
        drop(model);
        available(cancel, deadline)?;
        let program = Arc::new(Program::new(machine, requirements, bytes)?);
        if !key.current() {
            return Err("Model artifact changed during preparation".into());
        }
        let mut pool = self.inner.lock().map_err(error)?;
        available(cancel, deadline)?;
        if pool.stopped || pool.entries.get(key).is_none_or(|s| s.retired) {
            return Err("Numerical preparation retired".into());
        }
        let slot = pool.entries.get_mut(key).ok_or("Lost numerical reservation")?;
        slot.program = Some(program.clone());
        slot.last = Instant::now();
        reservation.pending = false;
        self.ready.notify_all();
        Ok((program, false))
    }
}

struct Lease {
    key: Key,
    program: Arc<Program>,
    hit: bool,
    elapsed: Duration,
}

impl Context<'_> {
    async fn lease_numeric(
        &self,
        runtime: &Runtime,
        deadline: Instant,
    ) -> Result<Lease, String> {
        let Runtime::Model { artifact, outputs, .. } = runtime else {
            return Err("Choose a local numerical artifact".into());
        };
        let expected = outputs.len();
        let artifact = artifact.clone();
        let contract = digest(&(VERSION, runtime))?;
        let store = self.store.clone();
        let cache = self.host.resources.prepared.clone();
        let cancel = Arc::new(Cancel::new().map_err(error)?);
        let _interrupt = Interrupt(cancel.clone());
        #[cfg(feature="measure")]
        let queued = Instant::now();
        tokio::task::spawn_blocking(move || {
            #[cfg(feature="measure")]
            crate::geist::metering::dequeued(queued);
            let start = Instant::now();
            let key = Key::new(&store, &artifact, contract)?;
            let (program, hit) = cache.acquire(&key, &cancel, deadline, || {
                let model = store.open_model(&artifact)?;
                let verified = dispatch(&store.launcher()?, Task::Verify(model), &cancel)?;
                verified_model(verified.result, &artifact)
            }, Model::prepare)?;
            #[cfg(feature="measure")]
            crate::geist::metering::leased(start,hit);
            if program.shape.1 != expected {
                return Err("Numerical decoder and prepared output widths disagree".into());
            }
            Ok(Lease { key, program, hit, elapsed: start.elapsed() })
        }).await.map_err(error)?
    }

    pub(in crate::geist) async fn prepare_numeric(
        &self,
        runtime: &Runtime,
        ms: u32,
    ) -> Result<Value, String> {
        let duration = Duration::from_millis(ms.into());
        let lease = tokio::time::timeout(duration, self.lease_numeric(runtime, Instant::now() + duration))
            .await.map_err(error)??;
        if let Runtime::Model { inputs, .. } = runtime
            && !inputs.is_empty() && inputs.len() != lease.program.shape.0
        {
            return Err("Numerical encoder and prepared input widths disagree".into());
        }
        Ok(json!({
            "ready":true,"cache_hit":lease.hit,"runtime":VERSION,
            "prepare_us":lease.elapsed.as_micros(),"bytes":lease.program.bytes,
            "shape":lease.program.shape,"requirements":lease.program.requirements,
            "lanes":LANES,"idle_seconds":IDLE.as_secs(),
        }))
    }

    pub(super) fn retire_numeric(&self, runtime: &Runtime) -> Result<Value, String> {
        let Runtime::Model { artifact, .. } = runtime else {
            return Err("Only a prepared local model can be retired".into());
        };
        let key = Key::new(&self.store, artifact, digest(&(VERSION, runtime))?)?;
        Ok(json!({"retired":self.host.resources.prepared.retire(&key)?}))
    }

    pub(super) async fn infer_numeric(
        &self,
        runtime: &Runtime,
        input: Vec<f64>,
        state: &[f64],
        ms: u32,
    ) -> Result<(Vec<f64>, Vec<f64>), String> {
        let deadline = Instant::now() + Duration::from_millis(ms.into());
        let lease = self.lease_numeric(runtime, deadline).await?;
        let state = state.to_vec();
        #[cfg(feature="measure")]
        let queued = Instant::now();
        let result = tokio::task::spawn_blocking(move || {
            #[cfg(feature="measure")]
            crate::geist::metering::dequeued(queued);
            if Instant::now() >= deadline {
                return Err("Numerical deadline expired before evaluation".to_owned());
            }
            let result = lease.program.infer(&input, &state)?;
            if !lease.key.current() || Instant::now() >= deadline {
                return Err("Discarded an expired numerical result".into());
            }
            Ok(result)
        }).await.map_err(error)??;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verify(model: &Model, id: &str) -> Result<(Model, Requirements), String> {
        let result = lince_laboratory::geist::control::worker::run(
            Task::Verify(model.clone()), || false,
        )?;
        let bytes = serde_json::to_vec(&result).unwrap();
        verified_model(serde_json::from_slice(&bytes).unwrap(), id)
    }

    #[test]
    fn reserve_both_numerical_lanes_before_preparing_and_never_evict_a_lease() {
        let root = tempfile::tempdir().unwrap();
        let storage = Private(root.path().to_owned());
        let model = Model::rule("m0 = m0 + x0; m0", 1, 1).unwrap();
        let id = storage.save_model(&model).unwrap();
        let a = Key::new(&storage, &id, "first".into()).unwrap();
        let b = Key::new(&storage, &id, "different mapping".into()).unwrap();
        let cache = Cache::default();
        let token = Cancel::new().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let file = a.file.2 as usize;
        let check = || verify(&model, &id);
        let (_, r) = check().unwrap();
        let lane = r.scratch_bytes + 16 * r.registers + 4096 * r.components;
        let total = file + 4096 + 8 * r.parameters + 24 * r.work + 2 * lane;

        // No worker traffic when even the file does not fit.
        cache.inner.lock().unwrap().limit = file - 1;
        assert!(cache.acquire(&a, &token, deadline, || panic!("unreserved read"), Model::prepare).is_err());
        cache.inner.lock().unwrap().limit = total;
        let (first, hit) = cache.acquire(&a, &token, deadline, || {
            assert_eq!(cache.inner.lock().unwrap().entries[&a].bytes, file);
            check()
        }, |source| {
            let pool = cache.inner.lock().unwrap();
            assert!(pool.entries[&a].program.is_none());
            assert_eq!(pool.entries[&a].bytes, total);
            drop(pool);
            source.prepare()
        }).unwrap();
        assert!(!hit);
        assert_eq!(first.bytes, total);
        assert_eq!(first.lanes.lock().unwrap().len(), 2);
        let (shared, hit) = cache.acquire(&a, &token, deadline, || panic!("reverified"), Model::prepare).unwrap();
        assert!(hit && Arc::ptr_eq(&first, &shared));
        drop(shared);
        // The second mapping falls one byte short. A single-lane charge
        // would incorrectly allow it and an eager load would compile it.
        cache.inner.lock().unwrap().limit = 2 * total - 1;
        assert!(cache.acquire(&b, &token, deadline, check, |_| panic!("unreserved lane")).is_err());
        assert_eq!(cache.inner.lock().unwrap().entries.len(), 1);
        let (again, hit) = cache.acquire(&a, &token, deadline, || panic!("reverified"), Model::prepare).unwrap();
        assert!(hit && Arc::ptr_eq(&first, &again));
        assert_eq!(first.infer(&[3.], &[]).unwrap().0, [3.]);
        drop((first, again));
        // Exactly one idle program can now be replaced. The file and slot
        // were already charged, and must not be counted again on publication.
        cache.inner.lock().unwrap().limit = total;
        let (second, hit) = cache.acquire(&b, &token, deadline, check, Model::prepare).unwrap();
        assert!(!hit);
        assert_eq!(second.infer(&[4.], &[]).unwrap().0, [4.]);
        let pool = cache.inner.lock().unwrap();
        assert_eq!(pool.entries.len(), 1);
        assert_eq!(pool.entries[&b].bytes, total);
    }

    #[test]
    fn numerical_admission_requires_consistent_worker_costs_and_unwinds_on_cancellation() {
        let root = tempfile::tempdir().unwrap();
        let storage = Private(root.path().to_owned());
        let model = Model::rule("x0", 1, 1).unwrap();
        let id = storage.save_model(&model).unwrap();
        let key = Key::new(&storage, &id, "one".into()).unwrap();
        let cache = Cache::default();
        let token = Cancel::new().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let legacy = json!({"Policy":{"model":model,"description":"Verified model"}});
        let reply: ResultData = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(serde_json::to_value(&reply).unwrap(), legacy);
        assert!(verified_model(reply, &id).is_err());
        assert!(verify(&model, "another artifact").is_err());
        let check = || verify(&model, &id);
        for changed in 0..3 {
            let report = || {
                let (model, mut requirements) = check()?;
                match changed {
                    0 => requirements.scratch_bytes = usize::MAX,
                    1 => requirements.period_ns = Some(17),
                    _ => requirements.registers += 1,
                }
                Ok((model, requirements))
            };
            assert!(cache.acquire(&key, &token, deadline, report, |model| {
                assert_ne!(changed, 0, "overflow must be refused before preparation");
                model.prepare()
            }).is_err());
            assert!(cache.inner.lock().unwrap().entries.is_empty());
        }
        let cancelled = Cancel::new().unwrap();
        assert!(cache.acquire(&key, &cancelled, deadline, check, |model| {
            cancelled.cancel();
            model.prepare()
        }).is_err());
        assert!(cache.inner.lock().unwrap().entries.is_empty());
        assert!(cache.acquire(&key, &token, deadline, check, |model| {
            assert!(cache.retire(&key).unwrap());
            model.prepare()
        }).is_err());
        assert!(cache.inner.lock().unwrap().entries.is_empty());
        let (program, hit) = cache.acquire(&key, &token, deadline, check, Model::prepare).unwrap();
        assert!(!hit);
        assert_eq!(program.infer(&[2.], &[]).unwrap().0, [2.]);
    }

    #[test]
    fn reused_programs_restore_only_explicit_state_and_retire_after_leases() {
        let root = tempfile::tempdir().unwrap();
        let storage = Private(root.path().to_owned());
        let model = Model::rule("m0 = m0 + x0; m0", 1, 1).unwrap();
        let id = storage.save_model(&model).unwrap();
        let key = Key::new(&storage, &id, "one".into()).unwrap();
        let cache = Cache::default();
        let token = Cancel::new().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let check = || verify(&model, &id);
        let (first, hit) = cache.acquire(&key, &token, deadline, check, Model::prepare).unwrap();
        assert!(!hit);
        let (second, hit) = cache.acquire(&key, &token, deadline, || panic!("recompiled"), Model::prepare).unwrap();
        assert!(hit && Arc::ptr_eq(&first, &second));
        let (out, memory) = first.infer(&[2.], &[]).unwrap();
        assert_eq!(out, [2.]);
        assert!(second.infer(&[1.], &[f64::NAN]).is_err());
        assert_eq!(second.infer(&[1.], &[]).unwrap().0, [1.]);
        assert_eq!(first.infer(&[1.], &memory).unwrap().0, [3.]);
        assert!(cache.retire(&key).unwrap());
        assert!(first.infer(&[1.], &memory).is_err());
        assert!(cache.acquire(&key, &token, deadline, check, Model::prepare).is_err());
        drop((first, second));
        let (_, hit) = cache.acquire(&key, &token, deadline, check, Model::prepare).unwrap();
        assert!(!hit);
        storage.save_model(&model).unwrap();
        assert!(!key.current());
        cache.stop();
        assert!(cache.acquire(&key, &token, deadline, check, Model::prepare).is_err());
    }

    #[test]
    fn cancelled_or_failed_load_only_releases_its_own_reservation() {
        let root = tempfile::tempdir().unwrap();
        let storage = Private(root.path().to_owned());
        let model = Model::rule("x0", 1, 1).unwrap();
        let id = storage.save_model(&model).unwrap();
        let key = Key::new(&storage, &id, "one".into()).unwrap();
        let cache = Cache::default();
        let token = Cancel::new().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        assert!(cache.acquire(&key, &token, deadline, || Err("failed import".into()), Model::prepare).is_err());
        let (program, hit) = cache.acquire(&key, &token, deadline, || verify(&model, &id), Model::prepare).unwrap();
        assert!(!hit);
        token.cancel();
        assert!(cache.acquire(&key, &token, deadline, || panic!(), Model::prepare).is_err());
        assert_eq!(program.infer(&[3.], &[]).unwrap().0, [3.]);
    }
}
