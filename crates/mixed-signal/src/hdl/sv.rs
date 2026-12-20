//! Explicit, bounded elaboration of a synthesizable unsigned subset.
//! The small structural evaluator remains available alongside these blocks.
mod expr;
mod hierarchy;
pub mod pixels;
mod process;
mod syntax;
pub mod timeline;
mod word;
use expr::Expr;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use syntax::Parser;
pub use syntax::identifier;
pub use word::Word;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    Input,
    Output,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signal {
    pub name: String,
    pub width: u8,
    pub direction: Option<Direction>,
    pub declaration: usize,
    pub operation: Option<usize>,
}
#[derive(Default, Debug)]
pub struct Design {
    signals: Vec<Signal>,
    ids: BTreeMap<String, usize>,
    values: Vec<Word>,
    nets: BTreeSet<usize>,
    continuous: BTreeMap<usize, Expr>,
    order: Vec<usize>,
    processes: Vec<process::Process>,
}
impl Design {
    pub fn parse(source: &str, top: &str) -> Result<Self, String> {
        Self::with_parameters(source, top, BTreeMap::new())
    }
    pub fn with_parameters(
        source: &str,
        top: &str,
        parameters: BTreeMap<String, u32>,
    ) -> Result<Self, String> {
        let tokens = syntax::lex(source)?;
        let modules = syntax::modules(&tokens)?;
        let mut d = Self::default();
        hierarchy::elaborate(&mut d, &modules, top, parameters)?;
        d.compile()?;
        d.check_clocks()?;
        Ok(d)
    }
    fn signal(
        &mut self,
        p: &mut Parser<'_>,
        width: u8,
        direction: Option<Direction>,
    ) -> Result<usize, String> {
        let line = p.line();
        let name = p.ident()?;
        let path = format!("{}{name}", p.prefix);
        let id = self.signals.len();
        if id >= 4096
            || path.len() > 180
            || self.ids.insert(path.clone(), id).is_some()
            || p.instances.contains(&name)
            || p.constants.contains_key(&name)
            || p.locals.insert(name, id).is_some()
        {
            return Err(format!(
                "Line {line} · duplicate signal {path} or design exceeds the native limit."
            ));
        }
        self.signals.push(Signal {
            name: path,
            width,
            direction,
            declaration: line,
            operation: None,
        });
        self.values.push(Word::unknown(width));
        Ok(id)
    }
    fn parse_ports(&mut self, p: &mut Parser<'_>) -> Result<(), String> {
        p.expect("(")?;
        let mut spec = None;
        if !p.eat(")") {
            loop {
                let dir = if p.eat("input") {
                    Some(Direction::Input)
                } else if p.eat("output") {
                    Some(Direction::Output)
                } else {
                    None
                };
                if let Some(dir) = dir {
                    let variable = !p.eat("wire") && (p.eat("logic") || p.eat("reg"));
                    p.eat("unsigned");
                    spec = Some((dir, p.width()?, variable))
                }
                let (dir, width, variable) =
                    spec.ok_or_else(|| p.error("use ANSI input and output declarations"))?;
                let id = self.signal(p, width, Some(dir))?;
                if !variable {
                    self.nets.insert(id);
                }
                if p.eat(")") {
                    break;
                }
                p.expect(",")?;
            }
        }
        p.expect(";")
    }
    fn driver(&mut self, id: usize, line: usize, expr: Expr) -> Result<(), String> {
        let signal = &mut self.signals[id];
        if signal.direction == Some(Direction::Input) || signal.operation.is_some() {
            return Err(format!(
                "Line {line} · {} already has a driver.",
                signal.name
            ));
        }
        expr.width(&self.values)
            .map_err(|e| format!("Line {line} · {e}"))?;
        signal.operation = Some(line);
        self.continuous.insert(id, expr);
        Ok(())
    }
    fn statement(&mut self, p: &mut Parser<'_>) -> Result<(), String> {
        let line = p.line();
        if p.eat("always_ff") || p.eat("always") {
            return self.process(p, line);
        }
        if p.eat("assign") {
            let name = p.ident()?;
            let id = p.index(&name)?;
            p.expect("=")?;
            self.driver(id, line, p.expression()?)?;
        } else if matches!(p.head(), "wire" | "logic" | "reg") {
            let net = p.next()? == "wire";
            p.eat("unsigned");
            let n = p.width()?;
            loop {
                let local = p.head().to_owned();
                let id = self.signal(p, n, None)?;
                if net {
                    self.nets.insert(id);
                }
                if p.eat("[") {
                    if net {
                        return Err(p.error("declare a memory as logic or reg"));
                    }
                    self.memory(p, local, id)?;
                } else if p.eat("=") {
                    if !net {
                        return Err(p.error("variable initialization is unsupported. Use a reset or a continuous assignment"));
                    }
                    self.driver(id, line, p.expression()?)?
                }
                if !p.eat(",") {
                    break;
                }
            }
        } else {
            return Err(p.error("unsupported native construct"));
        }
        p.expect(";")
    }
    /// Schedule drivers once, with a precise refusal before any stimulus.
    fn compile(&mut self) -> Result<(), String> {
        let mut waiting = vec![0; self.signals.len()];
        let mut consumers = vec![Vec::new(); self.signals.len()];
        let mut ready = BTreeSet::new();
        for (id, sig) in self.signals.iter().enumerate() {
            if sig.direction == Some(Direction::Input)
                || (sig.operation.is_some() && !self.continuous.contains_key(&id))
            {
                continue;
            }
            let Some(expr) = self.continuous.get(&id) else {
                return Err(format!(
                    "Line {} · {} has no driver.",
                    sig.declaration, sig.name
                ));
            };
            let mut refs = BTreeSet::new();
            expr.reads(&mut refs);
            for source in refs {
                if self.continuous.contains_key(&source) {
                    consumers[source].push(id);
                    waiting[id] += 1;
                }
            }
            if waiting[id] == 0 {
                ready.insert(id);
            }
        }
        while let Some(id) = ready.pop_first() {
            self.order.push(id);
            for &next in &consumers[id] {
                waiting[next] -= 1;
                if waiting[next] == 0 {
                    ready.insert(next);
                }
            }
        }
        if let Some(id) = waiting.iter().position(|n| *n != 0) {
            let s = &self.signals[id];
            return Err(format!(
                "Line {} · combinational loop feeding {}.",
                s.operation.unwrap_or(s.declaration),
                s.name
            ));
        }
        Ok(())
    }
    pub fn signals(&self) -> &[Signal] {
        &self.signals
    }
    pub fn ports(&self) -> impl Iterator<Item = &Signal> {
        self.signals.iter().filter(|p| p.direction.is_some())
    }
    pub fn id(&self, name: &str) -> Result<usize, String> {
        self.ids
            .get(name)
            .copied()
            .ok_or_else(|| format!("No signal {name}."))
    }
    pub fn read(&self, name: &str) -> Result<Word, String> {
        Ok(self.values[self.id(name)?])
    }
    pub fn drive(&mut self, name: &str, value: Word) -> Result<(), String> {
        let id = self.id(name)?;
        let p = &self.signals[id];
        if p.direction != Some(Direction::Input)
            || value.width != p.width
            || (value.bits | value.x | value.z) & !word::mask(p.width) != 0
            || value.x & value.z != 0
            || value.bits & (value.x | value.z) != 0
        {
            return Err(format!("Choose a {}-bit input to drive {name}.", p.width));
        }
        self.values[id] = value;
        Ok(())
    }
    pub fn settle(&mut self) {
        for &id in &self.order {
            let n = self.signals[id].width;
            self.values[id] = self.continuous[&id].eval(&self.values, n).resized(n)
        }
    }
}
