# Stage 153 — Evaluate a folding observable

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-153` branch from origin/main.

## Selected method and acceptance bounds

Compare imported C-alpha coordinates with chain A of the deposited ubiquitin structure 1UBQ. Hold out alternate residues after rigid registration, report held-out RMSD in angstroms and ensemble spread. Up to 64 samples, 76 residues. The demonstration conformation is an authored perturbation. One local CPU core, 128 MiB, four tasks and 40 s wall time. Input limit 512 KiB. Report limit 192 KiB. [Reference](https://www.rcsb.org/structure/1UBQ)

## Builder handoff

Open **Score an imported conformation**. Run the bundled AlphaFold DB coordinates for residues 1–24 of the first ubiquitin repeat. Twelve odd residues determine the rigid fit. Twelve disjoint even residues determine the experimental comparison. The worker accepts additional samples with exact residue identities, reports individual distances and leaves between-sample uncertainty undefined for one sample. Import a local study JSON to compare additional models. No local predictor or sequence optimization is involved. Native runtime, quota, cancellation and measurements await CI.

Reference C-alpha coordinates are from RCSB PDB 1UBQ by Vijay-Kumar, Bugg and Cook, under the PDB archive's CC0 policy. Predicted coordinates derive from AlphaFold Protein Structure Database, model AF-P0CG47-F1 v6, under CC BY 4.0. The replay selects the first 24 C-alpha coordinates and converts the coordinate representation to JSON. [Prediction and attribution](https://alphafold.ebi.ac.uk/entry/P0CG47) · [AlphaFold DB citation](https://doi.org/10.1093/nar/gkab1061) · [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)
