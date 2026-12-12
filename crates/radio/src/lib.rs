//! Opt-in short notes between manually paired Cells. No networking or database
//! listener starts here. Only "sync" opens a device.
#![forbid(unsafe_code)]

mod mail;
mod mesh;
mod seal;

use mail::Mail;
use seal::Identity;
use std::{
    fs::File,
    io::{self, Error, Read, Result},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

const HELP: &str = "lince radio [--data CELL_DIRECTORY] COMMAND
  identity                          Show the signed radio card for this Cell
  pair NAME !NODE_ID CARD           Pin a peer and its Meshtastic node (8 hex digits)
  send NAME                         Queue up to 140 UTF-8 bytes from stdin
  status                            List peers, pending notes and delivery receipts
  inbox                             Read received notes as JSON
  cancel ID                         Stop future attempts for a pending note
  forget NAME                       Remove pairing and its queued and received notes
  sync DEVICE [SECONDS]             Use a configured Meshtastic serial radio (default 60s)

Compare both cards in person before pairing. Radio notes expire after 24 hours.
Sync uses the primary channel and a dedicated radio. Existing Cell keys are required.";

fn invalid(message: &str) -> Error {
    Error::new(io::ErrorKind::InvalidInput, message)
}

fn now() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(Error::other)?
        .as_secs())
}

fn load_identity(directory: &Path) -> Result<Identity> {
    // Use the same private operational key as Cell::open, without instantiating
    // the network or silently generating a replacement if the Cell is absent.
    let file = File::open(directory.join("keys/organ-ed25519-v1.key")).map_err(|e| {
        Error::new(
            e.kind(),
            format!("Open an existing Cell's data directory ({e})"),
        )
    })?;
    let mut bytes = Zeroizing::new([0u8; 33]);
    let mut input = file.take(33);
    let mut len = 0;
    while len < bytes.len() {
        let n = input.read(&mut bytes[len..])?;
        if n == 0 {
            break;
        }
        len += n;
    }
    let seed = bytes[..len]
        .try_into()
        .map_err(|_| invalid("Invalid Cell key length"))?;
    Ok(Identity::new(seed))
}

pub fn run(args: &[String], default: Option<PathBuf>) -> Result<()> {
    let (directory, args) = match args {
        [option, path, rest @ ..] if option == "--data" => (Some(PathBuf::from(path)), rest),
        _ => (default, args),
    };
    if args.is_empty() || matches!(args[0].as_str(), "help" | "--help" | "-h") {
        println!("{HELP}");
        return Ok(());
    }
    let directory = directory.ok_or_else(|| invalid("Provide --data CELL_DIRECTORY"))?;
    let identity = load_identity(&directory)?;
    if args == ["identity"] {
        println!("{}", identity.card);
        return Ok(());
    }
    let mail = Mail::new(&directory, identity);
    let now = now()?;
    match args {
        [command, name, node, card] if command == "pair" => {
            let id = node.strip_prefix('!').unwrap_or(node);
            if id.len() != 8 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(invalid(
                    "Supply the 8 hex digits of the remote radio node ID",
                ));
            }
            mail.pair(
                now,
                name,
                u32::from_str_radix(id, 16).map_err(Error::other)?,
                card,
            )?;
        }
        [command, name] if command == "send" => {
            let mut text = String::new();
            io::stdin()
                .take((seal::MAX_TEXT + 3) as u64)
                .read_to_string(&mut text)?;
            let text = text
                .strip_suffix("\r\n")
                .or_else(|| text.strip_suffix('\n'))
                .unwrap_or(&text);
            println!("{}", mail.send(now, name, text)?);
        }
        [command] if command == "status" => println!("{}", mail.status(now)?),
        [command] if command == "inbox" => println!("{}", mail.inbox(now)?),
        [command, id] if command == "cancel" => mail.cancel(now, id)?,
        [command, name] if command == "forget" => mail.forget(now, name)?,
        [command, device, rest @ ..] if command == "sync" && rest.len() <= 1 => {
            let seconds = rest
                .first()
                .map_or(Some(60), |value| value.parse::<u64>().ok())
                .filter(|n| (1..=86_400).contains(n))
                .ok_or_else(|| invalid("Sync duration must be between 1 and 86400 seconds"))?;
            mesh::sync(&mail, device, seconds)?;
            println!("{}", mail.status(crate::now()?)?);
        }
        _ => return Err(invalid(HELP)),
    }
    Ok(())
}

#[cfg(test)]
mod tests;
