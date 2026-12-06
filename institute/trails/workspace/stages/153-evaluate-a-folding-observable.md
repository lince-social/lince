# Stage 153 — Evaluate a folding observable

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-153` branch from origin/main.

## Selected method and acceptance bounds

Compare imported C-alpha coordinates with chain A of the deposited ubiquitin structure 1UBQ. Hold out alternate residues after rigid registration, report held-out RMSD in angstroms and ensemble spread. Up to 64 samples, 76 residues. The demonstration uses an imported geometric prediction for the positions of even residues, constructed solely from their two odd neighbors. One local CPU core, 128 MiB, four tasks and 40 s wall time. Input limit 512 KiB. Report limit 192 KiB. [Reference](https://www.rcsb.org/structure/1UBQ)

## Builder handoff

Open **Score an imported conformation**. Run the supplied midpoint predictions over residues 1–25. Thirteen odd residues determine registration, and twelve disjoint even residues provide experimental endpoints. The independent reference is the withheld measured C-alpha position of each even residue. Review site-level differences and the ensemble RMSD. For additional independent predictions, supply local study JSON with each sample’s source and matched residue identities. A one-sample result leaves between-sample uncertainty undefined.

The fixture uses geometric interpolation, which is a limited conformation prediction. No whole-protein sequence prediction or learning procedure is implied. A previously computed full-structure prediction can be supplied with the same input schema. Native runtime, quota, cancellation and desktop measurements await CI.

Experimental coordinates come from RCSB PDB 1UBQ by Vijay-Kumar, Bugg and Cook under the PDB archive CC0 policy. The fixture contains the deposited C-alpha positions and a separately generated midpoint prediction. [Deposition](https://www.rcsb.org/structure/1UBQ)
