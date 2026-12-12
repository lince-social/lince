//! The Cell signs a separate radio key for manual pairing. Messages use one
//! directional key per peer and purpose. Receipts repeat the original nonce
//! and time with an empty body under the reverse receipt key.
use super::{Result, invalid};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use chacha20poly1305::{
    ChaCha20Poly1305,
    aead::{Aead, KeyInit, Payload},
};
use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use hkdf::Hkdf;
use sha2::Sha256;
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

const CARD: &[u8] = b"lince.radio.v1 pairing";
const MAGIC: &[u8] = b"LR\x01";
const NOTE: u8 = 1;
const ACK: u8 = 2;
const HEADER: usize = 24;
const TAG: usize = 16;
pub const MAX_TEXT: usize = 140;
pub const LIFETIME: u64 = 86_400;

pub struct Identity {
    pub card: String,
    secret: StaticSecret,
    public: [u8; 32],
    signing: [u8; 32],
}

impl Identity {
    pub fn new(seed: &[u8; 32]) -> Self {
        let signing = SigningKey::from_bytes(seed);
        let mut key = Zeroizing::new([0u8; 32]);
        Hkdf::<Sha256>::new(None, seed)
            .expand(b"lince.radio.v1 x25519", &mut *key)
            .expect("32 byte key");
        let secret = StaticSecret::from(*key);
        let public = PublicKey::from(&secret).to_bytes();
        let signature = signing.sign(&[CARD, &public].concat()).to_bytes();
        let signing = signing.verifying_key().to_bytes();
        let card = B64.encode([signing.as_slice(), &public, &signature].concat());
        Self {
            card,
            secret,
            public,
            signing,
        }
    }

    pub fn pair(&self, card: &str) -> Result<Link> {
        let bad = || invalid("Enter a valid signed radio card from a different Cell");
        if card.len() != 171 {
            return Err(bad());
        }
        let bytes = B64.decode(card).map_err(|_| bad())?;
        let signing: [u8; 32] = bytes[..32].try_into().map_err(|_| bad())?;
        let public: [u8; 32] = bytes[32..64].try_into().map_err(|_| bad())?;
        let signature = Signature::from_slice(&bytes[64..]).map_err(|_| bad())?;
        VerifyingKey::from_bytes(&signing)
            .map_err(|_| bad())?
            .verify_strict(&[CARD, &public].concat(), &signature)
            .map_err(|_| bad())?;
        let shared = self.secret.diffie_hellman(&PublicKey::from(public));
        if signing == self.signing || public == self.public || !shared.was_contributory() {
            return Err(bad());
        }
        // Both identities are bound to the channel, including the Cell keys.
        let kdf = Hkdf::<Sha256>::new(Some(b"lince.radio.v1 link"), shared.as_bytes());
        let derive = |from: &[u8; 32], to: &[u8; 32], kind: u8| {
            let mut key = Zeroizing::new([0; 32]);
            kdf.expand(&[from.as_slice(), to, &[kind]].concat(), &mut *key)
                .expect("32 byte key");
            ChaCha20Poly1305::new((&*key).into())
        };
        Ok(Link {
            note_out: derive(&self.signing, &signing, NOTE),
            note_in: derive(&signing, &self.signing, NOTE),
            ack_out: derive(&self.signing, &signing, ACK),
            ack_in: derive(&signing, &self.signing, ACK),
        })
    }
}

pub struct Link {
    note_out: ChaCha20Poly1305,
    note_in: ChaCha20Poly1305,
    ack_out: ChaCha20Poly1305,
    ack_in: ChaCha20Poly1305,
}

pub enum Incoming {
    Note {
        id: String,
        sent: u64,
        text: String,
        receipt: Vec<u8>,
    },
    Receipt {
        id: String,
        sent: u64,
    },
}

fn seal(key: &ChaCha20Poly1305, header: &[u8], body: &[u8]) -> Result<Vec<u8>> {
    let nonce: &[u8; 12] = header[4..16].try_into().expect("fixed header");
    let encrypted = key
        .encrypt(
            nonce.into(),
            Payload {
                msg: body,
                aad: header,
            },
        )
        .map_err(|_| invalid("Could not seal the radio note"))?;
    Ok([header, &encrypted].concat())
}

impl Link {
    pub fn note(&self, now: u64, text: &str) -> Result<(String, Vec<u8>)> {
        if text.trim().is_empty() || text.len() > MAX_TEXT {
            return Err(invalid("Enter a note of 1 to 140 UTF-8 bytes"));
        }
        let mut header = [0u8; HEADER];
        header[..3].copy_from_slice(MAGIC);
        header[3] = NOTE;
        getrandom::fill(&mut header[4..16]).map_err(std::io::Error::other)?;
        header[16..].copy_from_slice(&now.to_be_bytes());
        Ok((
            B64.encode(&header[4..16]),
            seal(&self.note_out, &header, text.as_bytes())?,
        ))
    }

    pub fn open(&self, wire: &[u8]) -> Option<Incoming> {
        if !(HEADER + TAG..=HEADER + TAG + MAX_TEXT).contains(&wire.len())
            || !wire.starts_with(MAGIC)
        {
            return None;
        }
        let (header, ciphertext) = wire.split_at(HEADER);
        let key = match header[3] {
            NOTE => &self.note_in,
            ACK => &self.ack_in,
            _ => return None,
        };
        let nonce: &[u8; 12] = header[4..16].try_into().ok()?;
        let body = key
            .decrypt(
                nonce.into(),
                Payload {
                    msg: ciphertext,
                    aad: header,
                },
            )
            .ok()?;
        let id = B64.encode(nonce);
        let sent = u64::from_be_bytes(header[16..].try_into().ok()?);
        match header[3] {
            ACK if body.is_empty() => Some(Incoming::Receipt { id, sent }),
            NOTE => {
                let text = String::from_utf8(body).ok()?;
                if text.trim().is_empty() {
                    return None;
                }
                let mut ack = header.to_vec();
                ack[3] = ACK;
                let receipt = seal(&self.ack_out, &ack, &[]).ok()?;
                Some(Incoming::Note {
                    id,
                    sent,
                    text,
                    receipt,
                })
            }
            _ => None,
        }
    }
}
