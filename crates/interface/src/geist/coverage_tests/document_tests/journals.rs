//! Use only folders submitted to the same native file-choice boundary
//! as the editor. A lost response must never duplicate its operation.
use super::*;

impl Mounted {
    pub(super) async fn accepted(&mut self, c: &mut Cases) {
        use ui::accepted::Action as A;
        let a = Command::Accepted;
        let copy = self.request(c, a(A::Copy)).await;
        let receipt = &copy["accepted"]["receipt"];
        let id = receipt["request"].as_str().unwrap();
        assert!(!id.is_empty());
        let found = self.request(c, a(A::Find { request: id.into() })).await;
        assert_eq!(found["accepted"]["receipt"], *receipt);
        let recovered = self.request(c, a(A::Recover)).await;
        assert_eq!(recovered["accepted"]["receipt"], *receipt);
        self.request(
            c,
            a(A::Move {
                metres: ["3".into(), "2".into(), "1".into()],
            }),
        )
        .await;
        self.request(c, a(A::Undo)).await;
        let measured = self.request(c, a(A::Measure)).await;
        assert!(measured["accepted"]["measurement"]["metres"].is_number());
        let held = self.request(c, a(A::Hold)).await;
        assert_eq!(held["accepted"]["held"], true);
        self.request(c, a(A::Deliver)).await;
        self.request(c, a(A::Hold)).await;
        let cancelled = self.request(c, a(A::Cancel)).await;
        assert_eq!(cancelled["accepted"]["held"], false);
        let interrupted = self.request(c, a(A::Interrupt)).await;
        assert_eq!(interrupted["accepted"]["pending"], true);
        let retried = self.request(c, a(A::Retry)).await;
        assert_eq!(retried["accepted"]["pending"], false);
        let count = |v: &Value| v["parts"][0]["placements"].as_array().unwrap().len();
        assert_eq!(count(&retried), count(&interrupted) + 1);
    }

    pub(super) async fn library(&mut self, c: &mut Cases, dir: &Path) {
        use ui::library::Action as A;
        let a = Command::Library;
        let example = self.request(c, a(A::Example)).await;
        self.input.offer(dir.join("showoff-parts.workspace"));
        let read = self.request(c, a(A::Browse)).await;
        assert_eq!(example["library"]["source"], read["library"]["source"]);
        let catalog = read["library"]["source"]["available"].as_array().unwrap();
        assert!(!catalog.is_empty());
        let mut complete = false;
        for index in 0..catalog.len() {
            let reviewed = self.request(c, a(A::Review(index))).await;
            if reviewed["library"]["review"]["complete"] == true {
                complete = true;
                break;
            }
        }
        assert!(complete);
        let imported = self.request(c, a(A::Import)).await;
        let library = &imported["library"];
        let index = library["local"]
            .as_array()
            .unwrap()
            .iter()
            .position(|row| row["pin"] == library["inspected"]["pin"])
            .unwrap();
        let read = self.request(c, a(A::Inspect(index))).await;
        assert_eq!(read["library"]["inspected"]["can_require"], true);
        self.request(c, a(A::Require)).await;
        let restricted = self.request(c, a(A::SetLocalOnly(true))).await;
        assert_eq!(restricted["library"]["inspected"]["local_only"], true);
        self.request(c, a(A::Place)).await;
    }

    pub(super) async fn one_store(&mut self, c: &mut Cases, dir: &Path) {
        use ui::one_store::Action as A;
        let a = Command::OneStore;
        let path = dir.join("one-store");
        self.input.offer(path.clone());
        let doc = self.request(c, a(A::Fill)).await;
        let moved = self.request(c, a(A::Move)).await;
        assert_ne!(
            doc["one_store"]["store"]["revision"],
            moved["one_store"]["store"]["revision"]
        );
        let armed = self.request(c, a(A::Interrupt)).await;
        assert_eq!(armed["one_store"]["armed"], true);
        self.request(c, a(A::Move)).await;
        self.input.offer(path);
        let reopened = self.request(c, a(A::Reopen)).await;
        assert_eq!(reopened["one_store"]["store"], moved["one_store"]["store"]);
    }
}
