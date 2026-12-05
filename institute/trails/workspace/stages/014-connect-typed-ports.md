# Stage 014 — handoff note (agent, 2026-12-05)

Notes beside `014-connect-typed-ports.lingua`, which agents do not edit. Branch `stage-014`, cut
from `main`. **Nothing here was compiled or run by the agent**: the swarm's rule forbids local
builds, so the code, the unit tests and the driver case wait for CI (`stage-checks.yml`) and the
manager's run. The stage is not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Typed ports (D04.5, M6.R1, 04.T07) | `crates/kernel/src/ports.rs` | `Port`: a stable number in its interface, a name, a `Direction` (in, out, terminal), a `Kind` (`Signal(Data)`, `Stream(format)`, `Terminal(Domain)`), an accepted `Mapping` (`Exact`, `Scale`) and whether it is required. `Port::across` and `Port::through` give the quantities with their units; a terminal takes them from the stage 075a domain table (`lince_network_solver::domains::Domain::ports`), so there is one vocabulary of domains. A signal or stream has no through quantity. `Interface::new` checks distinct numbers and names, terminals only of a physical domain, units the kernel reads (`units::unit`) and feedthrough from an input to an output |
| The connection check | `ports::Bench::check`, `accept`, `connect`, `disconnect` | Run before anything is accepted; a refusal is a `Refused` whose `endpoints()` names the offending ports. Refused: terminals of different domains; a signal or stream joined to a terminal, or a signal to a stream (no conversion is guessed: a truth value never becomes an electrical source); two outputs or two inputs; a second writer on an input; a unit of another dimension, or another unit of the same dimension when the reading port takes its own unit only; a stream of another format; a connection with no delay that closes a loop through the devices' feedthrough (named port by port, as 044a names its zero-delay loops); a proposal checked at an older revision |
| Sign convention | module documentation of `ports.rs`, `ports::convention`, `Node::holds` | Across values are equal at a node; each terminal's through value is positive from the node into its device, so through values at a node sum to zero. Loops of terminals are allowed (R0167). `Bench::nodes` gives the nodes terminals form; `Node::holds` checks values against the convention |
| Shared query path | `ports::Bench::query(&Select)`, `Row`, `Row::line` | All ports, one device's, one port, or a domain's (signals for `Domain::Signal`), with direction, kind, across and through quantities with units, mapping, required and connection count. The editor's lines come only from it |
| Fixture B42 bench | `ports::b42()` | Supply, two occurrences of one Sensor interface, Gate (either input reaches its output at once), Lamp (with electrical terminals and a thermal `case`), Light, Camera (focus in mm, its own unit only; an `rgba8` frame stream), Monitor, Actuator (target in mm, scaled; a translation `carriage`) |
| Native connection editor | `crates/interface/src/driver/panel/ports.rs`, `panel.rs` (`Page::Ports`, the "Typed ports" button beside "Physical prototype") | A page of the Laboratory panel, made as stage 115's prototype page with the same `look` controls. Pick a device, then a port ("Selected: …" shows its query row), then another port: "Ready: …" with "Sign convention: …" and "Accept connection", or "Refused before acceptance: …" with "Offending endpoints: …" and nothing to accept. "Delay: none / 1 ms" sets a signal's delay. Connections are listed with "Disconnect N"; nodes and unconnected required ports below |
| Driver case | `crates/interface/cases/workspace-014-typed-ports.case`, in `BUNDLED`, tag `workspace` | The replay below |

`lince-kernel` gains the dependency `lince-network-solver` (a path crate with no dependencies);
`Cargo.lock` was edited by hand for that edge.

## Completion checks and what covers them

