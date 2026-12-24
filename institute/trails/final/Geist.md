# Geist

[Final](README.md) · [Acceptance criteria](../../../crates/cell/GEIST-ACCEPTANCE.md) · [Focused checks](../../../.github/scripts/geist_focus.sh)

## Complete the software audit

- [ ] Inspect [integration with acceptance](https://github.com/lince-social/lince/actions/runs/51628823680). Verify that the worker runs under its enforced process limits. Check staging, cancellation and rail splitting through the engineering worker, including refusal and reopening the resulting bench. Check all 64 comparison trials and both desktop and optimized results.
- [ ] Verify and retain all four receipts from **one successful attempt**. A partial run or a mix of attempts leaves this open.

After [integration](../../../.github/workflows/geist.yml) succeeds with acceptance enabled, run the [verified downloader](../../../.github/scripts/geist_download.py) from the repository root. Replace both identifiers together for a new revision.

```sh
run=51628823680
revision=eabb9ef1b3ea85c385101b7ff2ee728320c5e705
python3 -IB .github/scripts/geist_download.py "$run" audit "$revision"
```

Retain the four receipts and `audit.json` under `target/geist-audit/` with the run, attempt, revision and receipt hashes. Require 27 passing contracts with none skipped, all 16 groups evidenced, complete software and native coverage, no unresolved source or case gaps and zero optimized or desktop differences. If evidence is missing or mixed, collect a fresh complete run.

For a local reproduction follow the focused checks in the Nix shell. Use the actual `lince-interface` executable as `LINCE_GEIST_TEST_WORKER` and leave `LINCE_MCP_TEST_BIN` unset. Keep [Park display measurements](Park.md) separate and on hold.
