# 075a · Open the table of physical domains

Implementation `2b29e7250` on `stage-075a` builds on the stage 071 network solver. Open **Laboratory → Domains** to visit the Domains Castle in the Showoff. Its scrollable table lists port variables and units, the node and domain laws, and each registered model’s assumptions, analyses, reference checks and exhibits. Selecting **Electrical** opens the divider bench, which computes the output voltage and source current. **Back to domains** returns to the table. The regular Showoff includes the same Castle on new workspaces.

## Provider boundary

The model registry, port vocabulary and executable exhibits are in `crates/network-solver/src/domains/`. The table reads the registry on the Content thread. A provider can publish a descriptor through `lince_interface::register_domain_model` while the table is open. Displayed reductions come from the descriptor. No delivered model registers a reduction.

The electrical provider registers both ideal sources, resistor, capacitor, inductor, switch and diode from 071. Translation, hydraulics and stock register their B54 examples. Signal awaits stage 045, rotation awaits 129 and thermal awaits 148. Their rows show **Models absent**. Two analytic networks exercise the expected rotation and thermal equations in B54 without advertising production motor or thermal models.

## B54 replay

Run in CI with its scratch HOME and XDG directories and the repository Cargo target directory.

```sh
cargo test --locked -p lince-network-solver --test domains
cargo run --locked -p lince-interface -- drive crates/interface/cases/workspace-domains.case
```

Each physical fixture calls stage 071’s `groups` and `advance_to` with electrical slots carrying the corresponding across and through variables. Each time series checks the initial state and three independently calculated closed-form values. In the table below, time is in seconds.

| Fixture | Closed-form reference | Absolute tolerance |
| --- | --- | --- |
| Electrical RC | 5 × (1 − exp(−t/0.001)) | 0.0005 V |
| Thermal mass | 293.15 + 40 exp(−t/2) | 0.005 K |
| Flywheel | 10 exp(−t/2) | 0.002 rad/s |
| Damped spring | Position (1 + 2t) exp(−2t), velocity −4t exp(−2t) | 0.0005 m and 0.0005 m/s |
| Equal tanks | Gauge pressures 1000 × (1 ± exp(−t)), pipe flow exp(−t) | 0.3 Pa and 0.0003 m³/s |
| Stock | 3 + 2t | 1e−9 kg |

The divider’s two 1 kΩ arms across a 5 V source should give 2.5 V at the output and −2.5 mA into the positive supply terminal. The native case selects the electrical row and checks both readings. The registry test removes and restores the stock descriptor and checks absent provider rows.

Rustfmt and whitespace checks passed. Runtime accuracy, the native replay and resource measurements remain unverified under the requested no-compilation workflow.
