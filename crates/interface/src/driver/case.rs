pub use lince_driver_case::*;

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::rows::Role;

    #[test]
    fn stress_grid_bounds_the_total_before_placement() {
        let case = parse("grid.case", "stress grid \"Time Castle\" 20 15\n").unwrap();
        assert_eq!(
            case.steps[0].step,
            Step::StressGrid("Time Castle".into(), 20, 15)
        );
        for dims in ["0 20", "20 0", "512 2", "65535 65535"] {
            assert!(parse("grid.case", &format!("stress grid \"Square\" {dims}\n")).is_err());
        }
        let scene = parse("scene.case", "stress instances 3000\n").unwrap();
        assert_eq!(scene.steps[0].step, Step::StressInstances(3000));
        for n in [0, 4097] {
            assert!(parse("scene.case", &format!("stress instances {n}\n")).is_err());
        }
    }

    #[test]
    fn a_data_folder_stays_inside_home() {
        let case = parse("a.case", "data \"studies/argon\"\nkey Tab\n").expect("the case reads");
        assert_eq!(case.data.as_deref(), Some("studies/argon"));
        assert!(parse("b.case", "data \"../elsewhere\"\nkey Tab\n").is_err());
        assert!(parse("c.case", "data \"/abs\"\nkey Tab\n").is_err());
        assert!(parse("d.case", "key Tab\ndata \"late\"\n").is_err());
    }

    #[test]
    fn a_case_reads_its_head_and_its_steps() {
        let case = parse(
            "cases/sample.case",
            "# A sample.\ncase sample\ncovers one two\noutput 360x640 scale 1.25\nrecord plain \"A \\\"quoted\\\" title\"\n\nclick button \"Add a condition\"\nwait for combo \"Condition\" #2 in \"Protein Castle\" value \"Kind\"\nexpect group \"Edit panel\" above group \"Controls\" gap 8 within 0.1\nkey Shift+Tab\nemit \"edit-query\" item \"Relation Sand\"\nwait gone button \"Kind\"\n",
        )
        .expect("the case reads");
        assert_eq!(
            (case.name.as_str(), case.size, case.scale),
            ("sample", [360, 640], 1.25)
        );
        assert_eq!(case.covers, ["one", "two"]);
        assert!(case.open.is_empty());
        let later = parse("d.case", "case d\nafter \"a\"\nafter \"b\"\nkey Tab\n").expect("after");
        assert_eq!(later.after, ["a", "b"]);
        assert!(parse("d.case", "case d\nafter \"d\"\nkey Tab\n").is_err(), "not itself");
        assert!(parse("d.case", "after a\nkey Tab\n").is_err(), "a quoted name");
        assert!(parse("d.case", "key Tab\nafter \"a\"\n").is_err(), "in the head");
        let placed = parse("l.case", "case l\nlibrary \"parts-r2\" upstream\nkey Tab\n")
            .expect("library");
        assert_eq!(placed.library, Some(("parts-r2".to_owned(), true)));
        let plain = parse("l.case", "case l\nlibrary \"parts\"\nkey Tab\n").expect("library");
        assert_eq!(plain.library, Some(("parts".to_owned(), false)));
        let outside = parse("l.case", "case l\nlibrary \"../parts\"\nkey Tab\n");
        assert!(outside.is_err(), "inside HOME");
        assert!(parse("l.case", "case l\nlibrary parts\nkey Tab\n").is_err(), "quoted");
        let marked = parse("c.case", "cost \"timed minute\"\n").expect("a cost mark");
        assert_eq!(marked.steps[0].step, Step::Cost("timed minute".into()));
        assert!(parse("c.case", "cost\n").is_err());
        let partial = parse(
            "p.case",
            "covers one\nopen \"the reopen\"\nopen \"the bench\"\nkey Tab\n",
        )
        .expect("a partial journey reads");
        assert_eq!(partial.open, ["the reopen", "the bench"]);
        assert!(parse("p.case", "open the-reopen\nkey Tab\n").is_err());
        assert!(parse("p.case", "key Tab\nopen \"late\"\n").is_err());
        assert_eq!(
            case.records,
            [Fixture {
                kind: "plain".into(),
                title: "A \"quoted\" title".into(),
                body: String::new(),
                slug: None,
                quantity: 0.0
            }]
        );
        let button = |name: &str| Target {
            role: Some(Role::Button),
            name: name.into(),
            nth: None,
            within: None,
        };
        assert_eq!(
            case.steps[0].step,
            Step::Click(button("Add a condition"), false)
        );
        assert_eq!(case.steps[0].line, 7);
        assert_eq!(
            case.steps[1].step,
            Step::Expect(
                Target {
                    role: Some(Role::ComboBox),
                    name: "Condition".into(),
                    nth: Some(2),
                    within: Some("Protein Castle".into())
                },
                State::Value("Kind".into())
            )
        );
        let group = |name: &str| Target {
            role: Some(Role::Group),
            name: name.into(),
            nth: None,
            within: None,
        };
        assert_eq!(
            case.steps[2].step,
            Step::Expect(
                group("Edit panel"),
                State::Above(group("Controls"), 8.0, 0.1)
            )
        );
        assert_eq!(case.steps[3].step, Step::Key("Shift+Tab".into()));
        assert_eq!(
            case.steps[4].step,
            Step::Emit("edit-query".into(), Payload::Item("Relation Sand".into()))
        );
        assert_eq!(case.steps[5].step, Step::Gone(button("Kind")));
        let renamed = parse(
            "r.case",
            "retitle \"Lifecycle cedar\" \"Lifecycle cedar updated\"\n",
        )
        .expect("a retitle");
        assert_eq!(
            renamed.steps[0].step,
            Step::Retitle("Lifecycle cedar".into(), "Lifecycle cedar updated".into())
        );
        let measured = parse(
            "m.case",
            "expect group \"Edit panel\" width 420 within 0.1\n",
        )
        .expect("a measure");
        assert_eq!(
            measured.steps[0].step,
            Step::Expect(group("Edit panel"), State::Measure(2, 420.0, 0.1))
        );
        let moved = parse(
            "o.case",
            "wait for label \"Assistant request status\" in \"Fiotes\" other \"\"\n",
        )
        .expect("another text");
        assert_eq!(
            moved.steps[0].step,
            Step::Expect(
                Target {
                    role: Some(Role::Label),
                    name: "Assistant request status".into(),
                    nth: None,
                    within: Some("Fiotes".into())
                },
                State::Other(String::new())
            )
        );
        let dragged = parse(
            "d.case",
            "drag group \"Drawing surface\" from 68 80 to 128 130 to 568 100\n",
        )
        .expect("a drag");
        assert_eq!(
            dragged.steps[0].step,
            Step::Drag(
                group("Drawing surface"),
                Some([68.0, 80.0]),
                vec![[128.0, 130.0], [568.0, 100.0]],
                false
            )
        );
        let right = parse("d.case", "right-drag group \"Physics 2\" to 10 -20\n").expect("a drag");
        assert_eq!(
            right.steps[0].step,
            Step::Drag(group("Physics 2"), None, vec![[10.0, -20.0]], true)
        );
        let measured = parse("d.case",
            "sample 60\nright-drag group \"Card\" from 4 5 to 90 5 to 15 5 over 10\nsample frames 120\n",
        ).unwrap();
        assert_eq!(measured.steps[0].step, Step::Sample(60.));
        assert_eq!(
            measured.steps[1].step,
            Step::TimedDrag(
                group("Card"),
                Some([4., 5.]),
                vec![[90., 5.], [15., 5.]],
                true,
                10.
            )
        );
        assert_eq!(measured.steps[2].step, Step::SampleFrames(120));
        let idle = parse("d.case", "idle 3\n").unwrap();
        assert_eq!(idle.steps[0].step, Step::Idle(3.));
        for invalid in [
            "sample frames 0",
            "sample NaN",
            "sample 601",
            "idle 0",
            "drag group \"Card\" to 2 3 over 0",
            "drag group \"Card\" to 1 inf over 2",
        ] {
            assert!(parse("d.case", invalid).is_err(), "{invalid}");
        }
        assert!(
            parse("d.case", "drag group \"Drawing surface\"\n").is_err(),
            "a drag goes somewhere"
        );
        let wheeled = parse(
            "w.case",
            "wheel group \"Edit panel\" 12\nwheel group \"Edit panel\" at 410 600 -3\n",
        )
        .expect("a wheel");
        assert_eq!(
            wheeled.steps[0].step,
            Step::Wheel(group("Edit panel"), None, 12.0)
        );
        assert_eq!(
            wheeled.steps[1].step,
            Step::Wheel(group("Edit panel"), Some([410.0, 600.0]), -3.0)
        );
        let room = parse(
            "s.case",
            "record plain \"Room\" slug \"room\" quantity 3\nkey Tab\n",
        )
        .expect("a slug and a quantity");
        assert_eq!(
            room.records,
            [Fixture {
                kind: "plain".into(),
                title: "Room".into(),
                body: String::new(),
                slug: Some("room".into()),
                quantity: 3.0
            }]
        );
        let karma = parse("k.case", "rule \"tidy\" \"Tidy\" \"@room\" \">0\" \"@room = -1\"\nfrequency \"daily\" \"Daily\" \"1 day\"\nkey Tab\n").expect("a rule and a frequency");
        assert_eq!(
            karma.karma,
            [
                KarmaFixture::Rule {
                    slug: "tidy".into(),
                    name: "Tidy".into(),
                    fields: ["@room".into(), ">0".into(), "@room = -1".into()]
                },
                KarmaFixture::Frequency {
                    slug: "daily".into(),
                    name: "Daily".into(),
                    cadence: "1 day".into()
                }
            ]
        );
    }

    #[test]
    fn a_wrong_line_is_named_with_its_file_and_line() {
        let e = parse("x.case", "click button \"A\"\nsqueeze button \"B\"\n")
            .expect_err("an unknown step");
        assert!(e.starts_with("x.case:2: squeeze is not a step"), "{e}");
        let held = parse("x.case", "press k\nrelease k\n").expect("a held key");
        assert_eq!(held.steps[0].step, Step::Hold("k".into(), true));
        assert_eq!(held.steps[1].step, Step::Hold("k".into(), false));
        let e = parse("x.case", "click knob \"A\"\n").expect_err("an unknown role");
        assert!(e.starts_with("x.case:1: knob is not a role"), "{e}");
        let e = parse("x.case", "click button \"A\nkey Tab\n").expect_err("an open text");
        assert!(e.contains("not closed"), "{e}");
        let e = parse("x.case", "click button \"A\"\noutput 10x10\n")
            .expect_err("the head after a step");
        assert!(e.contains("before the first step"), "{e}");
        assert!(
            parse("x.case", "# nothing\n").is_err(),
            "a case without steps"
        );
    }

    #[test]
    fn a_case_names_its_separately_installed_providers_and_types_their_digest() {
        let case = parse(
            "p.case",
            "case tools\nprovider \"ngspice\"\nprovider \"iverilog\"\nclick field \"Reference digest\"\ndigest \"tools/ngspice\"\n",
        )
        .expect("the case reads");
        assert_eq!(case.providers, ["ngspice", "iverilog"]);
        assert_eq!(
            case.steps[1].step,
            Step::Digest(format!("{PROVIDERS}/ngspice"))
        );
        for bad in ["/usr/bin/ngspice", "../ngspice", ".hidden", "a b"] {
            let e = parse("b.case", &format!("provider \"{bad}\"\nkey Tab\n"))
                .expect_err("not a program name");
            assert!(e.contains("name a program, without a path"), "{bad}: {e}");
        }
        assert!(parse("d.case", "digest \"/etc/passwd\"\n").is_err());
        assert!(parse("d.case", "digest \"../x\"\n").is_err());
        let revoked = parse("r.case", "revoke \"ailuros-blank-site\"\n").expect("a revoke");
        assert_eq!(revoked.steps[0].step, Step::Revoke("ailuros-blank-site".into()));
        assert!(parse("r.case", "revoke \"/etc\"\n").is_err());
        assert!(parse("r.case", "revoke \"../x\"\n").is_err());
        let ringed = parse("f.case", "expect button \"Inspector\" ringed\n").expect("ringed");
        assert!(
            matches!(&ringed.steps[0].step, Step::Expect(_, State::Ringed)),
            "{:?}",
            ringed.steps[0].step
        );
        let read = parse("z.case", "archive \"site/Head.ailuros\"\n").expect("an archive");
        assert_eq!(read.steps[0].step, Step::Archive("site/Head.ailuros".into(), None));
        let held = parse(
            "z.case",
            "archive \"site/Head.ailuros\" holds \"bench/contacts.csv\" value \"*A2*\"\n",
        )
        .expect("an archive member");
        assert_eq!(
            held.steps[0].step,
            Step::Archive(
                "site/Head.ailuros".into(),
                Some(("bench/contacts.csv".into(), "*A2*".into()))
            )
        );
        assert!(parse("z.case", "archive \"a\" holds \"b\"\n").is_err());
        assert!(parse("z.case", "archive \"a\" omits \"../b\"\n").is_err());
        assert!(parse("z.case", "archive \"/etc/x\"\n").is_err());
        let altered = parse("a.case", "alter \"site/Head.ailuros\"\n").expect("an alter");
        assert_eq!(altered.steps[0].step, Step::Alter("site/Head.ailuros".into()));
        let repeat = parse("keys.case", "repeat 25\nkey Tab\nkey Enter\nend-repeat").unwrap();
        assert_eq!(repeat.steps.len(), 50);
        assert_eq!(repeat.steps[48].line, 2);
        assert_eq!(repeat.steps[49], repeat.steps[1]);
        for invalid in [
            "repeat 0\nkey Tab\nend-repeat", "repeat 2\nend-repeat",
            "repeat 2\nrepeat 2\nkey Tab\nend-repeat\nend-repeat",
            "key Tab\nend-repeat", "repeat 2\nkey Tab",
        ] {
            assert!(parse("keys.case", invalid).is_err(), "{invalid}");
        }

        let bounded = parse("w.case", "workload begin \"ailuros.room\"\nworkload end \"ailuros.room\"\n")
            .expect("a workload");
        assert_eq!(bounded.steps[0].step, Step::Workload("ailuros.room".into(), true));
        assert_eq!(bounded.steps[1].step, Step::Workload("ailuros.room".into(), false));
        assert!(parse("w.case", "workload pause \"ailuros.room\"\n").is_err());
        for invalid in [
            "workload begin \"ailuros.room\"",
            "workload end \"ailuros.room\"",
            "workload begin \"ailuros.room\"\nworkload end \"ailuros.study\"",
            "workload begin \"unknown\"\nworkload end \"unknown\"",
            "repeat 2\nworkload begin \"ailuros.room\"\nend-repeat\nworkload end \"ailuros.room\"",
        ] {
            assert!(parse("w.case", invalid).is_err(), "{invalid}");
        }
        let rewritten = parse("r.case", "rewrite \"f\" replace \"a\" with \"b\"\n").expect("a rewrite");
        assert_eq!(rewritten.steps[0].step, Step::Rewrite("f".into(), "a".into(), "b".into()));
        let detached = parse("d.case", "detach \"other\"\n").expect("a detach");
        assert_eq!(detached.steps[0].step, Step::Detach("other".into()));
        for bad in ["alter \"/etc/passwd\"\n", "alter \"../x\"\n", "detach \"/mnt\"\n"] {
            assert!(parse("x.case", bad).is_err(), "{bad}");
        }
        assert!(parse("l.case", "key Tab\nprovider \"ngspice\"\n").is_err());
    }

    #[test]
    fn a_journey_reads_its_clock_its_grants_and_its_clean_installation() {
        let case = parse(
            "j.case",
            "case ailuros_commodity\nclock virtual\nrecipient\ngrant read \"handoff/Head.ailuros\"\ngrant create \"out/Next.ailuros\"\nrelaunch\nadvance 60\nwait committed \"Edge count\"\ninterrupt \"before-replacement\"\nexpect label \"Edge count\" number 30720\nexpect label \"Meter reading\" number 2.5 within 0.001\n",
        )
        .expect("the case reads");
        assert_eq!((case.clock, case.recipient), (Clock::Virtual, true));
        assert_eq!(
            case.grants,
            [
                TestGrant {
                    mode: GrantMode::Read,
                    path: "handoff/Head.ailuros".into()
                },
                TestGrant {
                    mode: GrantMode::Create,
                    path: "out/Next.ailuros".into()
                }
            ]
        );
        let steps: Vec<&Step> = case.steps.iter().map(|l| &l.step).collect();
        let label = |name: &str| Target {
            role: Some(Role::Label),
            name: name.into(),
            nth: None,
            within: None,
        };
        assert_eq!(steps[0], &Step::Relaunch);
        assert_eq!(steps[1], &Step::Advance(60.0));
        assert_eq!(steps[2], &Step::Committed("Edge count".into(), None));
        let meter = parse("meter.case", r#"wait committed "Meter reading" number 2.5 within 0.001"#)
            .expect("a committed target");
        assert_eq!(meter.steps[0].step, Step::Committed("Meter reading".into(), Some((2.5, 0.001))));
        assert!(parse("bad.case", r#"wait committed "Meter reading" number 1 within -1"#).is_err());
        assert_eq!(steps[3], &Step::Interrupt("before-replacement".into()));
        assert_eq!(
            steps[4],
            &Step::Expect(label("Edge count"), State::Number(30_720.0, 0.0))
        );
        assert_eq!(
            steps[5],
            &Step::Expect(label("Meter reading"), State::Number(2.5, 0.001))
        );
        let e = parse("late.case", "relaunch\nkey Tab\nrelaunch\n").expect_err("a late relaunch");
        assert!(
            e.starts_with("late.case:3: relaunch comes before every other step"),
            "{e}"
        );
        let plain = parse("p.case", "key Tab\n").expect("a case");
        assert_eq!((plain.clock, plain.recipient), (Clock::Real, false));
        assert!(plain.grants.is_empty());
        assert_eq!(
            parse("r.case", "clock real\nkey Tab\n")
                .expect("real")
                .clock,
            Clock::Real
        );
    }

    #[test]
    fn a_journey_refuses_a_grant_outside_home_and_an_unnamed_interruption() {
        for invalid in [
            "grant read \"../elsewhere/Head.ailuros\"\nkey Tab\n",
            "grant read \"/abs/Head.ailuros\"\nkey Tab\n",
            "grant read \"\"\nkey Tab\n",
            "grant peek \"Head.ailuros\"\nkey Tab\n",
            "grant read Head.ailuros\nkey Tab\n",
            "key Tab\ngrant read \"Head.ailuros\"\n",
            "clock fast\nkey Tab\n",
            "key Tab\nclock virtual\n",
            "key Tab\nrecipient\n",
            "interrupt \"halfway\"\n",
            "interrupt before-replacement\n",
            "advance -1\n",
            "advance 86401\n",
            "advance soon\n",
            "wait landed \"Edge count\"\n",
            "wait committed Edge\n",
            "expect label \"Edge count\" number\n",
            "expect label \"Edge count\" number inf\n",
        ] {
            assert!(parse("x.case", invalid).is_err(), "{invalid}");
        }
        for point in INTERRUPTIONS {
            let case = parse("i.case", &format!("interrupt \"{point}\"\n")).expect("a point");
            assert_eq!(case.steps[0].step, Step::Interrupt(point.into()));
        }
        let e = parse("x.case", "interrupt \"later\"\n").expect_err("an unnamed point");
        assert!(
            e.contains("after-staging") && e.contains("after-replacement"),
            "{e}"
        );
    }

    #[test]
    fn a_case_sets_how_long_a_wait_may_see_nothing_change() {
        let plain = parse("x.case", "key Tab\n").expect("a case");
        assert_eq!(plain.patience, DEFAULT_PATIENCE);
        let patient = parse("x.case", "timeout 60\npatience 20\nkey Tab\n").expect("a case");
        assert_eq!((patient.timeout, patient.patience), (60.0, 20.0));
        let never = parse("x.case", "patience 0\nkey Tab\n").expect("a case");
        assert_eq!(never.patience, 0.0);
        let e = parse("x.case", "key Tab\npatience 3\n").expect_err("the head after a step");
        assert!(e.contains("before the first step"), "{e}");
    }

    #[test]
    fn fiote_workspace_fixtures_are_explicit_in_scripts_and_live_templates() {
        for source in [
            include_str!("../../cases/fiote-chat.case"),
            include_str!("../../cases/fiote-demeter.case"),
            include_str!("../../cases/fiote-ollama.case"),
            include_str!("../../cases/fiote-organ.case"),
            include_str!("../../cases/fiote-packing.case"),
            include_str!("../../cases/fiote-shopping.case"),
            include_str!("../../verification/fiote/live-list.case.in"),
            include_str!("../../verification/fiote/live-placement.case.in"),
        ] {
            let case = parse("x.case", &source.replace("@port@", "11434")).unwrap();
            assert!(case.fiote_workspace);
            assert!(case.data.is_some());
        }
        let via_ui = parse("x.case", include_str!("../../cases/fiote-workspace.case")).unwrap();
        assert!(!via_ui.fiote_workspace);
    }

    #[test]
    fn a_case_asks_for_its_scripted_provider_and_a_longer_limit() {
        let plain = parse("x.case", "type \"{home}\"\n").expect("a case");
        assert!(!plain.scripted_provider && plain.limit.is_none());
        let long = parse(
            "x.case",
            "provider scripted\nlimit 1200\ntype \"{provider}\"\n",
        )
        .expect("a case with its provider");
        assert!(long.scripted_provider);
        assert!(!plain.fiote_workspace);
        assert!(
            parse("x.case", "fiote workspace\nkey Tab\n")
                .unwrap()
                .fiote_workspace
        );
        assert!(parse("x.case", "key Tab\nfiote workspace\n").is_err());
        assert_eq!(long.limit, Some(1200));
        let e = parse("x.case", "key Tab\ntype \"{provider}\"\n").expect_err("no provider");
        assert!(
            e.starts_with("x.case:2: {provider} needs provider scripted"),
            "{e}"
        );
        assert!(parse("x.case", "type \"{ollama}\"\n").is_err());
        assert!(parse("x.case", "provider real\nkey Tab\n").is_err());
        assert!(parse("x.case", "limit 0\nkey Tab\n").is_err());
        assert!(parse("x.case", "key Tab\nprovider scripted\n").is_err());
    }
}
