//! A chord the Program marks global runs while an element holds the keyboard (the old interface's
//! configured shortcuts): with a text field focused, `Ctrl+K` opens the Operation palette — its
//! command goes to Content — while an unmarked `Ctrl+…` chord and a plain key go to the field.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_wire::screen::command;
use lince_wire::{ContentEnds, ImeState, ItemId, Mods, Txn, UiEvent};
use std::sync::mpsc;
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(30);
const K: u32 = 0x6b;
const J: u32 = 0x6a;

fn drain(content: &mut ContentEnds) -> Vec<UiEvent> {
    let mut out = Vec::new();
    while let Some(e) = content.ui_rx.recv() {
        out.push(e);
    }
    out
}

/// Everything Content has heard once the Stage answers a probe sent now: the events of all the
/// input sent before it, which the Stage handles in order.
fn barrier(stage: &mut StageHandle, content: &mut ContentEnds) -> Vec<UiEvent> {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item: 0, reply: tx });
    rx.recv_timeout(PATIENCE).expect("the Stage answers");
    drain(content)
}

fn chord(
    stage: &mut StageHandle,
    content: &mut ContentEnds,
    mods: u32,
    keysym: u32,
) -> Vec<UiEvent> {
    for pressed in [true, false] {
        stage.send(StageCtl::KeyEvent {
            keysym,
            code: 0,
            pressed,
            repeat: false,
            mods: Mods(mods),
            text: None,
            t_dev: lince_wire::now_ns(),
        });
    }
    barrier(stage, content)
}

fn keyed(heard: &[UiEvent], field: ItemId, keysym: u32) -> bool {
    heard.iter().any(|e| matches!(e, UiEvent::Key { item, keysym: k, pressed: true, .. } if *item == field && *k == keysym))
}

fn commanded(heard: &[UiEvent]) -> bool {
    heard.iter().any(|e| matches!(e, UiEvent::Command { item: None, command, .. } if *command == command::OPEN_OPERATION))
}

#[test]
fn ctrl_k_opens_the_operation_palette_while_a_field_holds_the_keyboard() {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, field) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let field = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [100.0, 20.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("field");
        s.set_binding(Mods(Mods::CTRL), K, Some(command::OPEN_OPERATION));
        s.set_binding(Mods(Mods::CTRL), J, Some(command::program(3)));
        s.set_global_commands(&[command::OPEN_OPERATION]);
        field
    })
    .expect("stage");
    stage.send(StageCtl::Focus { item: field });
    let mut txn = Box::new(Txn {
        turn: 1,
        ..Default::default()
    });
    txn.focused = Some(Some(field));
    txn.ime = Some(Some(ImeState {
        item: field,
        node: 0,
        caret: [0.0, 0.0, 1.0, 16.0],
        surrounding: Some(("".into(), 0, 0)),
        multiline: false,
        secret: false,
    }));
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    let deadline = std::time::Instant::now() + PATIENCE;
    while stage.status.txns.load(std::sync::atomic::Ordering::Relaxed) < 1 {
        assert!(
            std::time::Instant::now() < deadline,
            "the transaction was applied"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    barrier(&mut stage, &mut content);
    let heard = chord(&mut stage, &mut content, 0, K);
    assert!(keyed(&heard, field, K) && !commanded(&heard), "{heard:?}");
    for mods in [Mods::CTRL, Mods::CTRL | Mods::CAPS_LOCK] {
        let heard = chord(
            &mut stage,
            &mut content,
            mods,
            if mods & Mods::CAPS_LOCK != 0 { 0x4b } else { K },
        );
        assert!(commanded(&heard), "{heard:?}");
        assert!(
            !heard
                .iter()
                .any(|e| matches!(e, UiEvent::Key { item, .. } if *item == field)),
            "{heard:?}"
        );
    }
    let heard = chord(&mut stage, &mut content, Mods::CTRL, J);
    assert!(
        keyed(&heard, field, J) && !heard.iter().any(|e| matches!(e, UiEvent::Command { .. })),
        "{heard:?}"
    );
    stage.stop().expect("clean stop");
}
