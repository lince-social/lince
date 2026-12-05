# 120 · Run analog and digital parts on one clock

The branch `stage-120` extends the 071 native solver with the `lince-mixed-signal` consumer. Revision `8980ec831` supplies the versioned dialect and passive import. Revision `de4629065` supplies the mixed-signal stepping domain and replay cases.

## Run boundary

`Circuit::new` checks the evaluator and dialect and builds one electrically connected native group. The bus definition identifies its supply, reference, observed line, original elements, hysteresis limits and stable driver source IDs. Use `port_for` to map an output driver to a kernel input. Add the circuit to `lince_kernel::Master`, send typed integer commands or connect another domain, and advance the master. The evaluator takes time from the group's integer nanoseconds. The kernel agenda orders the digital commands. Volts are relative to the declared reference.

The evaluator is `lince-network-solver/0.1.0`. The native dialect is `lince-mixed-signal/1`. The exchange dialect `spice-passive/1` accepts one bounded ASCII SPICE subcircuit of R, C and L with SI values and documented SPICE multipliers. The importer requires explicit pin order, source revision, origin and reuse terms before lowering an instance to 071 elements. The shipped smoke fixture covers one imported divider. Additional model references and separate external-evaluator runs belong with each imported model.

## Drive and observation

| Command | Push-pull output | Open-drain output |
| --- | --- | --- |
| 0 | Conduct to reference | Conduct to reference |
| 1 | Conduct to supply | Release |
| X | Both paths at their off resistance, voltage and receiver reading unknown | Same |
| Z | Release | Release |

Each path has a finite on or off resistance. The circuit solves the loading of every driver and passive pull-up together. Drive switches change resistance at an event. Capacitive rise and fall follow the actual network. The digital bus resolves the strongest active class. An empty class resolves to Z, a single known polarity wins, and opposite polarities or X in the winning class give X. The independent receiver reads high at or above the upper threshold, low at or below the lower threshold, and retains its previous reading between them. An unknown initialization in the band stays X. A contended bus or an unknown commanded source masks the receiver as X.

A trial 071 integration locates the next threshold crossing within a bounded communication window. Its accepted state advertises the crossing to the 044a master. Intermediate observations preserve the trial's starting state so sampling does not change that crossing. A crossing has source ID zero, ahead of simultaneous drive commands at microstep zero. Equal-stamp commands follow insertion order. The solver processes all due commands and publishes the settled line. An instantaneous threshold change due to those commands is recorded on the next microstep. Failure rolls back the point, parks the domain, and raises its failure output. The master rejects zero-delay feedback through the typed ports.

The domain retains 512 committed trace entries. `write_vcd` emits the resolved bus, receiver and command lines at their kernel timestamps with a 1 ns timescale. A wrapped trace reports incomplete history. A quiescent group has no wake-up until its next input. The supported boundary is one monitored line, up to 64 drivers, at most 65,536 queued commands, and the 071 limit of 512 unknowns and 4,096 stamped elements. Voltage thresholds assume the same fixed reference as the solver. The 071 step size and bracketed-crossing accuracy apply.

## Merger replay

Run in the standard scratch HOME and XDG environment from the checkout root.

```sh
cargo test --locked -p lince-mixed-signal
(cd crates/mixed-signal/tests/fixtures && ngspice -n -b divider.cir)
```

The mixed-signal fixture releases a 10 Ω open-drain driver into a 1 kΩ pull-up at 5 V. Its accepted low level is 0.049505 V within 0.1 µV. Release gives 5 V within 0.1 µV. Opposing 10 Ω push-pull drivers produce 2.5 V and X. With an initially discharged 1 µF load the rising 2.5 V crossing is at 693147 ns within 200 ns. Two digital edges at that crossing are ordered by source ID and survive a snapshot/restore replay. A separate case delivers a real crossing to a second domain through a kernel wire. The external passive reference is a 6 V, 2 kΩ/1 kΩ divider and should read 2 V and −2 mA at the source.

The checked-in evidence sources are `crates/mixed-signal/tests/bus.rs`, `tests/dialect.rs` and `tests/fixtures/` in the same crate. Formatting, manifest inspection and whitespace checks were performed. Numerical results, runtime limits and external reference measurements await CI or the external replay. This branch supplies the evaluator API. Desktop scope, worker admission, library catalogue, custom model editing and firmware remain with their owning stages.
