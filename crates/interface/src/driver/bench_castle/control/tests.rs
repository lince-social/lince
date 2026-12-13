use super::*;
use crate::driver::joint::{self, Joint};
use lince_laboratory::geist::control::{
    Binding, Decode, Deployment, model::Model, store::Preview, train,
};

fn fields() -> Vec<String> {
    ["Arm, ?Base", "7", "0=0.25", "1", "1"]
        .map(String::from)
        .into()
}

fn act(host: &mut Host, owner: &mut Joint, dir: &Path, cmd: &str, data: &[String]) -> String {
    host.dispatch(owner, dir, cmd, data, None)
}

#[test]
fn edit_recording_and_installed_rule_share_the_real_placement() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("workspace-joint").join("item");
    std::fs::create_dir_all(&root).unwrap();
    let dir = &root;
    let lab = laboratory(dir).unwrap();
    let mut owner = Joint::open(dir).unwrap();
    let mut h = Host::default();
    let f = fields();
    assert!(act(&mut h, &mut owner, dir, TEACH, &f).starts_with("Recording episode 7"));
    act(&mut h, &mut owner, dir, joint::POSE, &["120".into()]);
    assert!(h.teaching.is_some(), "refusals cannot become a label");
    assert!(act(&mut h, &mut owner, dir, joint::POSE, &["30".into()]).starts_with("Posed"));
    assert!(h.review().starts_with("Recorded episode 7"));
    assert!(act(&mut h, &mut owner, dir, TARGET, &f).starts_with("Recorded"));
    assert!(act(&mut h, &mut owner, dir, OFFER, &f).starts_with("Sent selection"));
    let recording = store::recording(&lab).unwrap();
    let s = &recording.snapshot.schema;
    let mut binding = Binding::direct(s, 10_000_000);
    binding.senses.truncate(2);
    binding.actions[0].decode = Decode::Clamp;
    let rows = recording.mapped(&binding).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].episode, 7);
    assert_eq!(rows[0].input[0], 0.);
    assert_eq!(rows[0].target, vec![30f64.to_radians()]);
    assert_eq!(rows[1].target, vec![0.25]);
    let config = train::Config {
        epochs: 1,
        hidden: vec![],
        ..Default::default()
    };
    let fitted = train::fit(&rows, &config, None, None, 1, || false).unwrap();
    let d = Deployment {
        model: fitted.model,
        schema: s.clone(),
        binding: binding.clone(),
    };
    let receipt = Preview::run(&d, &recording.snapshot).unwrap();
    let trained = store::keep(&lab, None, &d, &receipt, "local examples", || false).unwrap();
    assert!(act(&mut h, &mut owner, dir, CHECK, &f).starts_with("Reviewed"));
    let rule = Deployment {
        model: Model::rule("x0 + 0.125", 2, 1).unwrap(),
        schema: s.clone(),
        binding,
    };
    let receipt = Preview::run(&rule, &recording.snapshot).unwrap();
    store::keep(
        &lab,
        Some(trained),
        &rule,
        &receipt,
        "replaced rule",
        || false,
    )
    .unwrap();
    assert!(act(&mut h, &mut owner, dir, RUN, &f).contains("changed"));
    let before = owner.model().unwrap().document().clone();
    assert!(act(&mut h, &mut owner, dir, CHECK, &f).starts_with("Reviewed"));
    assert!(act(&mut h, &mut owner, dir, KEEP, &f).contains("Run the reviewed"));
    assert!(act(&mut h, &mut owner, dir, RUN, &f).starts_with("Ran scene"));
    assert_eq!(owner.model().unwrap().document(), &before);
    assert!(act(&mut h, &mut owner, dir, KEEP, &f).starts_with("Kept"));
    assert_ne!(owner.model().unwrap().document(), &before);
    drop(owner);
    let mut owner = Joint::open(dir).unwrap();
    assert!(act(&mut h, &mut owner, dir, UNDO, &f).starts_with("Undid"));
    assert_eq!(owner.model().unwrap().document(), &before);
}

#[test]
fn attachment_requires_same_selection_and_live_item() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("workspace-joint").join("item");
    std::fs::create_dir_all(&dir).unwrap();
    let mut owner = Joint::open(&dir).unwrap();
    let mut h = Host::default();
    let mut f = fields();
    act(&mut h, &mut owner, &dir, TEACH, &f);
    f[0] = "Base".into();
    act(&mut h, &mut owner, &dir, INSPECT, &f);
    assert!(h.teaching.is_none());
    let life = Lifetime::default();
    life.close();
    let status = h.dispatch(&mut owner, &dir, OFFER, &f, Some(&life));
    assert!(status.contains("cancelled"));
    assert!(!laboratory(&dir).unwrap().exists());
}

