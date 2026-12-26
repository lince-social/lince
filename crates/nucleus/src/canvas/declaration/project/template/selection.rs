use super::Template;
use crate::script::{Evaluator, Host, Value};
use std::collections::BTreeMap;

struct Inputs<'a>(&'a BTreeMap<String, Vec<String>>);

impl Host for Inputs<'_> {
    fn call(&mut self, name: &str, args: &[Value]) -> Result<Value, String> {
        match (name, args) {
            ("query", [Value::Text(input)]) => {
                let ids = self
                    .0
                    .get(input)
                    .ok_or("Choose a declared Protein input.")?;
                Ok(Value::List(ids.iter().cloned().map(Value::Text).collect()))
            }
            _ => Err("Setup expressions can only query the reviewed Protein inputs.".into()),
        }
    }

    fn print(&mut self, _: &str) -> Result<(), String> {
        Err("Setup expressions cannot print.".into())
    }
}

impl Template {
    pub fn selections(&self) -> &BTreeMap<String, String> {
        &self.slots.selections
    }

    pub fn select(
        &self,
        lists: &BTreeMap<String, Vec<String>>,
    ) -> Result<BTreeMap<String, String>, String> {
        if lists.iter().any(|(name, values)| {
            self.inputs().get(name) != Some(&super::Input::Protein)
                || values.len() > 21
                || values.iter().any(|uid| !crate::valid_uid(uid, "r"))
        }) {
            return Err("Choose bounded results from declared Record Proteins.".into());
        }
        let mut selected = BTreeMap::new();
        let mut host = Inputs(lists);
        for (name, source) in self.selections() {
            let expression = lingua::expression::parse(source).map_err(|e| e.message)?;
            let result=Evaluator::new(&mut host).evaluate(&expression,0)
                .map_err(|_|format!("Unable to select a Record for {name}. Review the expression and available inputs."))?;
            let Value::Text(uid) = result else {
                return Err(format!(
                    "The expression for {name} must return one Record UID."
                ));
            };
            if !lists.values().flatten().any(|id| id == &uid) {
                return Err(
                    "The selection must be present in the reviewed Protein results.".into(),
                );
            }
            selected.insert(name.clone(), uid);
        }
        Ok(selected)
    }
}
