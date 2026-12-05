//! Export the committed digital trace on its original integer time base.
use super::*;
use lince_kernel::What;
use std::io::{self, Write};

fn bit(v: Logic) -> char {
    match v {
        Logic::Low => '0',
        Logic::High => '1',
        Logic::Z => 'z',
        Logic::X => 'x',
    }
}

impl Circuit {
    /// Write commands, resolved drive and receiver state. VCD uses the same
    /// nanoseconds as the kernel. Equal-time changes retain kernel order.
    /// A wrapped ring cannot reproduce the initial segment.
    pub fn write_vcd(&self, mut out: impl Write) -> io::Result<()> {
        if self.trace.wrapped() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "mixed-signal trace has wrapped",
            ));
        }
        writeln!(out, "$timescale 1ns $end\n$scope module bus $end")?;
        writeln!(
            out,
            "$var wire 1 r receiver $end\n$var wire 1 b resolved $end"
        )?;
        let mut commands = Vec::new();
        for d in &self.model.drivers {
            writeln!(out, "$var wire 1 d{} driver_{} $end", d.source, d.source)?;
            commands.push(d.initial);
        }
        let mut sensed = self.initial_sense;
        let mut bus = self.resolve(&commands);
        let mut receiver = Self::read_receiver(bus, &commands, sensed);
        writeln!(
            out,
            "$upscope $end\n$enddefinitions $end\n#0\n$dumpvars\n{}r\n{}b",
            bit(receiver),
            bit(bus)
        )?;
        for (d, c) in self.model.drivers.iter().zip(&commands) {
            writeln!(out, "{}d{}", bit(*c), d.source)?;
        }
        writeln!(out, "$end")?;
        let mut events = self.trace.iter().peekable();
        let mut time = 0;
        while let Some(first) = events.peek() {
            let stamp = first.stamp;
            if time != stamp.time {
                time = stamp.time;
                writeln!(out, "#{time}")?;
            }
            // The electrical ports publish the settled value for a microstep.
            while let Some(e) =
                events.next_if(|e| (e.stamp.time, e.stamp.micro) == (stamp.time, stamp.micro))
            {
                let What::Input { port, value } = e.what else {
                    continue;
                };
                let state = Logic::decode(value).expect("bus trace value");
                if port == SENSE {
                    sensed = state;
                } else {
                    commands[usize::from(port - INPUT)] = state;
                    writeln!(out, "{}d{}", bit(state), e.stamp.source)?;
                }
            }
            let next = self.resolve(&commands);
            if next != bus {
                bus = next;
                writeln!(out, "{}b", bit(bus))?;
            }
            let next = Self::read_receiver(bus, &commands, sensed);
            if next != receiver {
                receiver = next;
                writeln!(out, "{}r", bit(receiver))?;
            }
        }
        if self.now() > time {
            writeln!(out, "#{}", self.now())?;
        }
        Ok(())
    }
}