| Check | Covered by | Notes |
| --- | --- | --- |
| 1. Connect compatible B42 ports | `ports::tests::compatible_b42_ports_connect` (a reader picked first still connects from its writer; m into a scaled mm port is ×1000; a stream of the same format); `panel::ports::tests::the_editor_connects_compatible_ports_and_names_refused_endpoints`; case steps 1–2 | |
| 1. Unsupported conversion named before acceptance | `an_unsupported_conversion_names_both_endpoints_before_acceptance` (m into a mm-only port; a truth value into a length; revision and connections unchanged); `units_of_different_dimensions_never_convert`; the editor test; case | |
| 1. Forbidden cycle named before acceptance | `a_forbidden_cycle_is_refused_with_its_loop_named` (the loop `Gate.out → Sensor A.enable → Sensor A.detected → Gate.a → Gate.out`; with a 1 ms delay the feedback is accepted); `a_self_loop_through_a_gate_is_named`; case | |
| 2. Across/through pair: the editor states the sign convention | `terminals_of_one_domain_state_the_sign_convention` (the statement, a node of three terminals, `Node::holds` with a balanced and two broken sets of values, a terminal loop allowed, a duplicate refused); the editor test; case | |
| 2. A pair from different domains refused | `terminals_of_different_domains_and_signals_on_terminals_are_refused` (electrical with thermal, translation with electrical, a signal with a terminal, a stream with a signal); the editor test; case | |
| 2. A signal port is the case with no through quantity | `a_signal_port_is_the_case_with_no_through_quantity` (query rows of a signal, a terminal and a scaled input; a signal connection's convention says "no through quantity"; query selections by device and domain); case ("Selected: Sensor A.detected · … · no through quantity") | |

Also: `a_second_writer_a_stale_proposal_and_directions_are_refused`,
`required_ports_without_connections_are_listed`, `interfaces_that_do_not_hold_together_are_refused`,
`factors_and_delays_read_short`.

## Replay

```sh
cargo test --locked -p lince-kernel ports
cargo test --locked -p lince-interface panel::ports
lince-interface drive crates/interface/cases/workspace-014-typed-ports.case
```

In the program: Information → **Laboratory** → **Typed ports**. Expected, in order:

1. **Sensor A** → **Sensor A.detected** → **Gate** → **Gate.a**: "Ready: Sensor A.detected → Gate.a ·
   truth value, no conversion" and "Sign convention: Signal: across Signal value (truth value), no
   through quantity; …". **Accept connection** lists "Connection 1 · …". Then **Gate.out** →
   **Lamp** → **Lamp.on**, accepted as connection 2.
2. **Sensor A.distance** → **Camera.focus**: "Refused before acceptance: Unsupported conversion:
   Sensor A.distance (m) → Camera.focus (mm): Camera.focus takes mm only" and "Offending endpoints:
   Sensor A.distance, Camera.focus". No Accept button.
3. **Gate.out** → **Sensor A.enable**: "Refused before acceptance: A forbidden cycle with no delay:
   Gate.out → Sensor A.enable → Sensor A.detected → Gate.a → Gate.out", the four ports named.
4. **Supply.+** → **Lamp.+**: "Ready: Supply.+ — Lamp.+ · one electrical node" and "Sign convention:
   Electrical: Voltage (V) equal at the node; Current (A) positive into each device at its
   terminal, summing to zero at the node". Accepted: "Electrical node: Supply.+, Lamp.+".
5. **Supply.+** → **Lamp.case**: "Refused before acceptance: Different domains: Supply.+ is
   Electrical, Lamp.case is Thermal".

Observed: not run. Evidence will be the case's report and its pictures `workspace-014-refused-cycle`
and `workspace-014-typed-ports`.

## Remaining limits

- **Not on the one store.** The bench lives in memory in the Laboratory page, as stage 115's
  prototype does. Interfaces and connections are not yet a model document's data: adding them to
  `DocOp`, the codec and the tree columns of `crates/journal/src/model` belongs to whoever owns that
  schema now (005d is in flight on another branch), and 04.P04's save, reopen and cross-selection
  wait for it. The types were kept plain values so that encoding them needs no change to the check.
- **Mappings.** Only exact and linear unit scaling. Explicit, versioned adapters (a threshold that
  makes a truth value of a quantity, R0165's adapters) are not built; anything else is refused.
- **Terminal units are fixed by the domain table** (SI). A terminal in another unit is not
  expressible.
- **Signal cycles** are checked through declared feedthrough with no delay; a connection with a
  delay breaks a loop. Scheduling or solving an accepted delayed loop is the kernel's (044a) and,
  for terminals, the domain solver's (071). No solver starts here.
- **Diagnostics** cover unconnected required ports only. Deleted internal terminals, the one active
  writer per governed output across alternative models and model mappings of 04.P04 are later work.
- **Case layout.** The page sits under the Laboratory panel's other rows. The case clicks device and
  port buttons near the top of the page; if a control falls outside the panel's visible scroll
  area, the driver reports it hidden and the case needs a `wheel` step.
- **Completion boxes** and the handoff line on the card are the owner's to fill in the `.lingua`.

## Least sure to compile

- `crates/kernel/src/ports.rs`: `Bench::summary`'s `self.port(..).map(|p| &p.kind)` matched as
  `Ok(Kind::Terminal(domain))`; `Bench::nodes`'s `if let Ok(Port { kind: Kind::Terminal(domain), .. })`
  against `Result<&Port, Refused>`; the let-chains in `check` and `query`.
- `crates/interface/src/driver/panel.rs`: the second `OnceCell` (`editor`) inferred from
  `get_or_init` inside the effect, as the prototype's `bench` is.
- `crates/interface/src/driver/panel/ports.rs`: `Editor::accept` passed as the `impl Fn(&mut Editor)
  -> Result<(), String>` action.
