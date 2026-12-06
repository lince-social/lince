# Stage 188 — Run firmware for another MCU architecture

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-188` branch from origin/main.

## Method selection

**avr-gpio/1**. Candidate additional architecture is an ATmega328P AVR8 digital GPIO subset. Gate selection against the 122 RISC-V image, worker and independently checked pins. Version every admitted instruction and port.

Independent reference. Pin a generated AVR instruction fixture with independent 16 MHz cycle table and GPIO direction/port transitions. Verify against Atmel AVR instruction-set encodings; explicitly reject unsupported peripherals and opcodes.

Admission and acceptance. Bound image size, instruction budget and output retention. Keep RAM, PC and port state per instance. No silicon timing claim outside these instructions.

## Handoff

The earlier RISC-V branch e4d544dd9 passed the isolated devices and restart check in [GitHub Actions run 47546895401](https://github.com/lince-social/lince/actions/runs/47546895401). The new confined M8 method uses the in-tree AVR8 subset assembler and interpreter. The laboratory accepts assembly or an AVR ELF32 little-endian executable (one reset-at-zero flash segment, ≤32 KiB). No toolchain install is required. The image is immutable per run. DDRB and PORTB reset to zero. All eight pins begin released. The output model covers push-pull digital pins, excludes pull-ups and uses no SRAM, EEPROM or interrupts. Covered instructions are NOP, BREAK, RJMP, SBI and CBI. Each run retains at most 1024 edges and executes at most 65536 instructions. Cancel interrupts the confined worker.

Replay “Assemble and run” on the default program. Its compiled target words 9a20 9a28 0000 9828 9598 are compared to the independently specified reference. Expected PB0 output is low at 125 ns, high at 250 ns and low at 437.5 ns. “Check peripheral refusal” supplies an unsupported I/O address. RJMP -1 exercises the instruction quota. Desktop and CI replay on this branch remain pending.
