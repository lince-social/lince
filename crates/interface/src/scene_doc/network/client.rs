//! A peer keeps its verified tree across disconnects. Each ask has its own
//! bidirectional stream. Host pushes use ordered, server-initiated streams.
use engine::wire::{ALPN_DOCUMENT, DIAL_TIMEOUT, MAX_FRAME_BYTES};
use lince_journal::codec::decode;
use tokio::time::timeout;

use super::*;

struct Replica {
    address: PeerAddr,
    visitor: bool,
    peer: Peer,
    session: Option<DocumentConnection>,
    pointers: Pointers,
    bytes: usize,
}

impl Drop for Replica {
    fn drop(&mut self) {
        self.disconnect();
    }
}

impl Replica {
    fn disconnect(&mut self) {
        if let Some(conn) = self.session.take() {
            conn.close(0u32.into(), b"replica offline");
        }
        self.peer.disconnect();
        self.pointers = Pointers::default();
    }

    async fn connect(&mut self, wire: &Wire, token: Option<Token>) -> Result<String> {
        if self.session.is_some() {
            return Err("Already connected".into());
        }
        let conn = timeout(
            DIAL_TIMEOUT,
            wire.endpoint().connect(self.address.clone(), ALPN_DOCUMENT),
        )
        .await
        .map_err(message)?
        .map_err(message)?;
        if conn.remote_id() != self.address.id {
            conn.close(0u32.into(), b"wrong document host");
            return Err("The authenticated node differs from the invitation".into());
        }
        self.session = Some(conn);
        self.bytes = 0;
        let before = self.peer.received();
        let ask = self.peer.join(token.as_ref());
        self.exchange(Next::Ask(ask)).await?;
        let after = self.peer.received();
        Ok(format!(
            "Joined as {} · {} ops · {} chunks · {} request and answer bytes",
            self.peer.role().ok_or("Missing document role")?.name(),
            after.ops.saturating_sub(before.ops),
            after.chunks.saturating_sub(before.chunks),
            self.bytes
        ))
    }

    async fn ask(&mut self, bytes: &[u8]) -> Result<Vec<u8>> {
        let connection = self.session.as_ref().ok_or("Disconnected")?;
        let reply = timeout(DIAL_TIMEOUT, async {
            let (mut send, mut recv) = connection.open_bi().await.map_err(message)?;
            send.write_all(&[u8::from(self.visitor)])
                .await
                .map_err(message)?;
            send.write_all(bytes).await.map_err(message)?;
            send.finish().map_err(message)?;
            recv.read_to_end(MAX_FRAME_BYTES).await.map_err(message)
        })
        .await
        .map_err(message)??;
        self.bytes = self.bytes.saturating_add(bytes.len() + 1 + reply.len());
        Ok(reply)
    }

    async fn exchange(&mut self, mut next: Next) -> Result<()> {
        for _ in 0..128 {
            match next {
                Next::Idle => return Ok(()),
                Next::Ask(ask) => {
                    let answer = self.ask(&ask).await?;
                    next = self.peer.receive(&answer).map_err(message)?;
                }
                Next::Receipt { .. } => {
                    // The corresponding live push may still be in flight. Read
                    // the accepted state before issuing a dependent edit.
                    next = Next::Ask(self.peer.sync().ok_or("Session closed")?);
                }
                Next::Left | Next::Described(_) => return Err("Unexpected host response".into()),
            }
        }
        Err("The replica could not settle within 128 exchanges".into())
    }

    async fn move_by(&mut self, index: usize, count: usize) -> Result<String> {
        let ids = brackets(self.peer.document().ok_or("No document")?)?;
        for _ in 0..count {
            let step = super::super::invite::step(
                self.peer.document().ok_or("Missing document")?,
                ids[index],
                if count > 1 { 10 } else { 100 },
            )?;
            let ask = self
                .peer
                .edit(&nucleus::new_uid("move"), vec![step])
                .ok_or("Disconnected")?;
            self.exchange(Next::Ask(ask)).await?;
        }
        Ok(format!("Accepted {count} moves"))
    }

