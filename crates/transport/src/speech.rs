use async_trait::async_trait;

pub use fiote::speech::{Job, Request, Status};

#[async_trait]
pub trait Service: Send + Sync {
    async fn handle(&self, request: Request) -> Result<Status, String>;
}
