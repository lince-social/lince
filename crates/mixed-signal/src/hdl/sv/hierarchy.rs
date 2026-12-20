//! Resolve parameters in the caller's scope. A child has its own local
//! namespace. Port drivers retain the instance line in the caller.
use super::*;
use syntax::Token;
type Parameters = BTreeMap<String, u32>;
type Ports = BTreeMap<String, (usize, Direction)>;

pub(super) fn elaborate(
    d: &mut Design,
    modules: &BTreeMap<String, &[Token]>,
    top: &str,
    parameters: Parameters,
) -> Result<(), String> {
    let mut e = Elaborator {
        d,
        modules,
        stack: vec![],
        budget: 262144,
    };
    e.module(top, String::new(), parameters)?;
    Ok(())
}
struct Elaborator<'a> {
    d: &'a mut Design,
    modules: &'a BTreeMap<String, &'a [Token]>,
    stack: Vec<String>,
    budget: usize,
}
fn parameter(p: &mut Parser<'_>, parameters: &mut Parameters) -> Result<(), String> {
    let _ = p.eat("int") || p.eat("integer");
    p.eat("unsigned");
    let name = p.ident()?;
    p.expect("=")?;
    let fallback = p.integer(u32::MAX as u64)? as u32;
    let n = parameters.remove(&name).unwrap_or(fallback);
    if p.locals.contains_key(&name)
        || p.instances.contains(&name)
        || p.constants
            .insert(name, Word::unsigned(32, n.into()))
            .is_some()
    {
        return Err(p.error("duplicate parameter"));
    }
    Ok(())
}
impl Elaborator<'_> {
    fn module(
        &mut self,
        name: &str,
        prefix: String,
        mut parameters: Parameters,
    ) -> Result<Ports, String> {
        let body = *self.modules.get(name).ok_or_else(|| {
            format!(
                "No module {name}. Available · {}",
                self.modules.keys().cloned().collect::<Vec<_>>().join(", ")
            )
        })?;
        if self.stack.len() >= 24 || self.stack.iter().any(|s| s == name) || prefix.len() > 160 {
            return Err(format!(
                "Recursive or too deep an instance path {prefix}{name}."
            ));
        }
        self.stack.push(name.to_string());
        self.budget = self
            .budget
            .checked_sub(body.len())
            .ok_or("Elaboration exceeds the native instance budget.")?;
        let mut p = Parser::new(body, prefix);
        if p.eat("#") {
            p.expect("(")?;
            p.expect("parameter")?;
            loop {
                parameter(&mut p, &mut parameters)?;
                if p.eat(")") {
                    break;
                }
                p.expect(",")?;
                p.eat("parameter");
            }
        }
        if let Some(n) = parameters.keys().next() {
            return Err(format!("No parameter {n} on {name}."));
        }
        let start = self.d.signals.len();
        self.d.parse_ports(&mut p)?;
        let ports: Ports = p
            .locals
            .iter()
            .filter_map(|(n, &id)| Some((n.clone(), (id, self.d.signals[id].direction?))))
            .collect();
        while !p.tokens.is_empty() {
            if p.eat("localparam") {
                parameter(&mut p, &mut Parameters::new())?;
                p.expect(";")?
            } else if self.modules.contains_key(p.head()) {
                self.instance(&mut p)?
            } else {
                self.d.statement(&mut p)?
            }
        }
        if self.d.signals.len() == start {
            return Err(format!("Empty module {name}."));
        }
        self.stack.pop();
        Ok(ports)
    }
    fn instance(&mut self, p: &mut Parser<'_>) -> Result<(), String> {
        let line = p.line();
        let module = p.ident()?;
        let mut parameters = Parameters::new();
        if p.eat("#") {
            p.expect("(")?;
            loop {
                p.expect(".")?;
                let name = p.ident()?;
                p.expect("(")?;
                let value = p.integer(u32::MAX as u64)?;
                p.expect(")")?;
                if parameters.insert(name, value as u32).is_some() {
                    return Err(p.error("duplicate parameter override"));
                }
                if p.eat(")") {
                    break;
                }
                p.expect(",")?;
            }
        }
        let instance = p.ident()?;
        if p.locals.contains_key(&instance)
            || p.constants.contains_key(&instance)
            || !p.instances.insert(instance.clone())
        {
            return Err(p.error("duplicate instance name"));
        }
        let mut ports = self.module(&module, format!("{}{instance}.", p.prefix), parameters)?;
        p.expect("(")?;
        if !p.eat(")") {
            loop {
                p.expect(".")?;
                let name = p.ident()?;
                let (id, dir) = ports.remove(&name).ok_or_else(|| {
                    p.error(&format!("unknown or duplicate port {instance}.{name}"))
                })?;
                self.d.signals[id].direction = None;
                p.expect("(")?;
                let expr = p.expression()?;
                p.expect(")")?;
                let width = self.d.signals[id].width;
                if expr.width(&self.d.values)? != width {
                    return Err(format!(
                        "Line {line} · match {} to {width} bits explicitly.",
                        self.d.signals[id].name
                    ));
                }
                match dir {
                    Direction::Input => self.d.driver(id, line, expr)?,
                    Direction::Output => {
                        let Expr::Ref(target) = expr else {
                            return Err(p.error("connect each instance output to a whole signal"));
                        };
                        self.d.driver(target, line, Expr::Ref(id))?
                    }
                }
                if p.eat(")") {
                    break;
                }
                p.expect(",")?;
            }
        }
        if let Some(n) = ports.keys().next() {
            return Err(format!("Line {line} · connect {instance}.{n}."));
        }
        p.expect(";")
    }
}
impl Design {
    pub(super) fn memory(
        &mut self,
        p: &mut Parser<'_>,
        local: String,
        base: usize,
    ) -> Result<(), String> {
        let a = p.integer(4095)? as usize;
        p.expect(":")?;
        let b = p.integer(4095)? as usize;
        p.expect("]")?;
        let count = a.max(b) + 1;
        if a.min(b) != 0 || base + count > 4096 {
            return Err(p.error("use a zero-based memory within 4096 total signals"));
        }
        let cell = self.signals[base].clone();
        self.ids.remove(&cell.name);
        p.arrays.insert(local, (base, count));
        self.signals.pop();
        self.values.pop();
        for n in 0..count {
            let name = format!("{}[{n}]", cell.name);
            self.ids.insert(name.clone(), base + n);
            self.signals.push(Signal {
                name,
                ..cell.clone()
            });
            self.values.push(Word::unknown(cell.width));
        }
        Ok(())
    }
}
