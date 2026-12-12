//! Meshtastic serial client API. The fields below follow meshtastic/mesh.proto
//! and portnums.proto. Unknown configuration and telemetry fields are ignored.
//! https://meshtastic.org/docs/development/device/client-api/
use super::{
    Result, invalid,
    mail::{Mail, Packet},
    now,
};
use prost::Message;
use std::{
    io::{Error, ErrorKind, Read, Write},
    time::{Duration, Instant},
};

const PRIVATE_APP: u32 = 256;
const MAX_FRAME: usize = 512;

#[derive(Clone, Message)]
struct Data {
    #[prost(uint32, tag = "1")]
    portnum: u32,
    #[prost(bytes = "vec", tag = "2")]
    payload: Vec<u8>,
}

#[derive(Clone, Message)]
struct MeshPacket {
    #[prost(fixed32, tag = "1")]
    from: u32,
    #[prost(fixed32, tag = "2")]
    to: u32,
    #[prost(uint32, tag = "3")]
    channel: u32,
    #[prost(message, optional, tag = "4")]
    decoded: Option<Data>,
    #[prost(fixed32, tag = "6")]
    id: u32,
    #[prost(uint32, tag = "9")]
    hop_limit: u32,
    #[prost(bool, tag = "14")]
    via_mqtt: bool,
}

#[derive(Clone, Message)]
struct MyInfo {
    #[prost(uint32, tag = "1")]
    node: u32,
}

#[derive(Clone, Message)]
struct FromRadio {
    #[prost(message, optional, tag = "2")]
    packet: Option<MeshPacket>,
    #[prost(message, optional, tag = "3")]
    my_info: Option<MyInfo>,
    #[prost(uint32, tag = "7")]
    config_complete_id: u32,
    #[prost(bool, tag = "8")]
    rebooted: bool,
}

#[derive(Clone, Message)]
struct ToRadio {
    #[prost(message, optional, tag = "1")]
    packet: Option<MeshPacket>,
    #[prost(uint32, tag = "3")]
    want_config_id: u32,
    #[prost(bool, tag = "4")]
    disconnect: bool,
    #[prost(message, optional, tag = "7")]
    heartbeat: Option<Heartbeat>,
}

#[derive(Clone, Message)]
struct Heartbeat {}

fn random_id() -> Result<u32> {
    let mut bytes = [0; 4];
    getrandom::fill(&mut bytes).map_err(Error::other)?;
    Ok(u32::from_be_bytes(bytes).max(1))
}

fn write(port: &mut impl Write, message: ToRadio) -> Result<()> {
    let bytes = message.encode_to_vec();
    if bytes.len() > MAX_FRAME {
        return Err(invalid("Meshtastic frame too large"));
    }
    let [high, low] = (bytes.len() as u16).to_be_bytes();
    port.write_all(&[0x94, 0xc3, high, low])?;
    port.write_all(&bytes)?;
    port.flush()
}

fn unicast(port: &mut impl Write, packet: Packet) -> Result<()> {
    write(
        port,
        ToRadio {
            packet: Some(MeshPacket {
                to: packet.node,
                id: random_id()?,
                hop_limit: 3,
                decoded: Some(Data {
                    portnum: PRIVATE_APP,
                    payload: packet.payload,
                }),
                ..Default::default()
            }),
            ..Default::default()
        },
    )
}

// Preserve incomplete headers and bodies over timeouts. Drop serial log text
// and oversized frames before the decoder can allocate from a wire length.
fn decode(input: &mut Vec<u8>) -> Option<FromRadio> {
    while input.len() >= 4 {
        let len = u16::from_be_bytes([input[2], input[3]]) as usize;
        if input[..2] != [0x94, 0xc3] || !(1..=MAX_FRAME).contains(&len) {
            input.remove(0);
            continue;
        }
        if input.len() < 4 + len {
            break;
        }
        let result = FromRadio::decode(&input[4..4 + len]);
        input.drain(..4 + len);
        if let Ok(frame) = result {
            return Some(frame);
        }
    }
    None
}

pub fn sync(mail: &Mail, device: &str, seconds: u64) -> Result<()> {
    let mut port = serialport::new(device, 115200)
        .dtr_on_open(false)
        .timeout(Duration::from_millis(100))
        .open()
        .map_err(Error::other)?;
    let id = random_id()?;
    write(
        &mut port,
        ToRadio {
            want_config_id: id,
            ..Default::default()
        },
    )?;
    let start = Instant::now();
    let mut heartbeat = start;
    let mut poll = start;
    let mut local = 0;
    let mut ready = false;
    let mut input = Vec::new();
    let mut bytes = [0; MAX_FRAME];
    while start.elapsed() < Duration::from_secs(seconds) {
        match port.read(&mut bytes) {
            Ok(0) => return Err(Error::new(ErrorKind::UnexpectedEof, "Radio disconnected")),
            Ok(n) => input.extend_from_slice(&bytes[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => (),
            Err(e) => return Err(e),
        }
        while let Some(frame) = decode(&mut input) {
            if frame.rebooted && ready {
                return Err(Error::other(
                    "Radio restarted during sync. Retry to resume.",
                ));
            }
            if let Some(info) = frame.my_info {
                local = info.node;
            }
            if frame.config_complete_id == id && local > 3 && local < u32::MAX - 1 {
                ready = true;
            }
            let Some(packet) = frame.packet else { continue };
            if !ready || packet.to != local || packet.channel != 0 || packet.via_mqtt {
                continue;
            }
            if let Some(data) = packet.decoded
                && data.portnum == PRIVATE_APP
                && let Some(receipt) = mail.receive(now()?, packet.from, data.payload)?
            {
                unicast(&mut port, receipt)?;
            }
        }
        if !ready && start.elapsed() > Duration::from_secs(20) {
            break;
        }
        if ready && Instant::now() >= poll {
            if let Some(packet) = mail.due(now()?)? {
                unicast(&mut port, packet)?;
            }
            poll = Instant::now() + Duration::from_secs(1);
        }
        if ready && heartbeat.elapsed() >= Duration::from_secs(60) {
            write(
                &mut port,
                ToRadio {
                    heartbeat: Some(Heartbeat {}),
                    ..Default::default()
                },
            )?;
            heartbeat = Instant::now();
        }
    }
    if !ready {
        return Err(Error::other(
            "No matching Meshtastic configuration received",
        ));
    }
    write(
        &mut port,
        ToRadio {
            disconnect: true,
            ..Default::default()
        },
    )
}

#[test]
fn decoder_resumes_after_logs_invalid_lengths_and_split_headers() {
    let mut input = b"serial log\n\x94\xc3\x03\x00\x94".to_vec();
    assert!(decode(&mut input).is_none());
    input.extend_from_slice(&[0xc3, 0, 2, 0x38]);
    assert!(decode(&mut input).is_none());
    input.push(7);
    assert_eq!(decode(&mut input).unwrap().config_complete_id, 7);
    assert!(input.is_empty());
}
