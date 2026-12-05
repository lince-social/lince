# Stage 123 — Edit a firmware program and reload it

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-123` branch cut from origin/main.

## Implementation handoff

`lince-firmware-build` assembles the declared RV32I subset to little-endian executable ELF with a bounded instruction and source budget. It needs no host compiler, file access or execution permission. The editor tracks source and ELF SHA-256, reports line diagnostics, checks revision and the accepted event boundary, and publishes a new image only after its loader succeeds. The stdin/stdout example provides an artifact interchange path. CI replay is `cargo test --locked -p lince-firmware-build`.

The stage 122 MCU runtime and its native firmware panel are absent on the inspected main revision. Simulator load/reset, actual pin traces, graphical editing and source debugging therefore remain open. The assembler accepts straight-line addi, lui, sw and ebreak at the declared address. It does not claim support for C or a complete embedded toolchain.
