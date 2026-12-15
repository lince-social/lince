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
    fn new(machine: Prepared, file_bytes: usize) -> Result<Self, String> {
        let r = machine.requirements();
        // Conservative accounting includes lowered instructions, tensors,
        // per-component allocations and all concurrent scratch/state copies.
        let one = r.scratch_bytes + r.registers * 16 + r.components * 4096;
        let bytes = file_bytes + r.parameters * 8 + r.work * 24 + LANES * one + 4096;
        if bytes > RESIDENT {
            return Err("The numerical program exceeds the prepared memory limit".into());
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

#[derive(Default)]
struct Pool {
    entries: HashMap<Key, Slot>,
    stopped: bool,
}

impl Pool {
    fn reclaim(&mut self, bytes: usize, count: usize) -> Result<(), String> {
        self.entries.retain(|_, slot| {
            !slot.idle() || (!slot.retired && slot.last.elapsed() < IDLE)
        });
        while self.entries.len() + count > SLOTS
            || self.entries.values().filter_map(|s| s.program.as_ref())
                .map(|p| p.bytes).sum::<usize>() + bytes > RESIDENT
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
        load: impl FnOnce() -> Result<Prepared, String>,
    ) -> Result<(Arc<Program>, bool), String> {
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
                pool.reclaim(0, 1)?;
                pool.entries.insert(key.clone(), Slot {
                    program: None, last: Instant::now(), retired: false,
                });
                break;
            }
            pool = self.ready.wait_timeout(pool, Duration::from_millis(5)).map_err(error)?.0;
        }
        drop(pool);
        // Never hold the cache lock while loading, verifying or compiling.
        let prepared = load().and_then(|machine| {
            available(cancel, deadline)?;
            if !key.current() {
                return Err("Model artifact changed during verification".into());
            }
            Program::new(machine, key.file.2 as usize).map(Arc::new)
        });
        let mut pool = self.inner.lock().map_err(error)?;
        let slot = pool.entries.remove(key).ok_or("Lost numerical reservation")?;
        self.ready.notify_all();
        if pool.stopped || slot.retired {
            return Err("Numerical preparation retired".into());
        }
        let program = prepared?;
        pool.reclaim(program.bytes, 1)?;
        pool.entries.insert(key.clone(), Slot {
            program: Some(program.clone()), last: Instant::now(), retired: false,
        });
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
                let ResultData::Policy { model, .. } = verified.result else {
                    return Err("Worker did not verify the requested program".into());
                };
                if digest(&model)? != artifact {
                    return Err("Worker returned a different artifact".into());
                }
                available(&cancel, deadline)?;
                model.prepare()
            })?;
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
        let (first, hit) = cache.acquire(&key, &token, deadline, || model.prepare()).unwrap();
        assert!(!hit);
        let (second, hit) = cache.acquire(&key, &token, deadline, || panic!("recompiled")).unwrap();
        assert!(hit && Arc::ptr_eq(&first, &second));
        let (out, memory) = first.infer(&[2.], &[]).unwrap();
        assert_eq!(out, [2.]);
        assert!(second.infer(&[1.], &[f64::NAN]).is_err());
        assert_eq!(second.infer(&[1.], &[]).unwrap().0, [1.]);
        assert_eq!(first.infer(&[1.], &memory).unwrap().0, [3.]);
        assert!(cache.retire(&key).unwrap());
        assert!(first.infer(&[1.], &memory).is_err());
        assert!(cache.acquire(&key, &token, deadline, || model.prepare()).is_err());
        drop((first, second));
        let (_, hit) = cache.acquire(&key, &token, deadline, || model.prepare()).unwrap();
        assert!(!hit);
        storage.save_model(&model).unwrap();
        assert!(!key.current());
        cache.stop();
        assert!(cache.acquire(&key, &token, deadline, || model.prepare()).is_err());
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
        assert!(cache.acquire(&key, &token, deadline, || Err("failed import".into())).is_err());
        let (program, hit) = cache.acquire(&key, &token, deadline, || model.prepare()).unwrap();
        assert!(!hit);
        token.cancel();
        assert!(cache.acquire(&key, &token, deadline, || panic!()).is_err());
        assert_eq!(program.infer(&[3.], &[]).unwrap().0, [3.]);
    }
}
