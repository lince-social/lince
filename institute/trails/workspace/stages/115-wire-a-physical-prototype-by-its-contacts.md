# Stage 115 · Wire a physical prototype by its contacts

Branch `stage-115` extends the stage 066 contact identities. ECAD implementation revision `31b43715a` contains the typed command path, bench fixture, persistence, terminal entry and contract cases.

## Laboratory replay

Open **Physical prototype** from the native Laboratory. Select **Seat U1**, choose **bb.E1**, and accept the preview. Seat U2 on **socket.1**, then use **New jumper** to join **bb.A1** and **socket.post1**. The jumper's **Set bend** and endpoint controls author distinct commands. **Inspect contact** shows the realized terminal membership. The panel keeps this example in memory. The native case is `crates/interface/cases/workspace-115-prototype.case`. Runtime verification is pending CI.

## Bench and commands

The 2.54 mm bench has 62 named contacts. The breadboard has four rows of two electrically separate five-hole strips, a 7.62 mm centre gap and two four-hole rails split between rows 2 and 3. Each of the four socket positions connects to its own jumper post. Six separate perfboard lands accept explicit solder bridges between orthogonal neighbours. Extraction starts from 22 independently connected groups. Connectivity assumes ideal contacts.

`lince_ecad::prototype::Prototype` pins one validated schematic document and revision. Each seat anchors a canonical logical terminal on a named hole and rotates the package footprint by quarter-turns. All through-hole terminals must fit separate free holes on the same surface. The numeric snap query returns a possible contact and reports equidistant candidates as ambiguous. A terminal or jumper tip occupies one hole. Solder joins the undersides of perfboard lands.

`Command` covers insert, reseat, removal, jumper attachment and detachment, endpoint changes, styling and solder bridges. `preview` returns the projected pin movements, realized graph and old-to-new net correspondence. `accept` checks the expected revision and commits the complete edit. A rejected or cancelled draft preserves accepted state. Undo restores a prior assembly as a new revision. Save and reopen retain stable identities and check the source revision. The same command enum supports numeric entry and serialized agent requests. The caller supplies the authorized editing session.

Every realized net uses the existing ECAD `Net` and occurrence-scoped `Pin` types. Hole membership and pin bindings remain available for inspection. `Design::select` resolves each pin to its intended net, symbol pin, footprint pad and optional model terminal. Selection can therefore follow one identity from the seated package back to the intended schematic. Insulated bend points and colour are independent of the conductor endpoints.

## Exact replay

Run the leaf fixture in CI with the normal repository target and a scratch HOME/XDG environment.

```sh
cargo test --locked -p lince-ecad --test prototype
cargo run --locked -p lince-ecad --example prototype
```

The interactive console accepts these commands, one per line.

```text
seat 1 11 bb.E1 0
accept
seat 2 11 socket.1 0
accept
wire 8 bb.A1 socket.post1
accept
pin 1 11
pin 2 11
bend 8 FF0000 4000000 9000000 25000000 9000000
accept
nets
save
```

Both selected pins should resolve to the same realized net and to schematic net 1, SIGNAL. The two interior route points change the wire display while retaining those endpoints. The console writes the saved prototype as JSON. `load` accepts that JSON on the same line. `holes`, `nets` and `pin` inspect the accepted circuit. Numeric and JSON edits both preview first and wait for `accept`; `cancel` discards the pending edit.

The cases in `crates/ecad/tests/prototype.rs` compare independently named groups, rotated socket assignments, occupied and incomplete insertions, stale revisions, split/merged nets, insulated crossings, unplug and undo, persistence, and perfboard bridge repair. Formatting and whitespace checks passed. Numerical contact impedance, prototype discrepancy diagnostics, PCB comparison and measured rendering/selection budgets belong to subsequent workbench stages. Runtime outcomes and timing remain pending CI.
