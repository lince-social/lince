//! Use identities and coordinate systems returned by the mounted inspector.
//! A saved placement must remain the same occurrence after opening again.
use super::*;

impl Mounted {
    pub(super) async fn assembly(&mut self, c: &mut Cases) {
        use ui::assembly::Action as A;
        let a = Command::Assembly;
        let doc = self.request(c, a(A::Open)).await;
        let rows = &doc["assembly"]["rows"];
        assert_eq!(rows.as_array().unwrap().len(), 6);
        let screw = argument(&rows[2]["key"]);
        self.request(c, a(A::Select { key: screw.clone() })).await;
        let turned = self
            .request(
                c,
                a(A::Turn {
                    degrees: ["90".into(), "0".into(), "45".into()],
                }),
            )
            .await;
        assert_eq!(turned["assembly"]["selected"]["overridden"], true);
        assert_eq!(turned["assembly"]["rows"][5]["overridden"], false);
        self.request(c, a(A::Undo)).await;
        self.request(c, a(A::Redo)).await;
        let reopened = self.request(c, a(A::Reopen)).await;
        assert_eq!(reopened["assembly"]["rows"][2]["key"], screw.as_ref());
        assert_eq!(reopened["assembly"]["rows"][2]["overridden"], true);
        self.request(
            c,
            a(A::Select {
                key: argument(&rows[0]["key"]),
            }),
        )
        .await;
        self.request(c, a(A::Link)).await;
    }

    pub(super) async fn mount(&mut self, c: &mut Cases) {
        use ui::mount::Action as A;
        let a = Command::Mount;
        self.request(c, a(A::Open)).await;
        self.request(c, a(A::Mount)).await;
        let local = self
            .request(
                c,
                a(A::Place {
                    at: ["0.5".into(), "0.2".into()],
                    offset: "0.01".into(),
                    turn: "0".into(),
                }),
            )
            .await;
        assert_eq!(local["mount"]["sand"], json!(["0.5", "1.2", "-1.94"]));
        let turned = self
            .request(
                c,
                a(A::TurnWall {
                    degrees: "90".into(),
                }),
            )
            .await;
        let rebuilt = self.request(c, a(A::Retriangulate)).await;
        assert_eq!(turned["mount"]["sand"], rebuilt["mount"]["sand"]);
        self.request(c, a(A::Remove)).await;
        self.request(c, a(A::PutBack)).await;
        let repaired = self.request(c, a(A::Repair)).await;
        self.request(c, a(A::Undo)).await;
        self.request(c, a(A::Redo)).await;
        let back = self.request(c, a(A::Reopen)).await;
        assert_eq!(back["mount"]["sand"], repaired["mount"]["sand"]);
    }

    pub(super) async fn frames(&mut self, c: &mut Cases) {
        use ui::frames::Action as A;
        let a = Command::Frames;
        let doc = self.request(c, a(A::Open)).await;
        let rows = doc["frames"]["rows"].as_array().unwrap();
        let key = argument(&rows.iter().find(|r| r["selected"] == true).unwrap()["key"]);
        self.request(c, a(A::Select { key })).await;
        let moved = self.request(c, a(A::MoveParent)).await;
        assert_eq!(doc["frames"]["readings"], moved["frames"]["readings"]);
        self.request(
            c,
            a(A::Calibrate {
                canvas: "0.01".into(),
                magnification: "1000000".into(),
            }),
        )
        .await;
        let adjusted = self
            .request(
                c,
                a(A::Declare {
                    metres: "0.001".into(),
                }),
            )
            .await;
        assert_ne!(adjusted["frames"]["readings"], moved["frames"]["readings"]);
        let undo = self.request(c, a(A::Undo)).await;
        assert_eq!(undo["frames"]["readings"], moved["frames"]["readings"]);
        self.request(c, a(A::Redo)).await;
        self.request(c, a(A::Chain)).await;
        self.request(c, a(A::MeasureRoot)).await;
        assert_eq!(self.read()["status"], ui::frames::beyond_limit(17, 16));
        self.request(c, a(A::Reopen)).await;
    }

