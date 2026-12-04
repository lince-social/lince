//! Record edits saved through the Cell's edit journal.

use engine::record_change::Request;

use super::{Session, action_error, actions::action_ok};
use crate::ServerMessage;

impl Session {
    /// Journals an edit and answers once it is saved locally. Its applied
    /// result arrives later through [`Session::completion`].
    pub(super) async fn edit(&mut self, request: Request) -> Vec<ServerMessage> {
        let id = request.id.clone();
        if self.subject.is_some() {
            return vec![ServerMessage::Error {
                id,
                message: "Journaled edits are available to the local session; send a signed Action"
                    .into(),
                code: Some("edit_local_only".into()),
            }];
        }
        match self.engine.journal_edit(request, None).await {
            Ok(applied) => {
                let completions = self.completions.0.clone();
                let reply = id.clone();
                tokio::spawn(async move {
                    let message = match applied.await {
                        Ok(Ok(outcome)) => action_ok(reply, outcome),
                        Ok(Err((message, code))) => ServerMessage::Error {
                            id: reply,
                            message,
                            code,
                        },
                        Err(_) => ServerMessage::Error {
                            id: reply,
                            message:
                                "The edit is saved and will be applied when the Cell starts again"
                                    .into(),
                            code: Some("edit_deferred".into()),
                        },
                    };
                    let _ = completions.send(message);
                });
                vec![ServerMessage::Journaled { id }]
            }
            Err(error) => vec![action_error(id, error)],
        }
    }

    /// Waits for the next result of work that finished after its request was
    /// answered: the applied result of a journaled edit. A driver polls it
    /// beside requests and sync events.
    pub async fn completion(&mut self) -> Option<ServerMessage> {
        self.completions.1.recv().await
    }

    /// The next finished result, if one is waiting.
    pub fn try_completion(&mut self) -> Option<ServerMessage> {
        self.completions.1.try_recv().ok()
    }
}
