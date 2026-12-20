//! A single-issue, multicycle implementation. Pipeline latches move only
//! at tick boundaries. The data bus holds its address through backpressure.
use super::*;
use decode::{Decoded, Fault, ResultBus};
use waveform::Edge;

pub(super) struct Core {
    pc: u32,
    pub registers: [u32; 32],
    system: Status,
    pub ram: Vec<u8>,
    pub loads: u32,
    pub wait_cycles: u32,
}
enum Stage {
    Fetch,
    Decode(u32),
    Execute(Decoded),
    Bus(Decoded, ResultBus, u8),
    Commit(Decoded, ResultBus),
    Trap(Option<u32>, Fault),
}
impl Core {
    pub fn reset(image: &Image) -> Self {
        Self {
            pc: 0,
            registers: [0; 32],
            system: Status::reset(),
            ram: image.ram.clone(),
            loads: 0,
            wait_cycles: 0,
        }
    }
    fn transfer(&mut self, image: &Image, e: &Experiment, bus: &mut Memory) -> Result<(), String> {
        if bus.write {
            let offset = (bus.address - RAM) as usize;
            let end = offset + bus.bytes as usize;
            self.ram[offset..end].copy_from_slice(&bus.data.to_le_bytes()[..bus.bytes as usize]);
        } else {
            let mut data = 0u32;
            for byte in 0..bus.bytes {
                let address = bus.address + u32::from(byte);
                let lane = if address < RAM {
                    let shift = (address % 4) * 8;
                    (image.rom[address as usize / 4] >> shift) as u8
                } else {
                    self.ram[(address - RAM) as usize]
                };
                data |= u32::from(lane) << (8 * byte)
            }
            self.loads += 1;
            if self.loads == e.load
                && let Some(bit) = e.flip_bit
            {
                if bit >= bus.bytes * 8 {
                    return Err(format!("Choose bit 0–{} for this load.", bus.bytes * 8 - 1));
                }
                data ^= 1u32 << bit
            }
            bus.data = data;
        }
        Ok(())
    }
    pub fn step(
        &mut self,
        image: &Image,
        e: &Experiment,
        irq: bool,
        warm: bool,
        wave: &mut Wave,
    ) -> Result<Outcome, String> {
        let pc = self.pc;
        if warm {
            wave.edge(Edge {
                phase: 6,
                pc,
                ..Edge::default()
            });
            self.registers = [0; 32];
            self.system = Status::reset();
            self.pc = 0;
            return Ok(Outcome {
                pc,
                instruction: None,
                next_pc: 0,
                event: Event::Reset,
                register: None,
                memory: None,
                system: self.system,
            });
        }
        let mut stage = if self.system.sample(irq) {
            Stage::Trap(None, Fault(IRQ, 0))
        } else {
            Stage::Fetch
        };
        loop {
            let mut edge = Edge {
                pc,
                ..Edge::default()
            };
            stage = match stage {
                Stage::Fetch => {
                    let word = image.rom.get((pc / 4) as usize).copied();
                    edge.instruction = word;
                    if pc & 3 != 0 {
                        Stage::Trap(None, Fault(0, pc))
                    } else if let Some(word) = word {
                        Stage::Decode(word)
                    } else {
                        Stage::Trap(None, Fault(1, pc))
                    }
                }
                Stage::Decode(w) => {
                    edge.phase = 1;
                    edge.instruction = Some(w);
                    Stage::Execute(Decoded::latch(w, &self.registers))
                }
                Stage::Execute(d) => {
                    edge.phase = 2;
                    edge.instruction = Some(d.word);
                    match d.execute(pc, self.system) {
                        Err(f) => Stage::Trap(Some(d.word), f),
                        Ok(out) => {
                            if let Some(a) = &out.access {
                                let wait = if !a.bus.write && self.loads + 1 == e.load {
                                    e.delay
                                } else {
                                    0
                                };
                                Stage::Bus(d, out, wait)
                            } else {
                                Stage::Commit(d, out)
                            }
                        }
                    }
                }
                Stage::Bus(d, mut out, remaining) => {
                    let access = out.access.as_mut().ok_or("Missing bus request.")?;
                    edge.phase = 3;
                    edge.instruction = Some(d.word);
                    if remaining > 0 {
                        self.wait_cycles += 1;
                        edge.memory = Some(access.bus);
                        Stage::Bus(d, out, remaining - 1)
                    } else {
                        self.transfer(image, e, &mut access.bus)?;
                        edge.memory = Some(access.bus);
                        edge.ready = true;
                        if !access.bus.write && d.rd != 0 {
                            let bits = 32 - 8 * access.bus.bytes;
                            let raw = access.bus.data;
                            let result = if access.signed {
                                (((raw << bits) as i32) >> bits) as u32
                            } else {
                                raw
                            };
                            out.register = Some((d.rd, result))
                        }
                        Stage::Commit(d, out)
                    }
                }
                Stage::Commit(d, out) => {
                    if let Some((rd, value)) = out.register {
                        self.registers[rd as usize] = value
                    }
                    self.pc = out.next;
                    self.system = out.system;
                    edge.phase = 4;
                    edge.instruction = Some(d.word);
                    edge.register = out.register;
                    edge.retire = true;
                    wave.edge(edge);
                    return Ok(Outcome {
                        pc,
                        instruction: Some(d.word),
                        next_pc: self.pc,
                        event: Event::Retire,
                        register: out.register,
                        memory: out.access.map(|x| x.bus),
                        system: self.system,
                    });
                }
                Stage::Trap(instruction, fault) => {
                    edge.phase = 5;
                    edge.instruction = instruction;
                    edge.cause = Some(fault.0);
                    let event = if fault.0 == IRQ {
                        Event::Interrupt
                    } else {
                        Event::Exception(fault.0)
                    };
                    self.pc = self.system.enter(pc, fault);
                    wave.edge(edge);
                    return Ok(Outcome {
                        pc,
                        instruction,
                        next_pc: self.pc,
                        event,
                        register: None,
                        memory: None,
                        system: self.system,
                    });
                }
            };
            wave.edge(edge)
        }
    }
}
