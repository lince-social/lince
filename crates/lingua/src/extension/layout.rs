use super::*;
use crate::{Node, nodes};
use std::collections::BTreeMap;

fn one<'a>(node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    let mut matches = Vec::new();
    nodes(node, kind, &mut matches);
    (matches.len() == 1).then(|| matches[0])
}

struct Edit<'a> {
    source: &'a str,
    output: String,
}

impl Edit<'_> {
    fn value(&mut self, node: Node<'_>, old: &Value, new: &Value, depth: usize) -> Option<()> {
        if old == new {
            self.output.push_str(&self.source[node.byte_range()]);
            return Some(());
        }
        match (old, new) {
            (Value::Object(old), Value::Object(new)) => {
                let object = one(node, "ExtensionObject")?;
                let mut fields = Vec::new();
                nodes(object, "ExtensionField", &mut fields);
                self.output.push('{');
                let mut cursor = object.start_byte() + 1;
                for field in fields {
                    let key = &self.source[field.child_by_field_name("key")?.byte_range()];
                    if let Some(value) = new.get(key) {
                        let child = field.child_by_field_name("value")?;
                        self.output
                            .push_str(&self.source[cursor..child.start_byte()]);
                        self.value(child, old.get(key)?, value, depth + 1)?;
                    }
                    cursor = field.end_byte();
                }
                for (key, value) in new.iter().filter(|(key, _)| !old.contains_key(*key)) {
                    write!(self.output, "\n{}{key} ", "    ".repeat(depth + 1)).ok()?;
                    render_value(&mut self.output, value, depth + 1).ok()?;
                }
                self.output
                    .push_str(&self.source[cursor..object.end_byte()]);
            }
            (Value::Array(old), Value::Array(new)) => {
                let list = one(node, "ExtensionList")?;
                let mut values = Vec::new();
                nodes(list, "ExtensionValue", &mut values);
                if values.len() != old.len() {
                    return None;
                }
                let mut ids = old
                    .iter()
                    .enumerate()
                    .filter_map(|(i, v)| Some((v.get("id")?.as_str()?, i)))
                    .collect::<BTreeMap<_, _>>();
                let indexed = ids.len() == old.len()
                    && new
                        .iter()
                        .all(|value| value.get("id").is_some_and(Value::is_string));
                self.output.push('[');
                let mut cursor = list.start_byte() + 1;
                for (i, value) in new.iter().enumerate() {
                    if let Some(next) = values.get(i) {
                        self.output
                            .push_str(&self.source[cursor..next.start_byte()]);
                        cursor = next.end_byte();
                    } else if i > 0 {
                        self.output.push(' ');
                    }
                    let prior = match value.get("id").and_then(Value::as_str) {
                        Some(id) if indexed => ids.remove(id),
                        _ => (i < old.len()).then_some(i),
                    };
                    if let Some(j) = prior {
                        self.value(values[j], &old[j], value, depth + 1)?;
                    } else {
                        render_value(&mut self.output, value, depth + 1).ok()?;
                    }
                }
                let end = values.last().map_or(cursor, |n| n.end_byte());
                self.output.push_str(&self.source[end..list.end_byte()]);
            }
            _ => render_value(&mut self.output, new, depth).ok()?,
        }
        Some(())
    }
}

pub fn preserve_layout(previous: &str, rendered: &str) -> Option<String> {
    let (before, tree) = crate::parse_with_tree(previous).ok()?;
    let (after, rendered_tree) = crate::parse_with_tree(rendered).ok()?;
    let (ast::Declaration::Extension(old), ast::Declaration::Extension(new)) =
        (before.declarations.last()?, after.declarations.last()?)
    else {
        return None;
    };
    let old = project(old).ok()?;
    let new = project(new).ok()?;
    if old.namespace != new.namespace {
        return None;
    }
    let node = one(tree.root_node(), "Extension")?.child_by_field_name("fields")?;
    let target = one(rendered_tree.root_node(), "Extension")?.child_by_field_name("fields")?;
    let mut edit = Edit {
        source: previous,
        output: rendered[..target.start_byte()].to_string(),
    };
    edit.value(node, &old.fields, &new.fields, 0)?;
    edit.output.push_str(&previous[node.end_byte()..]);
    let checked = crate::parse(&edit.output).ok()?;
    (crate::project(&checked).ok()? == crate::project(&after).ok()?).then_some(edit.output)
}

#[test]
fn retained_fields_keep_spacing_order_escapes_and_list_item_identity() {
    let header = "Desk (@desk: 0) { r_8C7KHNCDGDCPJB0B0M9WXCX1RM\n} r_8C7KHNCDGDCPJB0B0M9WXCX1RM\n\nExtension @desk \"desk\" ";
    let old = format!(
        "{header}{{ z 1   parts [{{ id \"a\"  x  10 }} {{  x 11  id \"b\" }}]\n   name  \"\\u0061\" obsolete true }}\n"
    );
    let new = format!(
        "{header}{{ parts [{{ id \"b\" x 15 }} {{ id \"a\" x 10 }}] add true name \"a\" z 1 }}\n"
    );
    let result = preserve_layout(&old, &new).unwrap();
    assert!(result.contains("z 1   parts ["));
    assert!(result.contains("[{  x 15  id \"b\" } { id \"a\"  x  10 }]"));
    assert!(result.contains("   name  \"\\u0061\""));
    assert!(result.contains("add true"));
    assert!(!result.contains("obsolete"));
    assert!(preserve_layout(&old, &new.replace(" x 10", " id 10")).is_none());
}