    pub(super) async fn named_selection(&mut self, c: &mut Cases) {
        use ui::named_selection::Action as A;
        let a = Command::NamedSelection;
        self.request(c, a(A::Open)).await;
        let doc = self
            .request(
                c,
                a(A::Name {
                    triangle: "7".into(),
                    name: "Handle face".into(),
                }),
            )
            .await;
        let key =
            argument(&selected(&doc["named_selection"]["rows"], "name", "Handle face")["key"]);
        self.request(c, a(A::Select { key: key.clone() })).await;
        self.request(c, a(A::Reorder)).await;
        self.request(c, a(A::Split)).await;
        let repaired = self.request(c, a(A::Repair { face: 12 })).await;
        self.request(c, a(A::Undo)).await;
        self.request(c, a(A::Redo)).await;
        let back = self.request(c, a(A::Reopen)).await;
        let row = selected(&back["named_selection"]["rows"], "name", "Handle face");
        assert_eq!(row["key"], key.as_ref());
        assert_eq!(
            row["state"],
            selected(&repaired["named_selection"]["rows"], "name", "Handle face")["state"]
        );
    }

    pub(super) async fn behavior(&mut self, c: &mut Cases) {
        use ui::behavior::Action as A;
        let a = Command::Behavior;
        let doc = self.request(c, a(A::Open)).await;
        let revision = argument(
            &selected(
                &doc["behavior"]["selected"]["choices"],
                "name",
                "Timed trigger",
            )["revision"],
        );
        let switch = self.request(c, a(A::Choose { revision })).await;
        assert_eq!(switch["behavior"]["rows"][0]["model"], "Timed trigger");
        self.request(c, a(A::Undo)).await;
        self.request(c, a(A::Redo)).await;
        self.request(c, a(A::Undo)).await;
        let configured = self
            .request(
                c,
                a(A::Parameters {
                    values: vec!["120".into(), "4".into()],
                }),
            )
            .await;
        let key = argument(&configured["behavior"]["rows"][1]["key"]);
        self.request(c, a(A::Select { key: key.clone() })).await;
        let back = self.request(c, a(A::Reopen)).await;
        assert_eq!(back["behavior"]["rows"][1]["key"], key.as_ref());
        self.request(c, a(A::UpdateSource)).await;
    }

    pub(super) async fn views(&mut self, c: &mut Cases) {
        use ui::views::Action as A;
        let a = Command::Views;
        let doc = self.request(c, a(A::Open)).await;
        let key = argument(&selected(&doc["views"]["occurrences"], "name", "Probe B")["key"]);
        let picked = self
            .request(
                c,
                a(A::Pick {
                    view: 0,
                    key: key.clone(),
                }),
            )
            .await;
        let at =
            serde_json::from_value(picked["views"]["views"][1]["selection_at"].clone()).unwrap();
        let revision = argument(&picked["views"]["store"]["revision"]);
        let inspected = self
            .request(
                c,
                a(A::PickAt {
                    view: 1,
                    at,
                    revision,
                }),
            )
            .await;
        assert_eq!(
            selected(&inspected["views"]["occurrences"], "key", &key)["selected"],
            true
        );
        self.request(c, a(A::Show { unit: "pm".into() })).await;
        self.request(c, a(A::Type { x: "400.03".into() })).await;
        let rescaled = self
            .request(
                c,
                a(A::Reexpress {
                    metres: "0.000000000001".into(),
                }),
            )
            .await;
        self.request(c, a(A::Undo)).await;
        self.request(c, a(A::Redo)).await;
        let back = self.request(c, a(A::Reopen)).await;
        assert_eq!(rescaled["views"]["source"], back["views"]["source"]);
    }

    pub(super) async fn presentations(&mut self, c: &mut Cases) {
        use ui::presentations::{Action as A, Which};
        let a = Command::Presentations;
        let doc = self.request(c, a(A::Open)).await;
        let key =
            argument(&selected(&doc["presentations"]["occurrences"], "name", "Part 2")["key"]);
        self.request(c, a(A::Present { which: Which::Hud })).await;
        self.request(
            c,
            a(A::Select {
                which: Which::Hud,
                key,
            }),
        )
        .await;
        self.request(c, a(A::Input { which: Which::Hud })).await;
        let moved = self.request(c, a(A::Type { x: "0.75".into() })).await;
        assert_eq!(moved["presentations"]["input"], "hud");
        let back = self.request(c, a(A::Reopen)).await;
        assert_eq!(back["presentations"]["input"], "hud");
        self.request(c, a(A::Close { which: Which::Hud })).await;
        self.request(c, a(A::Population)).await;
        self.request(c, a(A::Cameras(2))).await;
        self.request(c, a(A::Cameras(0))).await;
    }
}
