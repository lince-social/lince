use super::*;
use lince_kernel::{Advanced, Clock, Entry, Snapshot, StepError, What};

impl Circuit {
    fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            profile: self.profile,
            model: self.model.clone(),
            state: self.group.get_state(),
            commands: self.commands.clone(),
            sensed: self.sensed,
            agenda: self.agenda.clone(),
            trace: self.trace.clone(),
            forecast: self.forecast.clone(),
            fault: self.fault,
            last_stamp: self.last_stamp,
        }
    }

    fn restore(&mut self, s: &Checkpoint) -> Result<(), Failure> {
        self.group.set_state(&s.state)?;
        self.commands.clone_from(&s.commands);
        self.sensed = s.sensed;
        self.agenda.clone_from(&s.agenda);
        self.trace.clone_from(&s.trace);
        self.fault = s.fault;
        self.last_stamp = s.last_stamp;
        self.forecast.clone_from(&s.forecast);
        Ok(())
    }

    fn point(&mut self, time: Time) -> Result<u32, Failure> {
        let mut work = 0;
        let mut crossing = None;
        if self.forecast.as_ref().is_some_and(|f| f.time == time) {
            let f = self.forecast.take().expect("forecast matched");
            self.group.set_state(&f.state?)?;
            crossing = f.crossing;
            work += 1;
        } else if self.now() < time {
            if let Some(f) = &self.forecast {
                // Every incidental sample starts at the same numerical anchor.
                // Render cadence and unrelated master points cannot perturb a
                // future crossing or a driver edge's initial conditions.
                self.group.set_state(&f.origin)?;
            }
            let step = self.group.advance_to(time)?;
            work = u32::try_from(step.steps).unwrap_or(u32::MAX);
        }

        if self.forecast.is_some() && self.agenda.peek().is_none_or(|p| p.stamp.time != time) {
            return Ok(work);
        }
        if let Some(level) = crossing {
            self.agenda.push(
                Stamp::new(time, 0, 0),
                0,
                Job::Deliver {
                    port: SENSE,
                    value: level.value(),
                },
                None,
            );
        }
        while self
            .agenda
            .peek()
            .is_some_and(|entry| entry.stamp.time == time)
        {
            let p = self.agenda.pop().expect("peeked event");
            let Job::Deliver { port, value } = p.job else {
                unreachable!("only bus events scheduled")
            };
            let logic = Logic::decode(value).expect("admitted four-state value");
            if port == SENSE {
                self.sensed = logic;
            } else {
                let index = usize::from(port - INPUT);
                let d = &self.model.drivers[index];
                if self.commands[index] != logic {
                    let drive = d.drive(logic);
                    for (id, rail) in self.paths[index].into_iter().zip([Logic::Low, Logic::High]) {
                        self.group
                            .edit(self.group.revision(), id, d.model(drive, rail))
                            .map_err(|error| Failure::Numeric {
                                source: Some(d.source),
                                error,
                            })?;
                    }
                    self.commands[index] = logic;
                }
            }
            self.last_stamp = Some(p.stamp);
            self.trace.push(Entry {
                id: p.id,
                stamp: p.stamp,
                node: p.node,
                what: What::Input { port, value },
                cause: p.cause,
            });
            work = work.saturating_add(1);
        }
        // Simultaneous driver updates form one accepted electrical solution.
        // Sample algebraic jumps as well as continuous threshold crossings.
        let old = self.sensed;
        self.sense_voltage()?;
        if old != self.sensed {
            let parent = self.last_stamp.unwrap_or(Stamp::new(time, 0, 0));
            let stamp = if parent.time == time {
                parent.after(0, 0)
            } else {
                Stamp::new(time, 0, 0)
            };
            let cause = self
                .trace
                .iter()
                .last()
                .filter(|e| e.stamp.time == time)
                .map(|e| e.id);
            let id = self.agenda.push(
                stamp,
                0,
                Job::Deliver {
                    port: SENSE,
                    value: self.sensed.value(),
                },
                cause,
            );
            let published = self.agenda.pop().expect("present receiver event");
            debug_assert_eq!(published.id, id);
            self.trace.push(Entry {
                id,
                stamp,
                node: 0,
                what: What::Input {
                    port: SENSE,
                    value: self.sensed.value(),
                },
                cause,
            });
            self.last_stamp = Some(stamp);
        }
        self.predict()?;
        Ok(work)
    }
}

