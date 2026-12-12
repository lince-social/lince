"""Generate a local comparison record for the bundled 1UBQ deposition only.

Run offline with Python 3, numpy and blake3. Redirect stdout to a JSON file
for the study's "Compare deposited observations" control. Use the default six
summarised modes, or choose --modes 3 or --modes 10 to match the study panel.
The fit includes every non-rigid mode regardless of the number summarised.

S. Vijay-Kumar, C. E. Bugg and W. J. Cook, PDB 1UBQ, revision 1.3.
https://doi.org/10.2210/pdb1ubq/pdb
Archive bytes from https://files.rcsb.org/download/1UBQ.cif
CC0 1.0 under https://www.wwpdb.org/about/usage-policies

The only measurements compared are deposited alpha-carbon B_iso_or_equiv.
The prediction is the diagonal trace of the static unit-spring compliance.
Construct the contact extension matrix and use LAPACK SVD through NumPy.
This avoids the production Hessian assembly and symmetric eigensolver.
"""

import argparse
import hashlib
import json
from pathlib import Path

import blake3
import numpy as np

SOURCE = Path(__file__).resolve().parents[1] / "data" / "1ubq-v1.3.cif"
SHA256 = "056f98710cb2b36f633c45e41902a02eb446e82871da21ff2dd44f74a56ca0f6"


def observation_rows(raw):
    # The pinned entry has one unquoted, space-separated ATOM row per line.
    # Refuse any replacement input rather than inferring another file's layout.
    if hashlib.sha256(raw).hexdigest() != SHA256:
        raise ValueError("Expected unmodified 1UBQ revision 1.3 archive bytes")
    sites = {}
    for line in raw.decode("utf-8").splitlines():
        if not line.startswith("ATOM "):
            continue
        fields = line.split()
        if fields[2:4] != ["C", "CA"]:
            continue
        residue = int(fields[8])
        if (fields[4] != "." or fields[6] != "A" or fields[20] != "1"
                or residue in sites):
            raise ValueError("Ambiguous alpha-carbon selection")
        sites[residue] = [float(fields[k]) for k in (10, 11, 12, 14)]
    if sorted(sites) != list(range(1, 77)):
        raise ValueError("Expected all 76 residues of chain A")
    rows = np.array([sites[i] for i in sorted(sites)], dtype=np.float64)
    if not np.isfinite(rows).all():
        raise ValueError("Incomplete deposited measurements")
    # Match the specimen storage precision before doing all arithmetic in f64.
    return rows[:, :3].astype(np.float32).astype(np.float64), rows[:, 3]


def reference(summaries):
    raw = SOURCE.read_bytes()
    xyz, observed = observation_rows(raw)
    left, right = np.triu_indices(len(xyz), k=1)
    axes = xyz[right] - xyz[left]
    lengths = np.linalg.norm(axes, axis=1)
    selected = lengths <= 15.0
    unit = axes[selected] / lengths[selected, None]
    rows = np.arange(len(unit))
    extension = np.zeros((len(unit), len(xyz), 3))
    extension[rows, left[selected]] = -unit
    extension[rows, right[selected]] = unit
    _, sigma, vectors = np.linalg.svd(extension.reshape(len(unit), -1), full_matrices=False)
    # Singular values squared are the stiffness eigenvalues. Apply the same
    # relative cutoff to distinguish rigid motion from the retained subspace.
    keep = sigma ** 2 >= 1e-6 * sigma[0] ** 2
    contributing = int(keep.sum())
    zero = xyz.size - contributing
    if zero != 6:
        raise ValueError(f"Six rigid modes required, found {zero}")
    compliance = vectors[keep] / sigma[keep, None]
    predicted = np.square(compliance.reshape(contributing, len(xyz), 3)).sum(axis=(0, 2))
    correlation = float(np.corrcoef(predicted, observed)[0, 1])
    return {
        "accession": "1UBQ",
        "revision": "1.3 (2024-02-14)",
        "attribution": "S. Vijay-Kumar, C. E. Bugg, W. J. Cook · doi.org/10.2210/pdb1ubq/pdb",
        "licence": "wwPDB CC0 1.0",
        "source_blake3": blake3.blake3(raw).hexdigest(),
        "independent_reference": f"NumPy {np.__version__} contact matrix SVD, model 1 chain A",
        "cutoff_angstrom": 15.0,
        "modes": summaries,
        "contributing_modes": contributing,
        "zero_modes": zero,
        "contacts": len(unit),
        "matched": len(observed),
        "pearson_r": correlation,
        # Absolute Pearson-r agreement between two f64 numerical methods using
        # the same input precision. This is not a goodness-of-fit threshold.
        "tolerance": 1e-6,
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--modes", choices=(3, 6, 10), type=int, default=6)
    print(json.dumps(reference(parser.parse_args().modes), allow_nan=False, indent=2))
