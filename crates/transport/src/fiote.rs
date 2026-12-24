use async_trait::async_trait;
use engine::actions::ActionOutcome;
use fiote::{
    acp::terminal::{TerminalFrame, TerminalRequest},
    assistant::{Delegate, Directory, Handoff, Source},
    config::{Request, Status},
};
use nucleus::message::MessagePart;

#[async_trait]
pub trait Service: Send + Sync {
    async fn discover(&self, _offset: usize, _limit: usize) -> Result<Directory, String> {
        Err("Fiote discovery is unavailable for this connection.".into())
    }

    async fn delegate(&self, _source: Source, _request: Delegate) -> Result<Handoff, String> {
        Err("Fiote handoff is unavailable for this connection.".into())
    }

    async fn handoffs(&self, _thread: &str) -> Result<Vec<Handoff>, String> {
        Err("Fiote handoff inspection is unavailable for this connection.".into())
    }

    async fn terminal(&self, _request: TerminalRequest) -> Result<TerminalFrame, String> {
        Err("Terminal login is unavailable.".into())
    }

    async fn handle(&self, request: Request) -> Result<Status, String>;

    async fn send(&self, thread: &str, body: &str) -> Result<Option<ActionOutcome>, String>;

    async fn send_content(
        &self,
        thread: &str,
        body: &str,
        content: &[MessagePart],
    ) -> Result<Option<ActionOutcome>, String> {
        if content.is_empty() {
            self.send(thread, body).await
        } else {
            Err("This Fiote service does not accept attachments.".into())
        }
    }
}
