# Cell storage and subscriptions

- [ ] Request full rows by key for live cards in a relation view while keeping summary data for the rest. Check a noncontiguous selection in a large graph.
- [ ] Separate interactive edits from bulk subscription traffic. Measure typing latency and recovery after the backlog limit is reached in an optimized build.
- [ ] Coalesce full-body database writes during typing while retaining each accepted edit in the journal. Interrupt the process before a flush and verify exact recovery.
- [ ] Store text history sizes with document snapshots and measure the first read after reopening a large document.
- [ ] Measure idle workers and cache use with discovery on and off, before and after a blob transfer. Reduce unnecessary blob workers without delaying cleanup or lowering transfer throughput.
- [ ] Compare binary sizes with optional speech, machine learning and network services excluded. Identify which dependencies can be optional while preserving the default desktop behavior.
- [ ] Release unused composition documents, templates and signals when the last instance closes. Test repeated open and close, including a check that finishes after its document is gone.
