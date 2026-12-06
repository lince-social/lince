//! Stage 109's completion checks.

use super::*;

fn event(organ: Organ, seq: u64, key: &str) -> Event {
    Event {
        organ,
        seq,
        key: key.to_string(),
        fields: BTreeMap::from([("item", format!("v{seq}"))]),
    }
}

#[test]
fn a_late_event_inside_the_window_is_merged_once_and_old_ones_are_dropped() {
    let mut w = Window::default();
    assert_eq!(w.admit(1), Admit::New);
    assert_eq!(w.admit(3), Admit::New);
    assert_eq!((w.high, w.contiguous), (3, 1));
    assert_eq!(w.admit(2), Admit::Late);
    assert_eq!(w.contiguous, 3);
    assert_eq!(w.admit(2), Admit::Duplicate);
    assert_eq!(w.admit(20), Admit::New);
    // 4 to 12 left the window unseen: counted as lost, not waited for.
    assert_eq!((w.lost, w.contiguous), (9, 12));
    assert_eq!(w.admit(5), Admit::Stale);
    assert!(w.remembered() <= WINDOW as usize);
    assert_eq!((w.late, w.duplicates, w.stale), (1, 1, 1));

    // In a session: the late revision of a key does not replace a newer one.
    let f = fixture().unwrap();
    let mut s = Session::open(f.ana_home.clone());
    let a = event(Organ::Home, 10, "home/furniture/sofa");
    let b = event(Organ::Home, 12, "home/furniture/sofa");
    let late = event(Organ::Home, 11, "home/furniture/table");
    let admits = s.deliver(&[a.clone(), b, late.clone(), late, a]);
    assert_eq!(
        admits,
        vec![
            Admit::New,
            Admit::New,
            Admit::Late,
            Admit::Duplicate,
            Admit::Duplicate
        ]
    );
    assert_eq!(s.row("home/furniture/sofa").unwrap().seq, 12);
    assert_eq!(s.len(), 2, "the late table merged once");
}

#[test]
fn every_composed_page_carries_its_version_vector_and_reads_no_source_whole() {
    let f = fixture().unwrap();
    let mut home = Session::open(f.ana_home.clone());
    let mut city = Session::open(f.ana_city.clone());
    let keys: Vec<Event> = (1..=6)
        .map(|i| event(Organ::Home, i, &format!("home/furniture/{i:02}")))
        .collect();
    home.deliver(&keys);
    city.sync(&f.city).unwrap();
    let mut cursor = Cursor::default();
    let mut seen = Vec::new();
    loop {
        let (v, next) = page(&[&home, &city], &cursor, 3);
        if v.rows.is_empty() {
            break;
        }
        assert!(v.rows.len() <= 3);
        assert!(v.taken.values().all(|n| *n <= 3));
        assert_eq!(v.vector[&Organ::Home].contiguous, 6);
        assert_eq!(v.vector[&Organ::City].contiguous, city.window.contiguous);
        assert!(
            v.badge().starts_with("as of home 6 · city "),
            "{}",
            v.badge()
        );
        seen.extend(v.rows.iter().map(|r| r.key.clone()));
        cursor = next;
    }
    let mut sorted = seen.clone();
    sorted.sort();
    assert_eq!(seen, sorted, "one key order across both sources");
    assert_eq!(seen.len(), home.len() + city.len());
}

#[test]
fn credentials_are_per_organ_and_delegation_never_widens() {
    let mut f = fixture().unwrap();
    assert_eq!(f.city.read(&f.ana_home, 0), Err(Refusal::Credential));
    assert_eq!(f.home.read(&f.ana_city, 0), Err(Refusal::Credential));
    let fiote = f.city.grant(Principal::Fiote).unwrap().clone();
    let ana = f.city.grant(Principal::Ana).unwrap().clone();
    assert!(fiote.fields.is_subset(&ana.fields));
    assert!(!fiote.fields.contains("reporter"));
    assert!(fiote.propose.is_empty());
    // The city's rows never carry its private fields to Ana or Fiote.
    for c in [&f.ana_city, &f.fiote_city] {
        for e in f.city.read(c, 0).unwrap() {
            assert!(
                CITY_PRIVATE.iter().all(|p| !e.fields.contains_key(p)),
                "{e:?}"
            );
        }
    }
    // A mutation is routed to its own Organ only.
    let mut s = Session::open(f.ana_home.clone());
    let m = mutation("x", "city/request/ramp", &[]);
    assert_eq!(s.submit(&mut f.city, m), Err(Refusal::NoOrgan));
}

#[test]
fn a_disconnected_source_keeps_drafts_unsent_and_a_retry_gets_the_same_receipt() {
    let mut f = fixture().unwrap();
    let mut city = Session::open(f.ana_city.clone());
    let mut home = Session::open(f.ana_home.clone());
    f.city.disconnect();
    let m = mutation("req-1", "city/request/ramp", &[("status", "for issue A")]);
    assert_eq!(
        city.submit(&mut f.city, m.clone()),
        Err(Refusal::Offline(Organ::City))
    );
    assert!(city.sync(&f.city).is_err());
    assert!(!city.reachable);
    // The other source is untouched.
    assert!(
        home.submit(
            &mut f.home,
            mutation("h-1", "home/furniture/lamp", &[("item", "lamp")])
        )
        .is_ok()
    );
    f.city.reconnect();
    assert_eq!(f.city.receipts(), 0, "nothing replayed by itself");
    assert_eq!(city.drafts, vec![m.clone()]);
    let r = city.send_draft(&mut f.city, "req-1").unwrap();
    assert_eq!(city.submit(&mut f.city, m).unwrap(), r);
    assert_eq!(f.city.receipts(), 1);
    assert!(city.drafts.is_empty());
    assert_eq!(city.send_draft(&mut f.city, "req-1"), Err(Refusal::NoDraft));
}

#[test]
fn a_revoked_grant_narrows_one_principal_and_keeps_receipts() {
    let mut f = fixture().unwrap();
    let mut fiote = Session::open(f.fiote_home.clone());
    let mut ana = Session::open(f.ana_home.clone());
    let r = fiote
        .submit(
            &mut f.home,
            mutation("f-1", "home/furniture/sofa", &[("item", "sofa")]),
        )
        .unwrap();
    assert_eq!(r.actor, Principal::Fiote);
    f.home.revoke(Principal::Fiote, Some("position"), false);
    fiote.refresh(&f.home).unwrap();
    ana.sync(&f.home).unwrap();
    assert!(
        !fiote
            .row("home/room/living")
            .unwrap()
            .fields
            .contains_key("position")
    );
    assert!(
        ana.row("home/room/living")
            .unwrap()
            .fields
            .contains_key("position")
    );
    assert_eq!(
        fiote.submit(&mut f.home, mutation("f-2", "home/furniture/rug", &[])),
        Err(Refusal::NotPermitted)
    );
    assert_eq!(fiote.receipts, vec![r]);
    assert_eq!(f.home.grant(Principal::Fiote).unwrap().epoch, 2);
}

#[test]
fn the_workflows_compose_across_both_organs() {
    let (status, lines) = bench();
    assert_eq!(
        status,
        "Two sources: furnished the place and coordinated the repair across two Organs; one \
         disconnected, a grant revoked, the other source, receipts, private fields and drafts \
         intact; every view shows its cut",
        "{lines:#?}"
    );
    assert!(lines.iter().any(|l| l.starts_with("Page 1 · ")));
}
