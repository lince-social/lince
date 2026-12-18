### The solid evaluator is AGPL-3.0-only

`bin/lince-cad-brepkit` is Lince's solid evaluator: the separate program Lince runs, confined, to
build and measure a part's solids (method `cad.solids/1`). It links brepkit 4.12.9, which is
licensed under the GNU Affero General Public License, version 3 only, so `lince-cad-brepkit` is
conveyed under **AGPL-3.0-only**.

- Licence text: `share/licenses/brepkit/LICENSE.txt` in each archive.
- Source offer: `share/licenses/brepkit/SOURCE.txt` in each archive. The Corresponding Source is
  the Lince source at the revision in the archive's `revision` file
  (https://github.com/lince-social/lince, `crates/laboratory/cad-workers/brepkit` and the path
  dependencies its `Cargo.toml` names) and the brepkit 4.12.9 crates from crates.io.
- Lince itself keeps its MIT licence. It does not link brepkit: it starts `lince-cad-brepkit` as
  a separate program over the `lince-worker` protocol.
