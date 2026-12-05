# Stage 135 — handoff note (agent, 2026-12-05)

These notes sit beside `135-run-an-experiment-on-a-standalone-specimen.lingua`, which agents do
not edit. The stage is **not passed**. The code was written without compiling or running it (the
swarm's rule), so CI compiles it. Nothing below was measured on the owner's machine. The expected
values come from a separate Python run of the same model and solver, done while writing the code
(see "Reference values").

## What was built

| Where | What | Plan item |
| --- | --- | --- |
| `crates/laboratory` (`lince-laboratory`, new) | The study crate: `specimen`, `eigen`, `enm`, `study`, `report` and `bounded` | 17.T04, D17.4, D17.6 |
| `laboratory::specimen` | Opens a PDBx/mmCIF file as its own root through 049's reader. It takes the first model's alpha carbons (carbon only, so a calcium ion named `CA` is skipped), one per residue (the more occupied alternate), and each one's B-factor. The source's identity is its BLAKE3 hash. The cap is 1,000 residues | R0014, 17.M03 |
| `laboratory::eigen` | All eigenpairs of a dense symmetric matrix: Householder reduction, then implicit QL (EISPACK `tred2`/`tql2`, ported from JAMA). Eigenvectors are stored as rows | D17.4 |
| `laboratory::enm` | ANM over alpha carbons. One spring stiffness, a cutoff, the 3N×3N Hessian and its zero modes (six when rigid). Each non-trivial mode gets its eigenvalue, collectivity and the residue that moves most. Predicted fluctuations are Σ\|u\|²/λ. Also Pearson's r, the scale fitted through the origin, the stiffness γ it implies at T, and mode overlap | D17.4 |
| `laboratory::study` | The protocol. **Measurement**: consecutive Cα–Cα distances against the trans-peptide reference of 3.80 ± 0.05 Å, with breaks and cis-like steps counted apart, and Rg beside 2.2 N^0.38 Å. **Control** run at 15 Å and a **condition** run at 8, 10, 13 or 18 Å, each correlated with the file's B-factors. Optional **replicas** (0, 32 or 1,024, within a work budget per size) on coordinates perturbed by σ = √(B/8π²), from a fixed seed. **Comparison**: Δr and the overlap of each low mode. A worker method, `laboratory.normal-modes`, answers in JSON | 17.T04, B18 (control and changed condition, replica counts) |
| `laboratory::report` | Lines, a CSV table per residue, and the B-factor profile as 640×220 RGBA (the file's, the control's and the condition's) | 17.M03 plots and export |
| `laboratory::bounded` | Runs a study in a bounded worker. The source goes in as sealed memory and the conditions as parameters. The limits are sized to the specimen: 96 MiB plus six (3N)² f64 matrices, one core, 4 tasks, 60 s up to 200 residues. All of it stays under the architecture's Laboratory ceiling (1 GiB). The answer is adopted by hash, and the worker's identity is the method, the version, the trust and the limits | D17.6, M8.R1, M8.R5 |
| `lince-worker` (058a) | **Registered methods.** A program's own pure functions run as `Job::Method { name, input, parameters }` through `child::main_with(&[Method])`. The answer goes to staging as `answer` and is adopted by hash. `main()` is `main_with(&[])`. The crate's test worker registers `reverse`, and there is a new test in `tests/b53.rs` | M8.R1 |
| `lince-specimen` (049) | `Entry::b_factor(&SiteId)` reads `_atom_site.B_iso_or_equiv`. The change only adds; the rest of the reader is unchanged | D17.4 (the file's reference) |
| `lince-interface` | **"Protein study"**, a Castle placed from the Laboratory's shelf or the store (kind `laboratory.study`). It has "Specimen file" and "Open specimen", then "Cutoff", "Modes" and "Replicas" (the conditions), then "Run study", "Cancel", "Reopen retained result" and "Export results". Below come the B-factor profile picture and the status lines. A run starts the worker from this program on its own thread. Cancel ends it, and the retained result stays. The retained result is the answer's bytes, its hash and the worker's identity, saved with the placement. A reopened study checks that hash before it shows the result. Export writes JSON and CSV to the temporary directory. `bounded-worker` in both programs now registers `lince_laboratory::METHODS` | 17.W02, the stage card's completion checks |

The specimen is a root. It has no parent object, material, scene or represented amount: the
Castle is the study's document, and its settings hold the conditions and the retained result.
Stage 051's own workspace for a protein is not built here.

**The bundled specimen is not a deposited entry.** `crates/laboratory/data/hairpin.mmcif` is an
authored 36-residue helix-loop-helix, alpha carbons only, with Cα–Cα steps of 3.80 Å. Residue 9
has two alternate sites (0.60 and 0.40), and chain B is a calcium ion. Its B-factors follow a rule
stated in the file: B = 12 + 0.18 d² Å², where d is the distance from the centroid. They were not
measured. That exercises everything end to end, but it does **not** prove D17.4's "compare with
experimental B-factors". The real check needs a deposited entry. 1UBQ (ubiquitin, 76 residues) or
1CRN (crambin, 46 residues) would do; wwPDB files are CC0. Opening it by path in "Specimen file"
gives the real check. Published ANM comparisons report moderate correlations with crystallographic
B-factors, roughly 0.5 to 0.7 across proteins; record the value found. Nothing was downloaded
here: a download needs the owner's permission.

## How to replay

```bash
cargo test -p lince-laboratory                      # unit tests and tests/b18.rs (bounded worker)
cargo test -p lince-worker                          # includes the registered-method test
cargo test -p lince-specimen
cargo test -p lince-interface driver::study
cargo xtask workspace showcase <new-directory>      # includes workspace-135-protein-study.case
```

`crates/interface/cases/workspace-135-protein-study.case` (tag `workspace`, in `BUNDLED`) runs these steps:

1. Opens the Laboratory and places "Protein study", then waits for the specimen line.
2. Runs the study and waits for "Completed in a bounded worker: laboratory.normal-modes …".
3. Expects the measurement, control and condition lines.
4. Sets Replicas to 1,024, runs again and cancels, then waits for "Cancelled: the retained result stays …".
5. Reopens the retained result ("Reopened …" with its source and worker) and exports it.

## Reference values (fixture, Python check of the same model)

| Quantity | Expected | Test |
| --- | --- | --- |
| Cα–Cα mean / breaks / cis-like | 3.8015 Å / 0 / 0 (agrees with 3.80 ± 0.05) | `study::tests` |
| Rg / compact reference | 9.809 Å / 8.587 Å | `study::tests` |
| Control 15 Å: contacts, zero modes, r, γ | 428, 6, 0.8535, 0.675 kcal mol⁻¹ Å⁻² at 300 K | `study::tests`, `tests/b18.rs` |
| Lowest mode at 15 Å | λ = 0.21046 γ, peak residue index 18 | `study::tests` |
| Condition 10 Å: contacts, r | 220, 0.8529 | `study::tests` |
| Condition 8 Å | 8 zero modes: reported not rigid | `study::tests` |
| Known spectra | tridiag(−1, 2, −1); triangle 1.5, 1.5, 3; pair 2; straight chain 2 − 2cos(kπ/4) with 9 zero modes | `eigen::tests`, `enm::tests` |

## Places least sure to compile

- `crates/interface/src/driver/study.rs`: the `serde_json::json!` with `"results": *results`, the
  `Bounded` destructuring in `finished`, and the closures' `Send` bounds on the study thread
  (`Bounded`, `Results`, `Arc<Cancel>`).
- `crates/laboratory/src/eigen.rs`: the `split_at_mut` row rotations, and clippy's
  `needless_range_loop` (advisory).
- `crates/worker/src/child.rs`: the `fn` pointer field of `Method` (`fn(&[u8], &[u8]) -> …`), its
  const table in `lince_laboratory::METHODS`, and calling it with `&Vec<u8>`.
- Cargo.lock was edited by hand: there is a new `lince-laboratory` entry (blake3, lince-specimen,
  lince-worker, serde, serde_json, tempfile), and `lince-interface` now lists it.

## Remaining

- Compile, lint and run, then fix what CI reports.
- The real-protein check: a deposited entry opened by path, with its r recorded here (see above).
- D17.4's "sparse eigen-solver": the solver is dense and O(N³), so the cap is 1,000 residues.
  Lanczos with shift and invert for the lowest modes, plus a sparse Hessian, is the step for
  larger specimens. The predicted B-factors would then need either many modes or a sparse
  solve of the pseudo-inverse diagonal.
- Measure the worker's memory peak and wall time on the fixture and on a 1,000-residue entry, and
  replace the sized limits with measured caps (the architecture asks the first stage of the
  cluster to do so).
- Join stage 018's admitted pool (`Lease::new`). The study reserves from a pool of its own size,
  as 058a's Workers page does.
- D17.5 (a result as content under the key of operator, inputs and parameters, adopted in the
  one store) belongs to 136. Here the answer's hash and the placement's settings hold it.
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
