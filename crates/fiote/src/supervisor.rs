use std::{
    collections::BTreeMap,
    fmt,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

use crate::{
    binary::FioteBinary,
    credential::ProviderCredential,
    cub::{Cub, CubSpec, CubStatus},
};

pub struct Supervisor {
    binary: FioteBinary,
    cubs: Mutex<BTreeMap<String, Arc<Cub>>>,
    next: AtomicU64,
}

impl fmt::Debug for Supervisor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Supervisor")
            .field("binary", &self.binary)
            .finish_non_exhaustive()
    }
}

impl Supervisor {
    pub fn new(binary: FioteBinary) -> Self {
        Self {
            binary,
            cubs: Mutex::new(BTreeMap::new()),
            next: AtomicU64::new(1),
        }
    }

    pub fn binary(&self) -> &FioteBinary {
        &self.binary
    }

    pub fn spawn(&self, spec: CubSpec) -> Result<Arc<Cub>, String> {
        self.spawn_with_credential(spec, None)
    }

    pub fn spawn_with_credential(
        &self,
        spec: CubSpec,
        credential: Option<ProviderCredential>,
    ) -> Result<Arc<Cub>, String> {
        let id = format!("cub-{}", self.next.fetch_add(1, Relaxed));
        let cub = Cub::spawn(id.clone(), &self.binary.path, spec, credential)?;
        self.registry().insert(id, Arc::clone(&cub));
        Ok(cub)
    }

    pub fn get(&self, id: &str) -> Option<Arc<Cub>> {
        self.registry().get(id).map(Arc::clone)
    }

    pub fn list(&self) -> Vec<CubStatus> {
        self.registry().values().map(|cub| cub.status()).collect()
    }

    pub fn stop(&self, id: &str) -> Result<(), String> {
        let cub = self.get(id).ok_or_else(|| format!("no cub named `{id}`"))?;
        cub.stop();
        Ok(())
    }

    pub fn forget_finished(&self) -> Vec<String> {
        self.registry()
            .extract_if(.., |_, cub| !cub.is_running())
            .map(|(id, _)| id)
            .collect()
    }

    fn registry(&self) -> MutexGuard<'_, BTreeMap<String, Arc<Cub>>> {
        self.cubs.lock().expect("Fiote child registry was poisoned")
    }
}
