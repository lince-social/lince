use super::*;

const ANA: u32 = 0xa1234567;
const BETO: u32 = 0xb1234567;

fn a(root: &Path) -> Mail {
    Mail::new(root, Identity::new(&[1; 32]))
}

fn b(root: &Path) -> Mail {
    Mail::new(root, Identity::new(&[2; 32]))
}

fn pair(a: &Mail, b: &Mail) {
    a.pair(0, "beto", BETO, &Identity::new(&[2; 32]).card)
        .unwrap();
    b.pair(0, "ana", ANA, &Identity::new(&[1; 32]).card)
        .unwrap();
}

#[test]
fn dropped_packet_and_lost_receipt_survive_restarts_without_duplicate_delivery() {
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    pair(&a(left.path()), &b(right.path()));
    let id = a(left.path()).send(100, "beto", "Are you home?").unwrap();
    let dropped = a(left.path()).due(100).unwrap().unwrap();
    assert_eq!(dropped.node, BETO);
    assert!(!String::from_utf8_lossy(&dropped.payload).contains("Are you home?"));
    assert!(a(left.path()).due(129).unwrap().is_none());
    let repeated = a(left.path()).due(130).unwrap().unwrap();
    assert_eq!(dropped.payload, repeated.payload);
    let lost_ack = b(right.path())
        .receive(130, ANA, repeated.payload)
        .unwrap()
        .unwrap();
    assert_eq!(lost_ack.node, ANA);
    assert!(a(left.path()).due(189).unwrap().is_none());
    let last = a(left.path()).due(190).unwrap().unwrap();
    let ack = b(right.path())
        .receive(190, ANA, last.payload)
        .unwrap()
        .unwrap();
    assert_eq!(ack.payload, lost_ack.payload);
    let inbox = b(right.path()).inbox(200).unwrap();
    assert_eq!(inbox.as_array().unwrap().len(), 1);
    assert_eq!(inbox[0]["id"], id);
    assert_eq!(inbox[0]["text"], "Are you home?");
    assert!(
        a(left.path())
            .receive(200, BETO, ack.payload)
            .unwrap()
            .is_none()
    );
    assert!(a(left.path()).due(1_000).unwrap().is_none());
    assert_eq!(
        a(left.path()).status(1_000).unwrap()["delivered"][0]["id"],
        id
    );
}

#[test]
fn unknown_sender_wrong_cell_corruption_expiry_and_replays_are_bounded() {
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    let (a, b) = (a(left.path()), b(right.path()));
    pair(&a, &b);
    assert!(a.send(100, "beto", &"x".repeat(141)).is_err());
    let id = a.send(100, "beto", &"x".repeat(140)).unwrap();
    let packet = a.due(100).unwrap().unwrap();
    assert_eq!(packet.payload.len(), 180);
    assert!(
        b.receive(101, BETO, packet.payload.clone())
            .unwrap()
            .is_none()
    );
    assert!(
        a.receive(101, BETO, packet.payload.clone())
            .unwrap()
            .is_none()
    );
    let mut changed = packet.payload.clone();
    changed[27] ^= 1;
    assert!(b.receive(101, ANA, changed).unwrap().is_none());
    let mut ack = b
        .receive(101, ANA, packet.payload.clone())
        .unwrap()
        .unwrap();
    ack.payload[25] ^= 1;
    assert!(a.receive(101, BETO, ack.payload).unwrap().is_none());
    assert_eq!(a.status(102).unwrap()["pending"][0]["id"], id);
    assert!(
        b.receive(102, ANA, packet.payload.clone())
            .unwrap()
            .is_none()
    );
    assert!(b.receive(86_500, ANA, packet.payload).unwrap().is_none());
    assert!(b.inbox(86_500).unwrap().as_array().unwrap().is_empty());
    assert!(a.due(86_500).unwrap().is_none());
}

#[test]
fn pairing_is_explicit_and_revocation_stops_retries() {
    let root = tempfile::tempdir().unwrap();
    let a = a(root.path());
    let own = Identity::new(&[1; 32]).card;
    let other = Identity::new(&[2; 32]).card;
    assert!(a.pair(0, "test", BETO, &own).is_err());
    assert!(a.pair(0, "test", u32::MAX, &other).is_err());
    let mut wrong = other.clone();
    wrong.replace_range(..2, if other.starts_with("AB") { "CD" } else { "AB" });
    assert!(a.pair(0, "test", BETO, &wrong).is_err());
    a.pair(0, "beto", BETO, &other).unwrap();
    assert!(a.pair(0, "other", BETO, &other).is_err());
    let id = a.send(1, "beto", "cancel me").unwrap();
    a.cancel(2, &id).unwrap();
    assert!(a.due(3).unwrap().is_none());
    a.send(4, "beto", "forget me").unwrap();
    a.forget(5, "beto").unwrap();
    assert!(a.due(6).unwrap().is_none());
    assert!(a.send(7, "beto", "untrusted").is_err());
    assert!(b(root.path()).status(8).is_err());
}
