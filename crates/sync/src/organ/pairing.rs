use super::*;
use lince_controls::dropdown;

pub(super) fn add_contact(p: &Rc<Panel>, w: &mut W, root: Node, show: Signal<Option<Node>>) {
    let invite = field(w, root, look::tr_text("Pairing code"), "", 8192);
    w.part_key(invite, "organ-pairing-code");
    scanner(p, w, root, invite, show);
    let name = field(w, root, look::tr_text("Local contact name"), "", 256);
    note(w, root, look::tr_text("Only add a code from someone you trust."));
    let panel = p.clone();
    let answer = w.signal(Value::Null);
    let submitted = w.signal((String::new(), String::new()));
    let status = p.feedback();
    let send = look::action_button(
        w,
        root,
        look::tr_text("Add known contact"),
        p.busy,
        look::ActionStyle::Primary,
        move |w| {
            let code = value(w, invite);
            let label = value(w, name);
            if code.trim().is_empty() {
                w.set(status, look::tr_text("Paste a pairing code or read a QR code.").into());
                w.set_focus(Some(invite));
                return;
            }
            if label.trim().is_empty() {
                w.set(status, look::tr_text("Enter a local contact name.").into());
                w.set_focus(Some(name));
                return;
            }
            w.set(answer, Value::Null);
            w.set(submitted, (code.clone(), label.clone()));
            super::submit(
                &panel,
                w,
                json!({"action":"add-known-organ","invite":code.trim(),"name":label.trim()}),
                answer,
            );
        },
    );
    look::on_submit(w, invite, move |w| w.set_focus(Some(name)));
    look::on_submit(w, name, move |w| w.set_focus(Some(send)));
    w.effect(move |w| {
        let result = w.get(answer);
        if let Some(uid) = result["paired"].as_str() {
            w.untrack(|w| {
                if let Some((code, label)) = w.peek(submitted) {
                    if value(w, invite) == code && value(w, name) == label {
                        w.set_field_text(invite, "");
                        w.set_field_text(name, "");
                    }
                    w.set(status, format!("Added {}", label.trim()).into());
                }
                forms::line(w, root, &format!("Contact added · {uid}"));
            });
        }
    });
}

fn read(
    p: &Rc<Panel>,
    w: &mut W,
    target: Node,
    cmd: Command,
    close: Signal<Option<Node>>,
    source: ScopeId,
) {
    let original = value(w, target);
    let status = p.feedback();
    p.call(w, Request::Organ(cmd), move |w, v| {
        if !w.rt.scope_alive(source) {
            w.set(status, look::tr_text("Scan cancelled.").into());
            return;
        }
        if value(w, target) != original {
            w.set(status, look::tr_text("Code edited during scan. Kept your draft.").into());
            return;
        }
        let code = string(v, "scanned");
        if code.is_empty() {
            w.set(status, look::tr_text("No code found. Try another image.").into());
            return;
        }
        w.set_field_text(target, code);
        w.set(status, look::tr_text("Code filled. Review before submitting.").into());
        w.set(close, None);
        if w.focus_order(w.rows.item[target as usize])
            .contains(&target)
            && w.control_permitted(target)
        {
            w.set_focus(Some(target));
        }
    });
}

pub(super) fn scanner(
    p: &Rc<Panel>,
    w: &mut W,
    root: Node,
    target: Node,
    show: Signal<Option<Node>>,
) {
    let source = w.current_scope();
    let row = look::wrap_row(w, root);
    let panel = p.clone();
    picker(
        w,
        row,
        look::tr_text("Read QR image"),
        p.item,
        FileMode::Read,
        FileScope::File,
        move |w, grant, _| {
            read(
                &panel,
                w,
                target,
                Command::ScanFile(grant.into()),
                show,
                source,
            );
        },
    );
    let trigger = w.label(
        row,
        look::button_layout(),
        look::text(look::BODY, look::INK),
        look::tr_text("Scan with camera"),
    );
    w.set_visual(trigger, look::button_visual());
    look::make_button(w, trigger, Some(look::tr_text("Scan with camera").into()), move |w| {
        let open = w.peek(show).flatten() != Some(trigger);
        w.set(show, open.then_some(trigger));
    });
    let area = look::column(w, root, 0.);
    let panel = p.clone();
    let status = p.feedback();
    w.effect(move |w| {
        let open = w.get(show) == Some(trigger);
        dropdown::set_expanded(w, trigger, open);
        if !open {
            return;
        }
        w.untrack(|w| {
            let fields = look::stack(w, area);
            let camera = look::sized_field(
                w,
                fields,
                look::tr_text("Camera number"),
                "0",
                4,
                look::FieldWidth::Columns(4),
            );
            let actions = look::wrap_row(w, fields);
            let p = panel.clone();
            let source = w.current_scope();
            let scan = Rc::new(Cell::new(None));
            let scanning = scan.clone();
            look::guarded_button(w, actions, look::tr_text("Scan"), p.busy, move |w| {
                let Ok(index) = value(w, camera).trim().parse::<u32>() else {
                    w.set(status, look::tr_text("Enter a camera number.").into());
                    w.set_focus(Some(camera));
                    return;
                };
                read(&p, w, target, Command::ScanCamera(index), show, source);
                scanning.set(p.pending.get());
            });
            let p = panel.clone();
            w.on_cleanup(move |w| {
                if let Some(id) = scan.get()
                    && p.pending.get() == Some(id)
                {
                    w.stop(id);
                }
            });
            button(w, actions, look::tr_text("Cancel"), move |w| {
                w.set(show, None);
                w.set_focus(Some(trigger));
            });
            w.set_focus(Some(camera));
            w.reveal_after_layout(actions);
        });
    });
}
