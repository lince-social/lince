# wayland-backend 0.3.17, patched for Lince (V-02)

This is wayland-backend 0.3.17 exactly as published on crates.io (`.cargo-ok` and
`.cargo_vcs_info.json` left out), with the changes below, used through the root `Cargo.toml`'s
`[patch.crates-io]`. It is recorded as V-02 in `crates/compositor/DECISIONS.md`; `main`
approved it on 26 November.

## Why

The compositor (`lince-compositor`) runs Lince's Wayland server on the Stage thread, and a
program's frame must cost the same however many other programs are connected (the owner's
park-mode rule). Two passes of the Rust server backend visited every client on every frame:

- `flush(None)` (`Display::flush_clients`) called `flush` on every client's socket, even the
  ones with nothing queued: 92 instructions per flush with one client, 1,172 with 31 (callgrind),
  twice per program frame, and each idle client's socket buffers touched, so under load cache
  misses come on top (`bench_commits`' "terminal among 30 other windows" cost ~4 µs more than the
  window alone);
- the cleanup after each dispatch retained the list of every client's `wl_registry`, checking each
  against the pending destructors (+400 instructions per dispatch at 31 clients), although a
  registry can only end with its client.

## What

1. Every write to a client goes through `ClientStore::get_client_mut` (sending an event,
   destroying an object, dispatching the client's requests, posting an error, a global's
   removal). That call now lists the client's slot in `ClientStore::queued` (once, through a
   flag on the client), and `flush(None)` flushes only the listed clients; a client whose socket
   would block (or failed) stays listed for the next flush. `flush(Some(client))` is unchanged.
2. `State::cleanup` runs the registry pass only when a client died.

Behaviour is otherwise unchanged. The client side (`client_system`, libwayland-client) is not
touched.

## Upstream

A candidate for upstream (smithay/wayland-rs); offering it is the owner's call.

## Build inputs

The build script watches itself and the C shims it compiles when logging is enabled.
Cargo tracks Rust sources separately. Documentation edits can reuse the compositor build.

## Server diff against upstream

```diff
--- upstream/src/rs/server_impl/client.rs
+++ patched/src/rs/server_impl/client.rs
@@ -53,6 +53,8 @@
     pub(crate) id: InnerClientId,
     pub(crate) killed: bool,
     pub(crate) data: Arc<dyn ClientData>,
+    // lince (V-02): listed in its store's `queued` since it was last flushed.
+    queued: bool,
 }
 
 impl<D> Client<D> {
@@ -84,7 +86,7 @@
 
         data.initialized(ClientId { id: id.clone() });
 
-        Self { socket, map, debug, id, killed: false, last_serial: 0, data }
+        Self { socket, map, debug, id, killed: false, last_serial: 0, data, queued: false }
     }
 
     pub(crate) fn create_object(
@@ -699,11 +701,14 @@
     clients: Vec<Option<Client<D>>>,
     last_serial: u32,
     debug: bool,
+    // lince (V-02): slots of the clients reached mutably since their last flush — every write
+    // to a client goes through `get_client_mut` — so a flush visits these, not every client.
+    queued: Vec<usize>,
 }
 
 impl<D> ClientStore<D> {
     pub(crate) fn new(debug: bool) -> Self {
-        Self { clients: Vec::new(), last_serial: 0, debug }
+        Self { clients: Vec::new(), last_serial: 0, debug, queued: Vec::new() }
     }
 
     pub(crate) fn create_client(
@@ -741,11 +746,30 @@
         id: InnerClientId,
     ) -> Result<&mut Client<D>, InvalidId> {
         match self.clients.get_mut(id.id as usize) {
-            Some(&mut Some(ref mut client)) if client.id == id => Ok(client),
+            Some(&mut Some(ref mut client)) if client.id == id => {
+                if !client.queued {
+                    client.queued = true;
+                    self.queued.push(id.id as usize);
+                }
+                Ok(client)
+            }
             _ => Err(InvalidId),
         }
     }
 
+    // lince (V-02): flushes the listed clients; one whose socket would block stays listed.
+    pub(crate) fn flush_queued(&mut self) {
+        let mut queued = std::mem::take(&mut self.queued);
+        queued.retain(|&i| match self.clients.get_mut(i) {
+            Some(Some(client)) => {
+                client.queued = !client.killed && client.flush().is_err();
+                client.queued
+            }
+            _ => false,
+        });
+        self.queued = queued;
+    }
+
     pub(crate) fn cleanup(
         &mut self,
         pending_destructors: &mut Vec<PendingDestructor<D>>,
@@ -768,6 +792,7 @@
         self.last_serial
     }
 
+    #[allow(dead_code)] // lince (V-02): the flush walks `queued` instead.
     pub(crate) fn clients_mut(&mut self) -> impl Iterator<Item = &mut Client<D>> {
         self.clients.iter_mut().flat_map(|o| o.as_mut()).filter(|c| !c.killed)
     }
--- upstream/src/rs/server_impl/handle.rs
+++ patched/src/rs/server_impl/handle.rs
@@ -44,7 +44,11 @@
 
     pub(crate) fn cleanup<'a>(&mut self) -> impl FnOnce(&super::Handle, &mut D) + 'a {
         let dead_clients = self.clients.cleanup(&mut self.pending_destructors);
-        self.registry.cleanup(&dead_clients, &self.pending_destructors);
+        // lince (V-02): a registry ends only with its client (wl_registry has no destructor):
+        // without a dead client the pass over every client's registry finds nothing.
+        if !dead_clients.is_empty() {
+            self.registry.cleanup(&dead_clients, &self.pending_destructors);
+        }
         // return a closure that will do the cleanup once invoked
         let pending_destructors = std::mem::take(&mut self.pending_destructors);
         move |handle, data| {
@@ -67,9 +71,8 @@
                 Err(InvalidId) => Ok(()),
             }
         } else {
-            for client in self.clients.clients_mut() {
-                let _ = client.flush();
-            }
+            // lince (V-02): only the clients that may hold queued output.
+            self.clients.flush_queued();
             Ok(())
         }
     }
```