impl Stepping for Circuit {
    fn name(&self) -> &str {
        "Mixed-signal bus"
    }
    fn clock(&self) -> Clock {
        Clock::EVENTS
    }
    fn ports(&self) -> &[Port] {
        &self.ports
    }
    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        (INPUT..self.ports.len() as PortId)
            .flat_map(|p| [SENSE, BUS, VOLTS, FAILED].map(|out| (p, out)))
            .collect()
    }
    fn now(&self) -> Time {
        self.group.time_ns()
    }
    fn next_due(&self) -> Option<Time> {
        if self.fault.is_some() {
            return None;
        }
        self.forecast
            .as_ref()
            .map(|f| f.time)
            .into_iter()
            .chain(self.agenda.peek().map(|p| p.stamp.time))
            .min()
    }
    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        if port < INPUT {
            return Err(StepError::NotAnInput(port));
        }
        let driver = self
            .model
            .drivers
            .get(usize::from(port - INPUT))
            .ok_or(StepError::NoSuchPort(port))?;
        let logic = Logic::decode(value).ok_or(StepError::WrongType {
            port,
            expected: Ty::Int,
        })?;
        if let Err(error) = self.schedule(self.now(), driver.source, logic) {
            self.fault = Some(error);
        }
        Ok(())
    }
    fn output(&self, port: PortId) -> Option<Value> {
        if port == FAILED {
            return Some(Value::Bool(self.fault.is_some()));
        }
        if self.fault.is_some() {
            return None;
        }
        match port {
            SENSE => Some(self.receiver().value()),
            BUS => Some(self.resolved().value()),
            VOLTS if !self.commands.contains(&Logic::X) => self.voltage().ok().map(Value::Real),
            _ => None,
        }
    }
    fn advance_to(&mut self, target: Time) -> Advanced {
        let mut work = 0u32;
        while target >= self.now() && self.fault.is_none() {
            let due = self.next_due();
            if self.now() == target && due != Some(target) {
                break;
            }
            let point = due.unwrap_or(target).min(target);
            if self.forecast.is_none() && self.group.quiescent() && due.is_none_or(|t| t > point) {
                // An observer asking for a sleeping group's output only moves
                // its accepted integer time. No solver or agenda is copied.
                self.group
                    .advance_to(point)
                    .expect("forward sleeping group");
                break;
            }
            let before = self.checkpoint();
            match self.point(point) {
                Ok(n) => work = work.saturating_add(n),
                Err(err) => {
                    // Failed electrical candidates cannot consume a drive or
                    // publish its trace. Reset/restore may retry this point.
                    self.restore(&before).expect("own solver checkpoint");
                    self.fault = Some(err);
                }
            }
            if point == target {
                break;
            }
        }
        Advanced {
            reached: self.now(),
            work,
        }
    }
    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.now(),
            hash: self.state_hash(),
            state: Box::new(self.checkpoint()),
        }
    }
    fn set_state(&mut self, s: &Snapshot) -> Result<(), StepError> {
        let cp = s
            .state
            .downcast_ref::<Checkpoint>()
            .ok_or(StepError::ForeignSnapshot)?;
        if cp.profile != self.profile || cp.model != self.model {
            return Err(StepError::ForeignSnapshot);
        }
        self.restore(cp).map_err(|_| StepError::ForeignSnapshot)
    }
    fn state_hash(&self) -> u64 {
        let mut hash = self.group.get_state().fingerprint();
        let mut put = |v: u64| {
            for b in v.to_le_bytes() {
                hash = (hash ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
            }
        };
        put(self.profile as u64);
        put(self.model.low_volts.to_bits());
        put(self.model.high_volts.to_bits());
        put(self.model.line);
        for (d, command) in self.model.drivers.iter().zip(&self.commands) {
            put(u64::from(d.source));
            put(d.strength as u64);
            put(d.stage as u64);
            put(d.on_ohms.to_bits());
            put(d.off_ohms.to_bits());
            put(*command as u64);
        }
        if let Some(f) = &self.forecast {
            put(f.origin.fingerprint());
            put(f.time);
            if let Ok(s) = &f.state {
                put(s.fingerprint());
            }
            put(f.crossing.map_or(4, |v| v as u64));
        }
        put(self.trace.written());
        for e in self.trace.iter() {
            put(e.id);
            put(e.stamp.time);
            put(u64::from(e.stamp.micro));
            put(u64::from(e.stamp.source));
            put(e.cause.unwrap_or(u64::MAX));
            if let What::Input {
                port,
                value: Value::Int(n),
            } = e.what
            {
                put(u64::from(port));
                put(n as u64);
            }
        }
        put(self.sensed as u64);
        put(self.agenda.next_id());
        for p in self.agenda.sorted() {
            put(p.id);
            put(p.stamp.time);
            put(u64::from(p.stamp.micro));
            put(u64::from(p.stamp.source));
            if let Job::Deliver {
                port,
                value: Value::Int(n),
            } = p.job
            {
                put(u64::from(port));
                put(n as u64);
            }
        }
        if let Some(s) = self.last_stamp {
            put(s.time);
            put(u64::from(s.micro));
            put(u64::from(s.source));
        }
        if let Some(f) = self.fault {
            for b in format!("{f:?}").bytes() {
                put(u64::from(b));
            }
        }
        hash
    }
}
