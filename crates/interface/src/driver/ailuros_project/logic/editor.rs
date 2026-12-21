use super::super::apply_edit;
use super::*;

pub(super) fn open(w: &mut World, v: &Rc<Castle>, member: &str, initial: &str) {
    let Some(shared) = v.shared(w) else {
        return v.say(w, "Open an Ailuros project.");
    };
    if !member.starts_with("logic/")
        || member
            .split('/')
            .any(|f| f.is_empty() || f == "." || f == "..")
    {
        return v.say(w, "Choose a design or constraints file under logic/.");
    }
    if shared.session.borrow().bytes_of(member).is_none() {
        apply_edit(
            w,
            v,
            &shared,
            "New logic source",
            Edit::Source {
                path: member.into(),
                bytes: initial.as_bytes().to_vec(),
            },
        );
    }
    if let Err(e) = members::text_in(&shared.session.borrow(), member) {
        return v.say(w, e);
    }
    let key = members::key(&shared.project, member);
    crate::ide::open_tab(w, &key, member.rsplit('/').next().unwrap_or(member));
    v.say(
        w,
        format!("Opened {member}. Save in IDE to stage the design in this project."),
    )
}
pub(super) fn controls(w: &mut World, panel: NodeIdx, v: &Rc<Castle>, f: forms::Form<10>) {
    let row = look::wrap_row(w, panel);
    let edit = v.clone();
    look::button(w, row, "Edit SystemVerilog in IDE", move |w| {
        let source = string(w, f.entries[3]);
        if !source.ends_with(".sv") {
            return edit.say(w, "Choose a .sv file under logic/.");
        }
        open(w, &edit, &source, pixels::START)
    });
    let bind = v.clone();
    look::button(w, row, "Use selected module", move |w| {
        let Some(shared) = bind.shared(w) else {
            return bind.say(w, "Open the project first.");
        };
        match selected(&shared) {
            Ok(d) => {
                w.set_field_text(f.entries[2], &d.key);
                bind.say(
                    w,
                    format!(
                        "{} · {} · {}",
                        d.key,
                        d.slot,
                        d.interface
                            .ports
                            .iter()
                            .map(|p| format!("{} {} {:?}", p.name, p.direction, p.kind))
                            .collect::<Vec<_>>()
                            .join(" · ")
                    ),
                )
            }
            Err(e) => bind.say(w, e),
        }
    });
    show(w, panel, v, "SystemVerilog interface", move |w, s| {
        let [path, top] = values(w, [f.entries[3], f.entries[4]]);
        let d = Design::parse(&design(s, &path)?, &top)?;
        Ok(d.ports()
            .map(|p| {
                format!(
                    "{} · {} · {} bits · L{}",
                    p.name,
                    if p.direction == Some(sv::Direction::Input) {
                        "input"
                    } else {
                        "output"
                    },
                    p.width,
                    p.declaration
                )
            })
            .collect::<Vec<_>>()
            .join("\n"))
    });
    show(w, panel, v, "First difference in source", move |w, s| {
        let key = Key::new(Native::KIND, &string(w, f.id))?;
        if s.bytes_of(&key.path()).is_none() {
            return Ok(format!("No saved Logic study named ‘{}’.", key.id));
        }
        let c = key.read::<Spec>(s)?;
        let r = key.result::<Analysis>(s)?;
        let Some(m) = &r.data.report.first else {
            return Ok("No failing vector in this run.".into());
        };
        let source = design(s, &c.source)?;
        let line = source
            .lines()
            .nth(m.line.saturating_sub(1))
            .ok_or("The source operation changed.")?;
        Ok(format!(
            "{} · L{} · {}\n{}",
            c.source,
            m.line,
            line.trim(),
            r.data.report.window(&format!("{} {}", m.signal, m.ns))?
        ))
    })
}