    fn show(&self, ui: &Ui, ids: [SlotId; 2]) {
        if let (Some(doc), Some(revision)) = (self.peer.document(), self.peer.revision()) {
            ui.put(
                ui.document,
                format!(
                    "{} placements · revision {} · {} edits\n{}",
                    doc.placements.len(),
                    revision.short(),
                    self.peer.seen(),
                    positions(doc, ids)
                ),
            );
        }
    }

    async fn connected(&mut self, actions: &mut mpsc::Receiver<Action>, ui: &Ui) -> Result<bool> {
        let conn = self.session.clone().ok_or("Disconnected")?;
        let ids = brackets(self.peer.document().ok_or("No document")?)?;
        self.show(ui, ids);
        let started = Instant::now();
        loop {
            let wake = self.pointers.wake(milliseconds(started));
            tokio::select! {
                action = actions.recv() => match action {
                    None | Some(Action::Stop) => return Ok(false),
                    Some(Action::Disconnect) => return Ok(true),
                    Some(Action::Move(index, count)) => {
                        match self.move_by(index, count).await {
                            Ok(text) => ui.say(text),
                            Err(error) if self.peer.session().is_some() => ui.say(error),
                            Err(error) => return Err(error),
                        }
                        self.show(ui, ids);
                    }
                    Some(Action::Invite(_) | Action::Revoke | Action::SetRole(..)) => ui.say("Only the host manages invitations"),
                    Some(Action::Reconnect) => ui.say("Already connected"),
                    Some(other) => self.pointers.action(other, ids),
                },
                stream = conn.accept_uni() => {
                    let mut stream = stream.map_err(message)?;
                    let bytes = timeout(DIAL_TIMEOUT, stream.read_to_end(MAX_FRAME_BYTES))
                        .await.map_err(message)?.map_err(message)?;
                    let Ok(Answer::Update(update)) = decode(&bytes) else {
                        return Err("Invalid document push".into());
                    };
                    // A synchronous edit acknowledgement may already have
                    // caught up with this push. Never rewind a newer replica.
                    if update.seq > self.peer.seen() {
                        let next = self.peer.receive(&bytes).map_err(message)?;
                        self.exchange(next).await?;
                        self.show(ui, ids);
                    }
                }
                packet = conn.read_datagram() => {
                    self.pointers.receive(&packet.map_err(message)?, milliseconds(started));
                }
                _ = tokio::time::sleep(wake), if self.pointers.desired.is_some()
                    || !self.pointers.others.is_empty() => {},
            }
            let now = milliseconds(started);
            if let Some(packet) = self.pointers.packet(now) {
                if packet.len() >= MAX_DATAGRAM {
                    return Err("Pointer payload exceeds the presence limit".into());
                }
                conn.send_datagram(packet.into()).map_err(message)?;
            }
            if let Some(doc) = self.peer.document() {
                self.pointers.display(ui, doc, ids, now);
            }
        }
    }
}

pub(super) async fn run(
    wire: Arc<Wire>,
    ticket: String,
    ui: Ui,
    mut actions: mpsc::Receiver<Action>,
) -> Result<()> {
    let (address, visitor, secret): (PeerAddr, bool, [u8; 32]) =
        serde_json::from_str(&ticket).map_err(|_| "Invalid document invitation")?;
    let mut replica = Replica {
        address,
        visitor,
        peer: Peer::new(Interest::all()),
        session: None,
        pointers: Pointers::default(),
        bytes: 0,
    };
    let mut token = Some(Token(secret));
    loop {
        match replica.connect(&wire, token.take()).await {
            Ok(status) => {
                ui.say(status);
                match replica.connected(&mut actions, &ui).await {
                    Ok(false) => return Ok(()),
                    Ok(true) => ui.say("Disconnected · cached revision retained"),
                    Err(error) => ui.say(format!("Connection lost · {error}")),
                }
            }
            Err(error) if replica.peer.revision().is_some() => ui.say(error),
            Err(error) => return Err(error),
        }
        replica.disconnect();
        ui.clear_pointers();
        loop {
            match actions.recv().await {
                None | Some(Action::Stop) => return Ok(()),
                Some(Action::Reconnect) => break,
                _ => ui.say("Reconnect to use the current document"),
            }
        }
    }
}

#[cfg(test)]
mod tests;
