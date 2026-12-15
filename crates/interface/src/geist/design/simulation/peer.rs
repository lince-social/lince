//! Each sandbox has a seeded in-memory Cell, its own ephemeral key directory
//! and an unadvertised loopback endpoint. No global Cell options are changed.
use super::*;
use nucleus::execution::Execution;
use tokio::task::JoinHandle;

pub(super) struct Peer {
    pub(super) execution: Execution,
    cell: Option<cell::Cell>,
    directory: Option<tempfile::TempDir>,
    listener: Option<JoinHandle<()>>,
}

impl Peer {
    pub(super) async fn open() -> Result<Self, String> {
        let directory = tempfile::tempdir().map_err(error)?;
        let path = directory.path().to_path_buf();
        let execution = Execution::new(digest(&nucleus::new_uid("simulation"))?, now())?;
        let store = store::Store::open_memory().await.map_err(error)?;
        let cell = Box::pin(cell::Cell::isolated(store, &execution, execution.entropy()))
            .await.map_err(error)?;
        let mut peer = Self {
            execution, cell:Some(cell), directory:Some(directory), listener:None,
        };
        let engine = peer.cell().engine().clone();
        engine.set_root_key_path(path.join("root.key"));
        engine.set_sealing_keyring_path(path.join("sealing.json"));
        engine.set_command_directory(&path).map_err(error)?;
        let listener = peer.cell().runtime().start_loopback_peer(&path.join("network.key"))
            .await.map_err(error)?;
        peer.listener = Some(listener);
        engine.create_organ_identity().await.map_err(error)?;
        store::cells::set_config(
            &engine.store.pool, "lince.discovery",
            &json!({"accept_unknown":true,"local":false,"reach":"local"}),
        ).await.map_err(error)?;
        Ok(peer)
    }

    pub(super) fn cell(&self) -> &cell::Cell {
        self.cell.as_ref().expect("Only Drop takes the private Cell")
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        if let Some(listener) = self.listener.take() {
            listener.abort();
        }
        let directory = self.directory.take();
        if let Some(cell) = self.cell.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(async move {
                cell.shutdown().await;
                drop(directory);
            });
        }
    }
}
