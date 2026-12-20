//! Length-prefixed v1 packets, over a user-opened loopback listener. Each
//! endpoint is tied to one camera session and one calibration revision.
use super::*;
use base64::{Engine, prelude::BASE64_STANDARD};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
#[derive(Serialize)]
#[serde(tag = "outcome", rename_all = "kebab-case")]
pub(super) enum Outcome {
    Placement {
        receipt: String,
    },
    TaskTransitionRequested {
        record: String,
        column: usize,
        receipt: String,
    },
}

pub(super) struct Endpoint {
    task: JoinHandle<()>,
    descriptor: String,
}
impl Drop for Endpoint {
    fn drop(&mut self) {
        self.task.abort();
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Packet {
    version: u16,
    token: String,
    sequence: u64,
    command: Command,
}
#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "kebab-case", deny_unknown_fields)]
enum Command {
    Clock,
    Observe {
        evidence: model::Evidence,
    },
    Interact {
        interaction: model::Interaction,
    },
    Frame {
        evidence: model::Evidence,
        jpeg: String,
    },
}
pub(super) enum Message {
    Clock,
    Observation(model::Evidence, Option<nucleus::message::MessagePart>),
    Interaction(model::Interaction),
}
pub(super) struct Input {
    device: String,
    session: String,
    surface: String,
    revision: u64,
    msg: Message,
}

pub(super) fn pointer(interaction: model::Interaction) -> Input {
    let e = &interaction.evidence;
    Input {
        device: e.device.clone(), session: e.session.clone(),
        surface: e.surface.clone(), revision: e.calibration_revision,
        msg: Message::Interaction(interaction),
    }
}

impl Command {
    fn prepare(
        self,
        device: &str,
        session: &str,
        surface: &str,
        revision: u64,
    ) -> Result<Input, String> {
        let evidence = match &self {
            Self::Clock => None,
            Self::Observe { evidence } | Self::Frame { evidence, .. } => Some(evidence),
            Self::Interact { interaction } => Some(&interaction.evidence),
        };
        if evidence.is_some_and(|e| {
            e.device != device
                || e.session != session
                || e.surface != surface
                || e.calibration_revision != revision
        }) {
            return Err("The input belongs to a different camera or calibration.".into());
        }
        let msg = match self {
            Self::Clock => Message::Clock,
            Self::Observe { evidence } => Message::Observation(evidence, None),
            Self::Interact { interaction } => {
                if interaction.pointer == pointing::HAND { return Err("This pointer belongs to the local hand camera.".into()); }
                Message::Interaction(interaction)
            }
            Self::Frame { evidence, jpeg } => {
                let bytes = BASE64_STANDARD.decode(jpeg).map_err(|e| e.to_string())?;
                if bytes.len() > 524288 {
                    return Err("Adapter JPEG exceeds 512 KiB.".into());
                }
                let (w, h) = image::ImageReader::with_format(
                    std::io::Cursor::new(&bytes),
                    image::ImageFormat::Jpeg,
                )
                .into_dimensions()
                .map_err(|e| e.to_string())?;
                media::dimensions([w, h])?;
                let frame = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg)
                    .map_err(|e| e.to_string())?
                    .into_rgb8();
                Message::Observation(evidence, Some(media::prepare([w, h], frame.as_raw())?))
            }
        };
        Ok(Input {
            device: device.into(),
            session: session.into(),
            surface: surface.into(),
            revision,
            msg,
        })
    }
}
pub(super) fn start(
    host: &Host,
    s: &mut Session,
    surface: &str,
    sender: Mail,
) -> Result<String, String> {
    let selected = s.model.surface(surface, s.ws)?.clone();
    let device = selected
        .camera
        .ok_or("Assign a camera to the calibrated surface.")?;
    if let Some(endpoint) = s.endpoints.get(&device) {
        return Ok(endpoint.descriptor.clone());
    }
    if s.endpoints.len() >= 2 {
        return Err("At most two hardware adapters may be active.".into());
    }
    let sock = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .map_err(|e| e.to_string())?;
    let address = sock.local_addr().map_err(|e| e.to_string())?.to_string();
    sock.set_nonblocking(true).map_err(|e| e.to_string())?;
    let listener = tokio::net::TcpListener::from_std(sock).map_err(|e| e.to_string())?;
    let session = nucleus::new_uid("adapter");
    let token = format!("{}{}", nucleus::new_uid("key"), nucleus::new_uid("key"));
    let now = at(host);
    let revision = selected.calibration_revision;
    let descriptor=serde_json::json!({"version":1,"address":address,"token":token,"device":device,"session":session,"now_ms":now,"surface":surface,"calibration_revision":revision}).to_string();
    let mut model = s.model.clone();
    model.connect(&device, &session)?;
    model.capture(&device, true)?;
    s.model = model;
    let d = device.clone();
    let surface = surface.to_owned();
    let owner = s.owner;
    let task=Handle::current().spawn(async move{
        let mut sequence=0;
        while let Ok((mut socket,peer))=listener.accept().await{
            if !peer.ip().is_loopback(){continue;}
            loop{
                let packet=tokio::time::timeout(Duration::from_secs(10),async {
                    let len=socket.read_u32().await.ok()? as usize;if !(1..=1048576).contains(&len){return None;}
                    let mut body=vec![0;len];socket.read_exact(&mut body).await.ok()?;serde_json::from_slice::<Packet>(&body).ok()
                }).await;
                let Ok(Some(p))=packet else{break};
                if p.version!=1 || p.sequence<=sequence || p.token.len()!=token.len() || token.bytes().zip(p.token.bytes()).fold(0u8,|d,(a,b)|d|(a^b))!=0{break;}
                sequence=p.sequence;
                tokio::time::sleep(Duration::from_millis(if matches!(p.command,Command::Frame{..}){100}else{16})).await;
                let (d,su,se)=(d.clone(),surface.clone(),session.clone());
                let prepared=tokio::task::spawn_blocking(move||p.command.prepare(&d,&se,&su,revision)).await;
                let result=match prepared{
                    Ok(Ok(input))=>{let(tx,rx)=tokio::sync::oneshot::channel();let job=Request{owner,op:Op::Input(input),reply:Box::new(move|r|{let _=tx.send(r);})};
                        if sender.try_send(topology::Job::Physical(job)).is_err(){break;}
                        match tokio::time::timeout(Duration::from_secs(5),rx).await{Ok(Ok(r))=>r,_=>break}
                    }
                    Ok(Err(e))=>Err(e),Err(_)=>break,
                };
                let out=match result{Ok(r)=>serde_json::json!({"sequence":sequence,"now_ms":r.now_ms,"error":null,"outcome":r.receipt}),
                    Err(error)=>serde_json::json!({"sequence":sequence,"now_ms":0,"error":error,"outcome":null})};
                let Ok(body)=serde_json::to_vec(&out)else{break};
                if socket.write_u32(body.len() as u32).await.is_err() || socket.write_all(&body).await.is_err(){break;}
            }
        }
    });
    s.endpoints.insert(
        device,
        Endpoint {
            task,
            descriptor: descriptor.clone(),
        },
    );
    Ok(descriptor)
}

pub(super) fn apply(
    host: &mut Host,
    s: &mut Session,
    input: Input,
    scene: &Scene,
    snap: &api::Snapshot,
) -> Result<Option<Outcome>, String> {
    let now = at(host);
    let surface = s.model.surface(&input.surface, s.ws)?;
    if surface.camera.as_deref() != Some(&input.device)
        || surface.calibration_revision != input.revision
        || !s
            .model
            .connections
            .get(&input.device)
            .is_some_and(|c| c.capture_enabled && c.session == input.session)
    {
        return Err("The originating adapter session ended.".into());
    }
    match input.msg {
        Message::Clock => (),
        Message::Observation(e, media) => {
            if media.is_some() {
                media::store(s, e, media, now)?;
            } else {
                s.model.observe(s.ws, e, now)?;
            }
        }
        Message::Interaction(i) => {
            if s.pattern.as_deref() == Some(input.surface.as_str())
                || s.outputs.get(&input.surface).is_some_and(|o| o.pattern)
            {
                return Err("End surface calibration before interacting with a placement.".into());
            }
            if s.pattern.is_some() {
                return Err("Finish calibration before selecting a placement.".into());
            }
            let id = i.pointer.clone();
            let phase = i.phase;
            let surf = i.evidence.surface.clone();
            let point = s.model.interact(s.ws, i, now)?;
            if phase == model::Phase::Cancel {
                s.drags.remove(&id);
                return Ok(None);
            }
            if phase == model::Phase::Begin {
                let local = s.model.pointers.get(&id).ok_or("Selection expired.")?.local;
                for binding in s.bindings.iter().rev().filter(|b| b.surface == surf) {
                    let Some(p) = snap
                        .placements
                        .iter()
                        .find(|p| p.id == binding.placement && p.workspace == s.ws)
                    else {
                        continue;
                    };
                    let (pose, frame, room) = surface_pose(p, snap);
                    let [x, y, w, h] = binding.rect(&pose);
                    if binding.room == room
                        && local[0] >= x
                        && local[0] <= x + w
                        && local[1] >= y
                        && local[1] <= y + h
                        && board::corners(
                            &s.model.surface(&surf, s.ws)?.projector_quad,
                            [x, y, w, h],
                        )
                        .is_some()
                    {
                        let task = s
                            .boards
                            .get(&(surf.clone(), p.id.clone()))
                            .and_then(|board| {
                                board.pick([x, y, w, h], local).map(|(column, card)| {
                                    board::Selection::begin(&host.cell, board, column, card)
                                })
                            })
                            .transpose();
                        let task = match task {
                            Ok(task) => task,
                            Err(why) => {
                                s.model.pointers.remove(&id);
                                return Err(why);
                            }
                        };
                        let revision = revision(host, s.ws)?;
                        s.drags.insert(
                            id,
                            Drag {
                                id: p.id.clone(),
                                room,
                                position: [pose.position[0], pose.position[2]],
                                local,
                                span: binding.canvas_span,
                                revision,
                                frame,
                                task,
                            },
                        );
                        return Ok(None);
                    }
                }
                s.model.pointers.remove(&id);
                return Err("Select an assigned placement.".into());
            }
            if let Some(point) = point {
                let drag = s.drags.remove(&id).ok_or("Begin a new selection.")?;
                let p = snap
                    .placements
                    .iter()
                    .find(|p| p.id == drag.id && p.workspace == s.ws)
                    .ok_or("Placement moved out of this workspace.")?;
                let (mut pose, frame, room) = surface_pose(p, snap);
                if room != drag.room || frame != drag.frame {
                    return Err("Room frame changed during the gesture.".into());
                }
                let guard = if id == pointing::HAND {
                    let authority = s.hand.as_ref().ok_or("The hand grant ended.")?.authority();
                    let station = s.registration.as_ref().ok_or("Registration ended.")?.station.clone();
                    Some((authority, station))
                } else {
                    None
                };
                let allowed = move || guard.is_none_or(|(auth, station)| auth.current() && station.live());
                if let Some(task) = drag.task {
                    if revision(host, s.ws)? != drag.revision {
                        return Err("The canvas changed during the gesture.".into());
                    }
                    let quad = s.model.surface(&surf, s.ws)?.projector_quad;
                    let destination = s
                        .bindings
                        .iter()
                        .rev()
                        .filter(|b| b.surface == surf)
                        .find_map(|b| {
                            let p = snap
                                .placements
                                .iter()
                                .find(|p| p.workspace == s.ws && p.id == b.placement)?;
                            let (pose, _, room) = surface_pose(p, snap);
                            let rect = b.rect(&pose);
                            let [x, y, w, h] = rect;
                            (room == b.room
                                && point.local[0] >= x
                                && point.local[0] <= x + w
                                && point.local[1] >= y
                                && point.local[1] <= y + h
                                && board::corners(&quad, rect).is_some())
                            .then_some((b.placement.clone(), rect))
                        });
                    let (board_id, rect) = destination
                        .filter(|(id, _)| id == &drag.id)
                        .ok_or("Release over a column of the same projected board.")?;
                    board::refresh(&host.adder, s, scene, snap);
                    let board = s
                        .boards
                        .get(&(surf, board_id))
                        .ok_or("The board is no longer projected.")?;
                    let column = board
                        .column(rect, point.local)
                        .ok_or("Release over a column of this board.")?;
                    if s.released() {
                        return Err("The installation was closed.".into());
                    }
                    return task.apply(&host.cell, board, column, allowed).map(Some);
                }
                pose.position[0] =
                    drag.position[0] + (point.local[0] - drag.local[0]) * drag.span[0];
                pose.position[2] =
                    drag.position[1] + (point.local[1] - drag.local[1]) * drag.span[1];
                if let Some(frame) = &frame {
                    pose = api::room::compose(frame, &pose);
                }
                let request_id = nucleus::new_uid("request");
                let mutation = if let Some(member) = &p.metadata.room_member {
                    let parent = snap
                        .placements
                        .iter()
                        .find(|p| p.id == member.parent.as_deref().unwrap_or(&member.room))
                        .ok_or("The room parent disappeared.")?;
                    let frame = api::Pose {
                        position: [
                            parent.geometry.position[0],
                            parent.metadata.spatial.elevation,
                            parent.geometry.position[1],
                        ],
                        rotation: parent.metadata.spatial.rotation,
                    };
                    let mut metadata = p.metadata.clone();
                    if let Some(m) = &mut metadata.room_member {
                        m.local = api::room::relative(&frame, &pose);
                    }
                    api::Mutation::SetMetadata {
                        placement: drag.id,
                        metadata,
                    }
                } else {
                    api::Mutation::Move {
                        placement: drag.id,
                        workspace: s.ws,
                        position: [pose.position[0], pose.position[2]],
                    }
                };
                host.apply_request(
                    api::Request::Mutate {
                        request_id: request_id.clone(),
                        expected_revision: drag.revision,
                        mutation,
                    },
                    Box::new(allowed),
                )?;
                if s.receipts.len() == 64 {
                    s.receipts.remove(0);
                }
                s.receipts.push(request_id.clone());
                return Ok(Some(Outcome::Placement {
                    receipt: request_id,
                }));
            }
        }
    }
    Ok(None)
}
