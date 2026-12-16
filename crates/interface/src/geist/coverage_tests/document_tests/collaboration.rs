//! Private journal participants and offline requests only. Exercise
//! denied editor work as explicit refusal readbacks of the simulator.
use super::*;

impl Mounted {
    pub(super) async fn authorized(&mut self, c: &mut Cases) {
        use ui::authorized::{Action as A, Who};
        let a = Command::Authorized;
        self.request(c, a(A::Load)).await;
        self.request(c, a(A::AskAs(Who::Host))).await;
        self.request(c, a(A::Query)).await;
        self.request(c, a(A::Next)).await;
        self.request(c, a(A::AskAs(Who::Editor))).await;
        self.request(c, a(A::Query)).await;
        self.request(c, a(A::Capture)).await;
        self.request(c, a(A::Narrow)).await;
        self.request(c, a(A::Check)).await;
        self.request(c, a(A::Late)).await;
        assert_eq!(self.read()["status"], ui::authorized::LATE_REFUSED);
        self.request(c, a(A::Hide)).await;
    }

    pub(super) async fn fiote_context(&mut self, c: &mut Cases) {
        use ui::fiote_context::{Action as A, Chosen, Reader};
        let a = Command::FioteContext;
        self.request(c, a(A::Load)).await;
        self.request(c, a(A::ReadAs(Reader::Host))).await;
        self.request(c, a(A::Select(Chosen::Corner))).await;
        self.request(c, a(A::Whole)).await;
        self.request(c, a(A::Move)).await;
        let after = self.request(c, a(A::Since)).await;
        assert!(after["fiote_context"]["shown"]["delta"].is_array());
        let hand = self.request(c, a(A::Hand)).await;
        assert!(hand["fiote_context"]["handed"]["total"].is_number());
        self.request(c, a(A::Select(Chosen::Many))).await;
        let first = self.request(c, a(A::Whole)).await;
        assert_eq!(first["fiote_context"]["shown"]["more"], true);
        self.request(c, a(A::Next)).await;
    }

    pub(super) async fn second_writer(&mut self, c: &mut Cases) {
        use ui::second_writer::{
            Action as A,
            Writer::{Second, This},
        };
        let a = Command::SecondWriter;
        self.request(c, a(A::Open)).await;
        for writer in [This, Second] {
            self.request(
                c,
                a(A::Move {
                    writer,
                    placement: 0,
                }),
            )
            .await;
        }
        self.request(c, a(A::Publish)).await;
        assert_eq!(
            self.read()["status"],
            ui::second_writer::published(1, 1, false)
        );
        self.request(c, a(A::DiscardKept)).await;
        self.request(c, a(A::Disconnect)).await;
        self.request(
            c,
            a(A::Move {
                writer: Second,
                placement: 1,
            }),
        )
        .await;
        self.request(
            c,
            a(A::Move {
                writer: This,
                placement: 0,
            }),
        )
        .await;
        self.request(c, a(A::Publish)).await;
        self.request(c, a(A::Reconnect)).await;
        assert_eq!(self.read()["status"], ui::second_writer::reconnected(1, 0));
    }

    pub(super) async fn delegation(&mut self, c: &mut Cases) {
        use ui::delegation::{Action as A, Intent::*};
        let a = Command::Delegation;
        self.request(c, a(A::Open)).await;
        self.request(c, a(A::Ask(PlaceCopy))).await;
        self.request(c, a(A::Deliver)).await;
        assert_eq!(
            self.read()["status"],
            ui::delegation::accepted("created Bracket assembly 3")
        );
        self.request(c, a(A::Undo)).await;
        self.request(c, a(A::Ask(PlaceCopy))).await;
        self.request(c, a(A::Cancel)).await;
        self.request(c, a(A::Deliver)).await;
        assert_eq!(
            self.read()["status"],
            ui::delegation::refused("the request was cancelled")
        );
        self.request(c, a(A::Ask(MoveOutside))).await;
        self.request(c, a(A::Deliver)).await;
        assert_eq!(
            self.read()["status"],
            ui::delegation::refused("Bracket assembly 2 is outside the delegation's scope")
        );
        self.request(c, a(A::Ask(MoveCopy))).await;
        self.request(c, a(A::Deliver)).await;
        self.request(c, a(A::Provider)).await;
        self.request(c, a(A::Move { placement: 0 })).await;
        self.request(c, a(A::Provider)).await;
        self.request(c, a(A::Ask(PlaceCopy))).await;
        self.request(c, a(A::Revoke)).await;
        self.request(c, a(A::Deliver)).await;
        assert_eq!(
            self.read()["status"],
            ui::delegation::refused("the delegation was revoked")
        );
        self.request(c, a(A::Reopen)).await;
    }

    pub(super) async fn invite(&mut self, c: &mut Cases) {
        use ui::invite::{Action as A, Preset};
        let a = Command::Invite;
        for step in [
            A::Host,
            A::InviteEditor,
            A::Visitors(true),
            A::InviteVisitor,
            A::EditorMove,
            A::EditorMoveOther,
        ] {
            self.request(c, a(step)).await;
        }
        assert_eq!(self.read()["status"], ui::invite::OUTSIDE);
        self.request(c, a(A::EditorBind)).await;
        self.request(c, a(A::VisitorMove)).await;
        assert_eq!(self.read()["status"], ui::invite::READ_ONLY);
        for step in [
            A::Disconnect,
            A::EditorTen,
            A::Reconnect,
            A::Revoke,
            A::Delayed,
        ] {
            self.request(c, a(step)).await;
        }
        assert_eq!(self.read()["status"], ui::invite::DELAYED_REFUSED);
        for step in [
            A::Host,
            A::InviteEditor,
            A::EditorBind,
            A::Preflight,
            A::Budget(Preset::Roomy),
            A::JoinGuest,
            A::GuestRetry,
        ] {
            self.request(c, a(step)).await;
        }
    }

    pub(super) async fn presence(&mut self, c: &mut Cases) {
        use ui::presence::Action as A;
        for step in [
            A::Host,
            A::EditorShare,
            A::VisitorShare,
            A::VisitorView,
            A::EditorMove,
            A::Glide,
            A::EditorStop,
            A::EditorShare,
            A::Disconnect,
            A::Reconnect,
            A::End,
        ] {
            self.request(c, Command::Presence(step)).await;
        }
    }
}
