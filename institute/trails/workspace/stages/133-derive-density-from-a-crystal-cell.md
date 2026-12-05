# 133 · Crystal density and oriented material properties

Implementation revisions `138fef7f0` and `6a96bfdfb` on `stage-133` include the inline portion of 134. The silicon reference is at `30d3c4bae`. Both public calculations run synchronously in the caller. They take an evidence source, specimen revision and applicable conditions and return an owned candidate or an error. The caller owns material adoption and revision fencing.

## Cell density

`lince_specimen::properties::density::derive` accepts a stage-049 crystal, evidence and isotope-appropriate molar masses in g/mol keyed by atomic number. It uses one validated symmetry expansion of the unit cell, sums orbit multiplicity times occupancy per species, and converts the cell mass and triclinic cell volume to kg/m³. Its normal display identifies the result as ideal crystal density. Porosity, defects beyond the supplied occupancy and thermal expansion would require additional evidence. Missing masses and invalid overlapping occupancies prevent a candidate. The CIF reader and editor reject singular cell geometry.

The result retains per-cell counts, mass, volume and first-order density sensitivities to lengths, angles, source occupancies and shared masses. All symmetry images of a given site share its occupancy uncertainty. `independent_std_kg_m3` combines stated independent standard uncertainties in quadrature. An absent uncertainty on an influential input leaves the result unknown. Callers with correlated estimates can supply a covariance factorization to `correlated_std_kg_m3`. The first-order propagation assumes a fixed discrete crystallographic orbit and stated cell conditions.

## Elasticity

`lince_specimen::properties::elastic::Stiffness` accepts cubic constants or a symmetric positive-definite engineering stiffness matrix in Pa, MPa or GPa. The internal six-vector order is xx, yy, zz, yz, xz, xy. Kelvin coordinates scale both shear stress and shear strain by √2. A supplied right-handed orthonormal Cartesian orientation becomes an orthogonal Kelvin transformation. Cholesky supplies the stability check and compliance.

`report` shows the oriented tensor and a table of bulk, shear, Young's modulus and Poisson ratio for the uniform random aggregate. The Voigt estimate assumes uniform strain, Reuss uniform stress, and Hill is their midpoint in bulk and shear. For declared cubic crystals the table also shows the random-polycrystal Hashin–Shtrikman bounds using the two shear eigenmodes with weights 2/5 and 3/5, and the positive root of the Hershey–Kröner self-consistent cubic. The bulk modulus is exact under these assumptions. General engineering tensors explicitly report the cubic-only estimates as unavailable. [Hashin and Shtrikman, 1962](https://doi.org/10.1016/0022-5096(62)90005-4) · [Walpole, 1981](https://doi.org/10.1016/0020-7225(81)90120-8)

Single-crystal rotation changes the directional components. The isotropic aggregate projections are rotation invariant. For textured aggregates `average_texture` accepts up to 4096 discrete volume-weighted orientations and returns the Voigt, Reuss and Hill **tensors**. The uncertainty methods propagate declared stiffness covariance factors through rotation, compliance and aggregate projections, with an implicit derivative for the self-consistent root. Orientation and weights are treated as prescribed. Both specimen geometry and tensor data require their own evidence.

## Replay

From the repository root in the usual scratch HOME/XDG environment with output under the repository target directory:

```sh
cargo test --locked -p lince-specimen --test inline_properties --test silicon
cargo run --locked -p lince-specimen --example crystal_properties
```

The nonorthogonal cell has one C site and two half-occupied O images. Its density is 28 / (0.602214076 × 100√3) g/cm³ and drops to 20 / (0.602214076 × 100√3) when O occupancy is reduced to 0.25. Tests distinguish a changed revision, missing mass, invalid cell and absent uncertainty. The isotropic control gives K = 40 GPa, G = 30 GPa, E = 72 GPa and ν = 0.2 for each estimate. A common 1% stiffness uncertainty gives 1% in K, G and E and zero in ν. Two equally weighted orthotropic orientations give an xx stiffness of 90, 80 and 85 GPa in the texture estimates. Silicon constants, independent rotated references and attribution are in `crates/specimen/tests/silicon.rs`.

Formatting and whitespace checks passed. No local compilation, test execution or timing measurement was performed. Numerical results and the display replay await execution. These APIs implement the requested inline calculations and perform no job, worker, network or receipt operations. Integration with a material picker, study persistence and application to a downstream consumer belong to the provider/adoption stages.