#[test]
fn external_predictions_use_the_saved_mapping_at_the_real_owner() {
    use serde_json::{Value, json};
    use std::io::{Read, Write};
    use std::os::unix::net::UnixListener;
    use std::time::Duration;

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("workspace-joint").join("item");
    std::fs::create_dir_all(&dir).unwrap();
    let mut owner = Joint::open(&dir).unwrap();
    let mut host = Host::default();
    let mut entry = fields();
    let lab = laboratory(&dir).unwrap();
    assert!(act(&mut host, &mut owner, &dir, OFFER, &entry).starts_with("Sent"));
    let snap = store::offered(&lab).unwrap();
    let mut binding = Binding::direct(&snap.schema, 3_000_000_000);
    binding.senses.truncate(1);
    binding.actions[0].scale = 0.5;
    let d = Deployment {
        schema: snap.schema.clone(),
        binding,
        model: Model::rule("-1", 1, 1).unwrap(),
    };
    let receipt = Preview::run(&d, &snap).unwrap();
    store::keep(&lab, None, &d, &receipt, "saved mapping", || false).unwrap();
    let socket = temp.path().join("predict.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    entry.push(socket.to_str().unwrap().into());
    let server = std::thread::spawn(move || {
        // Review and activation are distinct sessions, and live replies
        // can differ. Both requests get only the selected angle.
        for value in [0.25, 0.5] {
            let (mut peer, _) = listener.accept().unwrap();
            peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut header = [0; 4];
            peer.read_exact(&mut header).unwrap();
            let mut bytes = vec![0; u32::from_be_bytes(header) as usize];
            peer.read_exact(&mut bytes).unwrap();
            let frame: Value = serde_json::from_slice(&bytes).unwrap();
            let q = &frame["message"]["Decide"];
            assert_eq!(q["input"], json!([0.0]));
            assert!(!frame.to_string().contains("Arm"));
            let response = json!({
                "version": 1, "nonce": frame["nonce"],
                "message":{"Decision":{"ticket":q["ticket"],"action":{"Values":[value]}}}
            });
            let data = serde_json::to_vec(&response).unwrap();
            peer.write_all(&(data.len() as u32).to_be_bytes()).unwrap();
            peer.write_all(&data).unwrap();
        }
    });
    let before = owner.model().unwrap().document().clone();
    assert!(act(&mut host, &mut owner, &dir, CHECK, &entry).starts_with("Reviewed"));
    assert_eq!(host.trial.as_ref().unwrap().scene.targets(), &[0.125]);
    assert!(act(&mut host, &mut owner, &dir, RUN, &entry).starts_with("Ran"));
    server.join().unwrap();
    assert_eq!(host.trial.as_ref().unwrap().scene.targets(), &[0.25]);
    assert_eq!(owner.model().unwrap().document(), &before);
    assert!(act(&mut host, &mut owner, &dir, KEEP, &entry).starts_with("Kept"));
    assert_ne!(owner.model().unwrap().document(), &before);
    assert!(act(&mut host, &mut owner, &dir, UNDO, &entry).starts_with("Undid"));
    assert_eq!(owner.model().unwrap().document(), &before);
}

#[test]
fn native_preview_obeys_engineering_limits_and_round_trips_the_motion_offer() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("joint").join("item");
    std::fs::create_dir_all(&dir).unwrap();
    let mut owner = Joint::open(&dir).unwrap();
    let mut h = Host::default();
    let mut f = fields();
    f.push(String::new());
    f.extend(
        super::owner::FIELDS
            .iter()
            .map(|(_, initial)| initial.to_string()),
    );
    f[3] = "10".into();
    f[9] = "1=0.2".into();
    f[12] = r#"[{"reading":{"port":0,"unit":"rad","min":0,"max":0.001}}]"#.into();
    let before = owner.model().unwrap().document().clone();
    assert!(act(&mut h, &mut owner, &dir, "Preview physical drive", &f).contains("failed"));
    assert!(act(&mut h, &mut owner, &dir, "Keep private candidate", &f).contains("failed"));
    assert_eq!(owner.model().unwrap().document(), &before);
    f[12] = "[]".into();
    assert!(act(&mut h, &mut owner, &dir, "Send motion to Geist", &f).starts_with("Sent"));
    let lab = laboratory(&dir).unwrap();
    let (r, project) = store::recording_with_motion(&lab).unwrap();
    let mut p = project.unwrap();
    p.model = Some(Model::rule("0.25,0", p.binding().senses.len(), 2).unwrap());
    let deployment = p.deployment().unwrap();
    let receipt = Preview::run(&deployment, &r.snapshot).unwrap();
    store::keep(&lab, None, &deployment, &receipt, "motion", || false).unwrap();
    assert!(
        act(&mut h, &mut owner, &dir, "Preview motion controller", &f)
            .starts_with("Private candidate")
    );
    act(&mut h, &mut owner, &dir, RELEASE, &[]);
    assert!(!act(&mut h, &mut owner, &dir, "Keep private candidate", &f).starts_with("Kept"));
    assert_eq!(owner.model().unwrap().document(), &before);
    act(&mut h, &mut owner, &dir, "Preview motion controller", &f);
    assert!(act(&mut h, &mut owner, &dir, "Keep private candidate", &f).starts_with("Kept"));
    assert_ne!(owner.model().unwrap().document(), &before);
    act(&mut h, &mut owner, &dir, UNDO, &f);
    assert_eq!(owner.model().unwrap().document(), &before);
}
