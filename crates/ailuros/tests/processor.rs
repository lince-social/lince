use lince_ailuros::processor::{EXAMPLE, Event, Experiment, Image, Report, compare};
fn example(delay: u8, flip_bit: Option<u8>) -> Report {
    let e = Experiment {
        delay,
        flip_bit,
        ..Experiment::default()
    };
    compare(&Image::read(EXAMPLE).unwrap(), &e).unwrap().report
}
#[test]
fn retirements_survive_load_stall_interrupt_and_warm_reset() {
    let clean = example(0, None);
    let wait = example(1, None);
    assert!(clean.agrees() && wait.agrees());
    assert_eq!(wait.retired, 22);
    assert_eq!(wait.cycles, clean.cycles + 1);
    assert_eq!(wait.wait_cycles, 1);
    let order = |r: &Report| {
        r.boundaries
            .iter()
            .map(|b| (b.retired_before, b.actual.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&clean), order(&wait));
    let steps = order(&wait);
    assert_eq!(steps[5].0, 5);
    assert_eq!(steps[5].1.event, Event::Interrupt);
    assert_eq!(steps[5].1.system.mepc, 0x14);
    assert_eq!(steps[6].1.register, Some((6, 1)));
    assert_eq!(steps[7].1.next_pc, 0x14);
    assert_eq!(steps[8].1.register, Some((4, 42)));
    assert_eq!(steps[9].1.next_pc, 32);
    let store = steps[10].1.memory.unwrap();
    assert!(store.write);
    assert_eq!((store.address, store.data), (0x1004, 42));
    assert!(
        steps
            .iter()
            .any(|(n, out)| *n == 12 && out.event == Event::Reset)
    );
}
#[test]
fn bad_data_is_visible_before_the_dependent_add() {
    let r = example(1, Some(0));
    let d = r.first.unwrap();
    assert_eq!(d.index, 4);
    assert_eq!(d.expected.memory.unwrap().data, 41);
    let actual = &r.boundaries[4].actual;
    assert_eq!(actual.memory.unwrap().data, 40);
    assert_eq!(actual.register, Some((3, 40)));
}
#[test]
fn precise_exception_does_not_retire_or_modify_state() {
    for (word, cause, tval) in [
        (0x00000163_u32, 0, 2), // beq x0,x0,+2
        (0xffff_ffff, 2, 0xffff_ffff),
        (0x00100073, 3, 0),
        (0x00102083, 4, 1),
        (0x00002023, 7, 0), // store into ROM
        (0x00000073, 11, 0),
    ] {
        let src = format!("{word:08x}\n@80\n00000013");
        let e = Experiment {
            retire: 1,
            delay: 0,
            interrupt_after: None,
            reset_after: None,
            ..Experiment::default()
        };
        let r = compare(&Image::read(&src).unwrap(), &e).unwrap().report;
        assert!(r.agrees(), "{r:?}");
        let trap = &r.boundaries[0].actual;
        assert_eq!(trap.event, Event::Exception(cause));
        assert_eq!(trap.system.mtval, tval);
        assert_eq!((trap.register, trap.memory), (None, None));
        assert_eq!(r.boundaries[1].retired_before, 0);
    }
}
