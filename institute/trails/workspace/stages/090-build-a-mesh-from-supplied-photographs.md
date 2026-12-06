# Stage 090 — Build a mesh from supplied photographs

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Build it on its own `stage-090` branch from origin/main, or from the branch of the earlier stage it depends on in the same strip (see the list in Workspace-Development.md §7, "Who builds which stage").

## Implementation handoff

Open **Reconstruct supplied photographs** in the native store. Select the absolute path of `crates/interface/src/photo_fixture/views.json`, enter a new glTF path, and run the worker. Review the face and inlier counts, residual, holes and scale, then accept and reopen the candidate. The supplied synthetic photographs depict textured strips at 6, 3 and 2 metres. The three withheld depth samples refer to those distances. An input without sufficient mutual features or geometric overlap should report its source names and feature counts.

The worker fits an essential matrix from mutually matched normalized corner patches, tests relative poses by cheirality, sweeps inverse depth, refines the local Gaussian depth likelihood and fuses samples by sparse brick and cell. The artifact retains source hashes, camera rotation and translation, a missing-sample bitmap and independent depth residuals. A measured baseline gives metric scale. Inputs are sealed for a confined worker, with cancellation and exclusive publication of the reviewed candidate.

Rust test sources cover calibrated camera translation and the fixture-to-glTF path. Static source formatting and diff checks were performed. Compilation, runtime replay and reference-laptop measurement are pending CI. This implementation accepts exactly two equally calibrated views, uses a CPU photometric sweep with local depth-likelihood fitting, and has no 3D Gaussian appearance optimizer, multi-camera bundle adjustment or remote CUDA route.
