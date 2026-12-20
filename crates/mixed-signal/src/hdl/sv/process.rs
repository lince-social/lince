//! Nonblocking assignments sample one settled state per timestamp. Unknown
//! guards merge the possible writes bit by bit, including the hold path.
use super::*;

#[derive(Debug, Clone, Copy)]
struct Edge {
    id: usize,
    high: bool,
}
impl Edge {
    fn parse(p: &mut Parser<'_>) -> Result<Self, String> {
        let high = p.eat("posedge");
        if !high {
            p.expect("negedge")?
        }
        let name = p.ident()?;
        Ok(Self {
            id: p.index(&name)?,
            high,
        })
    }
    fn event(self, before: &[Word], now: &[Word]) -> Word {
        let (old, new) = (before[self.id], now[self.id]);
        let high = u64::from(self.high);
        if old == new
            || old.number() == Some(high)
            || new.number() == Some(1 - high)
            || (old.number().is_none() && new.number().is_none())
        {
            Word::unsigned(1, 0)
        } else if old.number().is_some() && new.number().is_some() {
            Word::unsigned(1, 1)
        } else {
            Word::unknown(1)
        }
    }
}
#[derive(Debug)]
pub(super) struct Process {
    clock: Edge,
    reset: Option<Edge>,
    body: Command,
    line: usize,
}
#[derive(Debug)]
enum Command {
    Block(Vec<Self>),
    If(Expr, Box<Self>, Box<Self>),
    Write {
        base: usize,
        count: usize,
        address: Option<Expr>,
        value: Expr,
    },
}
type Changes = BTreeMap<usize, Word>;
impl Command {
    fn parse(
        d: &Design,
        p: &mut Parser<'_>,
        ids: &mut BTreeMap<usize, usize>,
        depth: usize,
        budget: &mut usize,
    ) -> Result<Self, String> {
        if depth >= 24 || *budget == 0 {
            return Err(p.error("reduce clocked block size or depth"));
        }
        *budget -= 1;
        if p.eat("begin") {
            let mut block = vec![];
            while !p.eat("end") {
                block.push(Self::parse(d, p, ids, depth + 1, budget)?)
            }
            return Ok(Self::Block(block));
        }
        if p.eat("if") {
            p.expect("(")?;
            let guard = p.expression()?;
            guard.width(&d.values)?;
            p.expect(")")?;
            let yes = Self::parse(d, p, ids, depth + 1, budget)?;
            let no = if p.eat("else") {
                Self::parse(d, p, ids, depth + 1, budget)?
            } else {
                Self::Block(vec![])
            };
            return Ok(Self::If(guard, Box::new(yes), Box::new(no)));
        }
        let line = p.line();
        let name = p.ident()?;
        let (base, count, address) = if let Some(&(id, n)) = p.arrays.get(&name) {
            p.expect("[")?;
            let addr = p.expression()?;
            addr.width(&d.values)?;
            p.expect("]")?;
            (id, n, Some(addr))
        } else {
            (p.index(&name)?, 1, None)
        };
        p.expect("<=")?;
        let value = p.expression()?;
        value.width(&d.values)?;
        p.expect(";")?;
        for id in base..base + count {
            let s = &d.signals[id];
            if d.nets.contains(&id) {
                return Err(format!(
                    "Line {line} · declare {} as logic or reg for a clocked write.",
                    s.name
                ));
            }
            if s.direction == Some(Direction::Input) || s.operation.is_some() {
                return Err(format!("Line {line} · {} already has a driver.", s.name));
            }
            ids.insert(id, line);
        }
        Ok(Self::Write {
            base,
            count,
            address,
            value,
        })
    }
    fn reset_guard(&self, edge: Edge) -> bool {
        match self {
            Self::Block(list) if list.len() == 1 => list[0].reset_guard(edge),
            Self::If(Expr::Ref(id), ..) => edge.high && edge.id == *id,
            Self::If(Expr::Unary(op, arg), ..) => {
                !edge.high
                    && matches!(op.as_str(), "!" | "~")
                    && matches!(arg.as_ref(),Expr::Ref(id) if edge.id==*id)
            }
            _ => false,
        }
    }
    fn schedule(&self, v: &[Word], pending: &mut Changes) {
        match self {
            Self::Block(list) => {
                for cmd in list {
                    cmd.schedule(v, pending)
                }
            }
            Self::If(guard, yes, no) => {
                let g = guard.eval(v, 0).boolean();
                match g.number() {
                    Some(1) => yes.schedule(v, pending),
                    Some(_) => no.schedule(v, pending),
                    None => {
                        let mut alternative = pending.clone();
                        yes.schedule(v, pending);
                        no.schedule(v, &mut alternative);
                        for (&id, w) in pending.iter_mut() {
                            *w = g.select(*w, alternative.remove(&id).unwrap_or(v[id]));
                        }
                        for (id, w) in alternative {
                            pending.insert(id, g.select(v[id], w));
                        }
                    }
                }
            }
            Self::Write {
                base,
                count,
                address,
                value,
            } => {
                let width = v[*base].width;
                let word = value.eval(v, width).resized(width);
                match address.as_ref().map_or(Some(0), |a| a.eval(v, 0).number()) {
                    Some(i) if i < *count as u64 => {
                        pending.insert(*base + i as usize, word);
                    }
                    Some(_) => (),
                    None => {
                        for i in *base..*base + *count {
                            let prior = pending.get(&i).copied().unwrap_or(v[i]);
                            pending.insert(i, Word::unknown(1).select(word, prior));
                        }
                    }
                }
            }
        }
    }
}
impl Design {
    pub(super) fn process(&mut self, p: &mut Parser<'_>, line: usize) -> Result<(), String> {
        p.expect("@")?;
        p.expect("(")?;
        let clock = Edge::parse(p)?;
        let reset = if p.eat("or") || p.eat(",") {
            Some(Edge::parse(p)?)
        } else {
            None
        };
        p.expect(")")?;
        let mut ids = BTreeMap::new();
        let mut budget = 256;
        let body = Command::parse(self, p, &mut ids, 0, &mut budget)?;
        if ids.is_empty() {
            return Err(p.error("empty clocked process"));
        }
        if reset.is_some_and(|e| !body.reset_guard(e)) {
            return Err(format!(
                "Line {line} · start with if (reset) for posedge or if (!reset) for negedge asynchronous reset."
            ));
        }
        for (id, op) in ids {
            self.signals[id].operation = Some(op)
        }
        self.processes.push(Process {
            clock,
            reset,
            body,
            line,
        });
        Ok(())
    }
    fn root(&self, edge: Edge, line: usize) -> Result<usize, String> {
        let mut id = edge.id;
        while let Some(Expr::Ref(source)) = self.continuous.get(&id) {
            id = *source;
        }
        if self.signals[id].direction != Some(Direction::Input)
            || self.signals[id].width != 1
            || self.signals[edge.id].width != 1
        {
            return Err(format!(
                "Line {line} · {} must come directly from a single-bit input.",
                self.signals[edge.id].name
            ));
        }
        Ok(id)
    }
    pub(super) fn check_clocks(&self) -> Result<(), String> {
        for p in &self.processes {
            let root = self.root(p.clock, p.line)?;
            if let Some(edge) = p.reset {
                if self.root(edge, p.line)? == root {
                    return Err(format!("Line {} · separate clock and reset.", p.line));
                }
            }
        }
        Ok(())
    }
    pub fn clocks(&self) -> BTreeSet<&str> {
        self.processes
            .iter()
            .filter_map(|p| self.root(p.clock, p.line).ok())
            .map(|id| self.signals[id].name.as_str())
            .collect()
    }
    pub(super) fn sample_edge(&mut self, before: &[Word]) {
        let mut next = vec![];
        for process in &self.processes {
            let clock = process.clock.event(before, &self.values);
            let reset = process.reset.map_or(Word::unsigned(1, 0), |e| {
                if before[e.id] != self.values[e.id]
                    && self.values[e.id].number() == Some(u64::from(e.high))
                {
                    // An asserted asynchronous reset is decisive even at t=0.
                    Word::unsigned(1, 1)
                } else {
                    e.event(before, &self.values)
                }
            });
            let trigger = clock.binary("|", reset, 1);
            if trigger.number() == Some(0) {
                continue;
            }
            let mut writes = Changes::new();
            process.body.schedule(&self.values, &mut writes);
            for (id, value) in writes {
                next.push((id, trigger.select(value, self.values[id])))
            }
        }
        if !next.is_empty() {
            for (id, value) in next {
                self.values[id] = value
            }
            self.settle()
        }
    }
}
