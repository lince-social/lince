//! One sealed scenario job, one durable owner and no live profile.
use lince_laboratory::geist::{
    adoption::Branch,
    site::project::{METHOD, Operation, Outcome, Reply, Request, run},
};
use lince_worker::{CHILD_COMMAND, Cancel, Launcher};

#[test]
fn registered_scenario_worker_seals_the_offer_and_its_replay() {
    let home = tempfile::tempdir().unwrap();
    let sandbox = tempfile::tempdir().unwrap();
    let launcher = Launcher::new(
        std::env::var_os("LINCE_GEIST_TEST_WORKER")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_lince-laboratory-worker").into()),
        vec![CHILD_COMMAND.into()],
        sandbox.path(),
    );
    let example = Request::example();
    let mut ops: Vec<_> = example.steps.into_iter().map(|s| s.operation).collect();
    ops.push(Operation::Drawings);
    let input = Request::new(example.world, ops);
    let cancel = Cancel::new().unwrap();
    let reply = run(&launcher, &input, &cancel).unwrap();
    assert!(
        matches!(&reply.receipts.last().unwrap().outcome,Outcome::Drawings(rows) if rows.len()>=13)
    );
    let bytes = serde_json::to_vec(&input).unwrap();
    assert!((METHOD.run)(&bytes, &[0; 32]).is_err());
    let mut branch = Branch::open(home.path()).unwrap();
    let head = reply
        .keep(&input, &mut branch, None, [1; 32], [2; 32], |_| Ok(()))
        .unwrap();
    drop(branch);
    let reopened = Reply::load(&Branch::open(home.path()).unwrap(), head).unwrap();
    assert_eq!(
        reopened.prepare(&input).unwrap(),
        reply.prepare(&input).unwrap()
    );
    cancel.cancel();
    assert!(run(&launcher, &input, &cancel).is_err());
}
