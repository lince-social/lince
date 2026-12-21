//! The Karma Castle's firmware setup (`lince_life::karma::firmware`, K117–K131): each step
//! of installing and connecting an ESP, run here for the component. Local hardware and project work
//! (`lince_ailuros`: serial ports, the firmware project, compiling and flashing) runs on the
//! runtime's blocking threads, one step per question, and ends at its next check when the
//! question is stopped; the Cell's part (enrolling the device, preparing its Signal, enabling its
//! access) is the engine's Signal endpoints. What a later step needs of an earlier one — the
//! probed chip, the inspected firmware, the compiled artifact — travels with the component's form, as
//! given here.

use std::path::PathBuf;
use std::sync::Arc;

use engine::actions::Action;
use engine::signal_endpoints::Request;
use lince_ailuros::configuration::{CameraPins, Configuration, Destination, Setup, Workflow};
use lince_ailuros::firmware::origin;
use lince_ailuros::project::revision::Bound;
use lince_ailuros::project::{self, Toolchain};
use lince_ailuros::serial::{Cancellation, Session};
use serde_json::{Value as J, json};
use store::signal_endpoints::Endpoint;

/// Stops the blocking work when the question's task goes (a Stop aborts it).
struct CancelOnDrop(Cancellation);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

/// Runs local work off the runtime's workers; it sees the cancellation at its next check.
async fn local<T: Send + 'static>(
    work: impl FnOnce(&Cancellation) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let cancel = Cancellation::default();
    let _guard = CancelOnDrop(cancel.clone());
    tokio::task::spawn_blocking(move || work(&cancel))
        .await
        .map_err(|e| e.to_string())?
}

fn text<'a>(v: &'a J, key: &str) -> &'a str {
    v.get(key).and_then(J::as_str).unwrap_or("")
}

/// What an earlier step found, when the form still has it.
fn kept(form: &J, key: &str) -> Option<J> {
    form.get(key).filter(|v| !v.is_null()).cloned()
}

fn identity(form: &J) -> Option<lince_ailuros::serial::Identity> {
    kept(form, "identity").and_then(|v| serde_json::from_value(v).ok())
}

/// The selected device as the component's form gives it: its revision and row data.
struct Device {
    uid: String,
    public_key: String,
    signal_uid: String,
    credential_epoch: i64,
    revision: i64,
}

fn device(form: &J) -> Option<Device> {
    let d = form.get("device").filter(|d| !d.is_null())?;
    let data = d.get("data")?;
    Some(Device {
        uid: text(data, "uid").to_string(),
        public_key: text(data, "public_key").to_string(),
        signal_uid: text(data, "signal_uid").to_string(),
        credential_epoch: data
            .get("credential_epoch")
            .and_then(J::as_i64)
            .unwrap_or(0),
        revision: d.get("revision").and_then(J::as_i64).unwrap_or(0),
    })
}

/// The selected device, when the connected firmware is the one it was enrolled for (K128).
fn selected(form: &J) -> Result<Device, String> {
    let device = device(form).ok_or("Enroll or select a device first")?;
    let identity = identity(form).ok_or("Inspect the connected firmware first")?;
    if identity.public_key != device.public_key {
        return Err("The connected firmware key differs from this enrolled device".into());
    }
    Ok(device)
}

/// One of the three device actions Karma keeps apart (Authoring 74): installing an image,
/// enrolling a unit and enabling its access. Each answers its own record: the action, what
/// authorized it and the evidence it left. No record names or implies another action.
fn action(action: &str, authorized: String, evidence: String) -> J {
    json!({
        "action": action,
        "authorized": authorized,
        "evidence": evidence,
        "at": chrono::Utc::now().to_rfc3339(),
    })
}

/// The device record of the folder at `root` for its project, when that folder was exported from
/// an Ailuros project ([`lince_ailuros::firmware::origin`]): `{"origin", "record"}` for Karma to
/// hand to the open project, which stages it only when its id and placement match. A folder with
/// no origin answers nothing; an unreadable origin answers why, and the record stays in Karma.
async fn project_record(
    root: PathBuf,
    make: impl FnOnce(&origin::Origin, Option<Bound>) -> origin::ProjectRecord + Send + 'static,
) -> Option<J> {
    if root.as_os_str().is_empty() {
        return None;
    }
    let answered = local(move |_| {
        let Some(found) = origin::read_folder(&root)? else {
            return Ok(None);
        };
        let record = make(&found, origin::board_revision(&root)?);
        let text = String::from_utf8(record.bytes()?).map_err(|e| e.to_string())?;
        Ok(Some(json!({ "origin": found, "record": text })))
    })
    .await;
    match answered {
        Ok(found) => found,
        Err(why) => Some(json!({ "refused": why })),
    }
}

/// Whether the form's workflow sends pictures (a JPEG stream) or a plain value (K129).
fn jpeg(values: &J) -> Result<bool, String> {
    match (text(values, "workflow"), text(values, "custom_output")) {
        ("camera", _) | ("custom", "jpeg") => Ok(true),
        ("scalar", _) | ("custom", "scalar") => Ok(false),
        _ => Err("Choose a supported workflow and output type before changing the Signal".into()),
    }
}

/// What the device is given over USB (K130), from the form.
fn configuration(form: &J, device: &Device, audience: &str) -> Result<Configuration, String> {
    let values = form.get("values").cloned().unwrap_or(J::Null);
    let number = |key: &str| {
        text(&values, key)
            .parse::<u32>()
            .map_err(|_| "Enter whole numbers for workflow settings".to_string())
    };
    let workflow = match text(&values, "workflow") {
        "camera" => {
            if form.get("confirmed_pins") != Some(&J::Bool(true)) {
                return Err("Review the actual board wiring, enter its pin map and choose Confirm camera wiring".into());
            }
            let pins: CameraPins = serde_json::from_str(text(&values, "pins"))
                .map_err(|_| "Enter a valid CameraPins JSON object")?;
            Workflow::Camera {
                pins,
                width: number("width")?,
                height: number("height")?,
                fps: number("fps")?,
                quality: number("quality")?,
            }
        }
        "scalar" => Workflow::Scalar {
            value: text(&values, "value").to_string(),
            interval_seconds: number("interval")?,
        },
        "custom" => Workflow::Custom {
            name: text(&values, "custom_name").to_string(),
            output: text(&values, "custom_output").to_string(),
            settings: serde_json::from_str(text(&values, "custom_settings"))
                .map_err(|_| "Enter a custom settings JSON object")?,
        },
        _ => {
            return Err(
                "Choose camera, scalar or custom; edit workflow source in the exported project"
                    .into(),
            );
        }
    };
    let configuration = Configuration {
        version: 1,
        ssid: text(&values, "ssid").to_string(),
        password: text(form, "password").to_string(),
        destination: Destination::Https {
            origin: text(&values, "server").to_string(),
            ca_pem: text(&values, "ca").to_string(),
        },
        time_server: text(&values, "time").to_string(),
        setup: Setup {
            audience: audience.to_string(),
            device: device.uid.clone(),
            signal: device.signal_uid.clone(),
            key_epoch: device.credential_epoch,
        },
        workflow,
    };
    configuration.validate()?;
    Ok(configuration)
}

/// The Cell's device access now: the server's identity, the devices and the Signals' streams.
async fn access(
    engine: &engine::Engine,
    request: Request,
) -> Result<(J, Vec<Endpoint>, Vec<store::signal_streams::Configuration>), String> {
    let data = engine
        .act(Action::SignalEndpoints { request }, None)
        .await
        .map_err(|e| e.to_string())?
        .data
        .ok_or("Cell response was incomplete; refresh access before continuing")?;
    let endpoints = serde_json::from_value(data.get("endpoints").cloned().unwrap_or(J::Null))
        .unwrap_or_default();
    let streams =
        serde_json::from_value(data.get("streams").cloned().unwrap_or(J::Null)).unwrap_or_default();
    Ok((data, endpoints, streams))
}

/// "Prepare selected Signal" (K129): the Signal becomes a JPEG stream, or a plain value.
async fn prepare(engine: &engine::Engine, form: &J, signal: &str) -> Result<&'static str, String> {
    let jpeg = jpeg(form.get("values").unwrap_or(&J::Null))?;
    let (_, _, streams) = access(engine, Request::Inspect).await?;
    let revision = streams
        .iter()
        .find(|s| s.signal_uid == signal)
        .map(|s| s.revision);
    let (data, _, _) = access(
        engine,
        Request::ConfigureStream {
            signal: signal.to_string(),
            value_type: jpeg.then(|| "jpeg".to_string()),
            source_url: String::new(),
            expected_revision: revision,
        },
    )
    .await?;
    let stream: Option<store::signal_streams::Configuration> =
        serde_json::from_value(data.get("stream").cloned().unwrap_or(J::Null))
            .map_err(|_| "Cell returned an invalid Signal configuration")?;
    let confirmed = data.as_object().is_some_and(|d| d.contains_key("stream"))
        && if jpeg {
            stream.as_ref().is_some_and(|s| {
                s.signal_uid == signal && s.value_type == "jpeg" && s.source_url.is_empty()
            })
        } else {
            stream.is_none()
        };
    if !confirmed {
        return Err("Cell did not confirm the selected workflow's Signal configuration; refresh before provisioning.".into());
    }
    Ok("Signal configuration confirmed. Enter Wi-Fi settings and provision the device.")
}

fn identity_status(identity: &lince_ailuros::serial::Identity) -> String {
    format!(
        "Firmware {} · flash {} bytes · PSRAM {} bytes · public key {} · USB setup {}",
        identity.firmware,
        identity.flash_bytes,
        identity.psram_bytes,
        identity.public_key,
        if identity.provisioning {
            "open"
        } else {
            "closed"
        }
    )
}

fn profile_pins(profile: &lince_ailuros::profile::BoardProfile) -> String {
    profile
        .camera
        .as_ref()
        .map(|camera| serde_json::to_string(&camera.pins).unwrap_or_default())
        .unwrap_or_default()
}

/// The firmware project that encloses the document at `source` (`file:<token>/<path>`): the
/// nearest folder holding `board.json`, from the document up to the granted folder and never
/// above it. The grant must be a folder's and writable, since a build writes `build/`, `target/`
/// and `vendor/` into the project; a link that leads out of the grant is refused.
fn project_of(
    grants: &engine::file_grants::FileGrants,
    source: &str,
    name: &str,
) -> Result<PathBuf, String> {
    use engine::file_grants::{GrantToken, Mode, Scope};
    use lince_files::runs::place;
    let shown = if name.is_empty() { "this document" } else { name };
    let token = place::root_of(source)
        .strip_prefix("file:")
        .and_then(GrantToken::parse)
        .ok_or_else(|| format!("{shown} is not inside a granted folder"))?;
    let grant = grants
        .grant(token)
        .ok_or_else(|| format!("The grant holding {shown} was withdrawn"))?;
    if grant.scope != Scope::Folder {
        return Err(format!(
            "{shown} was opened on its own; open the firmware project's folder to build it"
        ));
    }
    if grant.mode != Mode::ReadWrite {
        return Err(format!(
            "The folder holding {shown} was granted for reading only; a build writes into it"
        ));
    }
    let base = std::fs::canonicalize(&grant.path).map_err(|e| e.to_string())?;
    if base != grant.path {
        return Err("The granted folder moved since it was granted".into());
    }
    let rel = place::rel_of(source);
    if !rel.is_empty() && !place::valid_rel(rel) {
        return Err(format!("{shown} is not a path inside its folder"));
    }
    let at = std::fs::canonicalize(base.join(rel)).map_err(|e| e.to_string())?;
    if !at.starts_with(&base) {
        return Err(format!("{shown} leads out of its granted folder"));
    }
    let mut dir = if at.is_dir() {
        at.as_path()
    } else {
        at.parent().ok_or("The document has no folder")?
    };
    loop {
        let board = std::fs::symlink_metadata(dir.join("board.json"));
        if board.is_ok_and(|meta| meta.is_file()) {
            return Ok(dir.to_path_buf());
        }
        if dir == base {
            return Err(format!(
                "No firmware project (board.json) encloses {shown} inside its granted folder"
            ));
        }
        dir = dir.parent().ok_or("The document has no folder")?;
    }
}

/// The program a Tools selection names: its grant must be one file's, and still held.
fn granted_program(
    grants: &engine::file_grants::FileGrants,
    source: &str,
) -> Result<PathBuf, String> {
    let token = source
        .strip_prefix("file:")
        .and_then(engine::file_grants::GrantToken::parse)
        .ok_or("the selection is not a file grant; select the installation again")?;
    let grant = grants
        .grant(token)
        .ok_or("its grant was withdrawn; select the installation again")?;
    if grant.scope != engine::file_grants::Scope::File {
        return Err("its grant is a folder; select the program file itself".into());
    }
    Ok(grant.path)
}

/// Runs the C3 chain of `root` with `tools`, each step its own confined job started through this
/// program's own `bounded-tool` shim, and ends it when the question is stopped.
fn c3_chain(
    root: &std::path::Path,
    tools: &lince_worker::tool::profile::Profile,
    fetch: project::c3::chain::Fetch,
    cancellation: &Cancellation,
) -> Result<(project::Artifact, Vec<project::c3::chain::Ran>), String> {
    let shim = std::env::current_exe().map_err(|e| e.to_string())?;
    let cancel = lince_worker::Cancel::new().map_err(|e| e.to_string())?;
    let finished = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        // The question's stop reaches the running job: its cancellation is watched and passed on.
        let _watch = scope.spawn(|| {
            while !finished.load(std::sync::atomic::Ordering::Acquire) {
                if cancellation.check().is_err() {
                    cancel.cancel();
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });
        let built = crate::firmware_tools::chain(root, tools, &shim, &cancel, None, fetch);
        finished.store(true, std::sync::atomic::Ordering::Release);
        built
    })
}

/// One step of the firmware setup: what the form learns, or why the step was refused.
pub async fn step(engine: &engine::Engine, form: &J) -> Result<J, String> {
    let port = text(form, "port").to_string();
    // A component that holds a document (the IDE) names it by its grant, never by a path: the
    // project is resolved inside that grant. The setup form's own folder field keeps `project`.
    let project = match text(form, "source") {
        "" => PathBuf::from(text(form, "project")),
        source => {
            let (grants, source, name) = (
                engine.file_grants.clone(),
                source.to_owned(),
                text(form, "name").to_owned(),
            );
            local(move |_| project_of(&grants, &source, &name)).await?
        }
    };
    let values = form.get("values").cloned().unwrap_or(J::Null);
    match text(form, "op") {
        "boards" => Ok(
            json!({ "boards": lince_ailuros::profile::catalog().iter().map(|(id, _)| json!({ "id": id, "label": match lince_ailuros::profile::builtin(id) {
            Ok(profile) => format!("Create {} project", profile.name),
            Err(error) => error,
        } })).collect::<Vec<J>>() }),
        ),
        "modules" => {
            let _ = access(engine, Request::Inspect).await?;
            let found = cell::hardware::discover(engine, true, true).await?;
            Ok(json!({"status":format!("Read-only observations · {}",found.display())}))
        }
        "ports" => {
            let ports = local(|_| lince_ailuros::serial::ports()).await?;
            Ok(
                json!({ "ports": ports.iter().map(|p| p.path.clone()).collect::<Vec<_>>(), "status": format!("Found {} serial devices. Select the connected ESP; identical adapters may share a USB identifier.", ports.len()) }),
            )
        }
        "probe" => {
            let chip = local(move |cancel| project::probe(&port, Toolchain::Nix, cancel)).await?;
            Ok(
                json!({ "status": format!("Selected {} · MAC {} · flash {} bytes. Install writes firmware to this selected device.", chip.chip, chip.mac, chip.flash_bytes), "probe": chip }),
            )
        }
        "profile" => {
            let profile = local(move |_| project::board(&project)).await?;
            Ok(
                json!({ "pins": profile_pins(&profile), "status": format!("Board profile: {}. Confirm camera wiring only after checking the selected hardware. {}", profile.name, profile.reference) }),
            )
        }
        "binding" => {
            // Ailuros 14: the verified board revision beside board.json, and every conflict it
            // has with the target, the board profile and the pin map.
            if project.as_os_str().is_empty() {
                return Err("Create or select an existing firmware project".into());
            }
            let checked = local(move |_| project::revision::check(&project)).await?;
            let status = match checked {
                None => format!(
                    "No board revision yet: record the board in hand in {} (Ailuros 14, Board \
                     binding in the project's Inspector writes it).",
                    project::revision::REVISION
                ),
                Some((record, found)) if found.is_empty() => {
                    format!("Board revision: {}. No conflict.", record.line())
                }
                Some((record, found)) => format!(
                    "Board revision: {}. Conflicts before compiling: {}",
                    record.line(),
                    found.join(" ")
                ),
            };
            Ok(json!({ "status": status }))
        }
        "inspect" => {
            let identity = local(move |cancel| Session::open(&port)?.identity(cancel)).await?;
            Ok(json!({ "status": identity_status(&identity), "identity": identity }))
        }
        "usb-setup" => {
            let known =
                identity(form).ok_or("Inspect installed firmware before opening USB setup")?;
            let identity =
                local(move |cancel| Session::open(&port)?.begin_setup(&known.public_key, cancel))
                    .await?;
            Ok(json!({ "status": identity_status(&identity), "identity": identity }))
        }
        "export" => {
            if text(form, "project").trim().is_empty() {
                return Err("Choose an empty project folder".into());
            }
            let board = text(form, "board").to_string();
            // The ESP-IDF C project is the S3's; the C3 is the RISC-V Rust project of Ailuros 14,
            // whose sources, locked Cargo inputs and pin bindings come from its own provider.
            // `export_for_board` refuses a C3 id, so the selection is routed by chip here.
            let profile = local(move |_| {
                match lince_ailuros::profile::builtin(&board)?.chip()? {
                    lince_ailuros::profile::Chip::Esp32C3 => {
                        project::c3::export(&project, &board)?;
                    }
                    lince_ailuros::profile::Chip::Esp32S3 => {
                        project::export_for_board(&project, &board)?;
                    }
                }
                project::board(&project)
            })
            .await?;
            Ok(
                json!({ "pins": profile_pins(&profile), "workflow": if profile.camera.is_some() { "camera" } else { "scalar" }, "status": format!("Editable {} project created. Review board.json and firmware source, then compile.", profile.name) }),
            )
        }
        op @ ("compile" | "fetch-c3") => {
            // The C3 is the Rust project of Ailuros 14: its Cargo and image steps run as explicit
            // isolated jobs with the tools admitted in Tools, never through the S3's ESP-IDF
            // worker, which refuses it by name.
            let root = project.clone();
            let chip = local(move |_| project::board(&root)?.chip()).await?;
            if chip == lince_ailuros::profile::Chip::Esp32C3 {
                let tools = crate::firmware_tools::profile(|source| {
                    granted_program(&engine.file_grants, source)
                })?;
                let fetch = if op == "fetch-c3" {
                    project::c3::chain::Fetch::Missing
                } else {
                    project::c3::chain::Fetch::Never
                };
                let (artifact, ran) =
                    local(move |cancel| c3_chain(&project, &tools, fetch, cancel)).await?;
                return Ok(json!({
                    "status": format!(
                        "Firmware built by {} isolated job(s): {}. Artifact {}. Check the selected \
                         serial device before Install.",
                        ran.iter().filter(|r| r.skipped.is_none()).count(),
                        ran.iter()
                            .map(|r| match (&r.skipped, &r.version) {
                                (Some(why), _) => format!("{} skipped ({why})", r.capability),
                                (None, Some(version)) => format!("{} {version}", r.capability),
                                (None, None) => r.capability.clone(),
                            })
                            .collect::<Vec<_>>()
                            .join(" · "),
                        artifact.fingerprint().unwrap_or_default()
                    ),
                    "artifact": artifact
                }));
            }
            if op == "fetch-c3" {
                return Err("Fetch and build C3 requires an ESP32-C3 project.".into());
            }
            let artifact =
                local(move |cancel| project::compile(&project, Toolchain::Nix, cancel)).await?;
            Ok(
                json!({ "status": format!("Firmware compiled. Artifact {}. Check the selected serial device before Install.", artifact.fingerprint().unwrap_or_default()), "artifact": artifact }),
            )
        }
        "flash" => {
            let artifact: project::Artifact = kept(form, "artifact")
                .and_then(|v| serde_json::from_value(v).ok())
                .ok_or("Compile the selected project first")?;
            if artifact.mode != project::FirmwareMode::Workflow {
                return Err("Choose compiled workflow firmware for camera setup; device tests and transport qualification have separate installation commands".into());
            }
            let fingerprint = artifact.fingerprint()?;
            let probe: project::ChipProbe = kept(form, "probe")
                .and_then(|v| serde_json::from_value(v).ok())
                .ok_or(
                    "Probe the selected ESP and check its hardware identity before installation",
                )?;
            let (mac, image, port_shown) = (probe.mac.clone(), fingerprint.clone(), port.clone());
            let (root, chip) = (project.clone(), probe.chip.clone());
            let installed = local(move |cancel| {
                project::flash_verified(
                    &project,
                    &artifact,
                    &fingerprint,
                    &port,
                    &probe.mac,
                    Toolchain::Nix,
                    cancel,
                )
            })
            .await?;
            // Success is recorded only from the verified installation: every image read back
            // unchanged from the same device, and the application seen starting.
            let evidence = format!(
                "image {image} written to ESP {mac} ({chip}), read back unchanged at {}, {}",
                installed
                    .images
                    .iter()
                    .map(|(offset, _)| format!("{offset:#x}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                installed.started.as_deref().map_or_else(
                    || "its start not observable".to_owned(),
                    |line| format!("seen starting: {line}")
                )
            );
            let recorded = action(
                "install",
                format!("the probed ESP {mac} on {port_shown} and the compiled image {image}"),
                evidence,
            );
            let said = recorded.clone();
            let record = project_record(root, move |found, board| {
                origin::installation(
                    found,
                    &installed,
                    board,
                    origin::Said {
                        authorized: text(&said, "authorized"),
                        evidence: text(&said, "evidence"),
                        at: text(&said, "at"),
                    },
                )
            })
            .await;
            Ok(json!({
                "identity": null,
                "status": "Firmware write verified: read back unchanged and seen starting. The \
                           unit is not enrolled: inspect the running firmware, then enroll its \
                           key.",
                "action": recorded,
                "project_record": record,
            }))
        }
        "enroll" => {
            let identity = identity(form).ok_or("Inspect installed Lince firmware first")?;
            let request = Request::Save {
                endpoint: None,
                expected_revision: None,
                name: text(&values, "name").to_string(),
                public_key: identity.public_key,
                signal_slug: text(&values, "slug").to_string(),
                enabled: false,
                cooldown_seconds: text(&values, "interval")
                    .parse()
                    .map_err(|_| "Enter a numeric reading interval")?,
                minimum: "-1000000".into(),
                maximum: "1000000".into(),
                expires_at: (chrono::Utc::now() + chrono::Duration::days(90)).to_rfc3339(),
            };
            let (data, endpoints, _) = access(engine, request).await?;
            let saved = endpoints
                .iter()
                .find(|e| Some(e.uid.as_str()) == data.get("saved").and_then(J::as_str))
                .ok_or("Cell did not confirm enrollment")?;
            let row = super::karma::device_row(saved, chrono::Utc::now().timestamp());
            let enrolled = action(
                "enroll",
                "this Cell's own Karma access, asked from this program".to_owned(),
                format!(
                    "key {} saved as device {} at revision {}, its access {}",
                    saved.public_key,
                    saved.uid,
                    saved.revision,
                    if saved.enabled { "enabled" } else { "disabled" }
                ),
            );
            let selected = json!({ "id": super::karma::id_text(&saved.uid), "revision": saved.revision, "data": row["life_data"] });
            let (said, uid, revision, key) = (
                enrolled.clone(),
                saved.uid.clone(),
                saved.revision,
                saved.public_key.clone(),
            );
            let record = project_record(project.clone(), move |found, board| {
                origin::enrollment(
                    found,
                    board,
                    &uid,
                    revision,
                    &key,
                    origin::Said {
                        authorized: text(&said, "authorized"),
                        evidence: text(&said, "evidence"),
                        at: text(&said, "at"),
                    },
                )
            })
            .await;
            let status = match prepare(engine, form, &saved.signal_uid).await {
                Ok(status) => status.to_owned(),
                Err(why) => why,
            };
            Ok(json!({
                "selected": selected,
                "status": status,
                "action": enrolled,
                "project_record": record,
            }))
        }
        "prepare" => {
            let device = selected(form)?;
            Ok(json!({ "status": prepare(engine, form, &device.signal_uid).await? }))
        }
        "provision" => {
            let device = selected(form)?;
            let (data, _, streams) = access(engine, Request::Inspect).await?;
            let configuration = configuration(form, &device, text(&data, "audience"))?;
            if jpeg(&values)?
                && !streams.iter().any(|s| {
                    s.signal_uid == device.signal_uid
                        && s.value_type == "jpeg"
                        && s.source_url.is_empty()
                })
            {
                return Err("Prepare the selected video Signal before provisioning".into());
            }
            let (password, key) = (configuration.password.clone(), device.public_key.clone());
            local(move |cancel| Session::open(&port)?.configure(&configuration, &key, cancel))
                .await?;
            // Provisioning writes the unit's own configuration and nothing else: its access stays
            // as Karma has it until `Enable access`, a separate action (Authoring 74).
            Ok(json!({
                "password_written": password,
                "status": "Configuration stored on the ESP. Its access is unchanged; choose Enable \
                           access once you have reviewed it.",
            }))
        }
        "enable" => {
            // Enabling is Karma's own action, authorized by this Cell's access to the selected
            // device at the revision the builder reviewed; neither installing nor enrolling did it.
            let device = selected(form)?;
            let (_, endpoints, _) = access(engine, Request::Inspect).await?;
            if !endpoints
                .iter()
                .any(|e| e.uid == device.uid && e.revision == device.revision)
            {
                return Err("Access changed since this device was selected. Select it again and \
                            review its access before enabling it"
                    .into());
            }
            let (_, endpoints, _) = access(
                engine,
                Request::SetEnabled {
                    endpoint: device.uid.clone(),
                    expected_revision: device.revision,
                    enabled: true,
                },
            )
            .await?;
            let confirmed = endpoints.iter().find(|e| {
                e.uid == device.uid && e.enabled && e.public_key == device.public_key
            });
            let Some(now) = confirmed else {
                return Err("Cell did not confirm enabled device access; refresh and review access \
                            before continuing"
                    .into());
            };
            Ok(json!({
                "status": "Device access enabled and confirmed. Open Video Castle; the ESP can now \
                           use wall USB power.",
                "action": action(
                    "enable",
                    format!(
                        "this Cell's own Karma access to device {} at revision {}",
                        device.uid, device.revision
                    ),
                    format!(
                        "device {} with key {} enabled at revision {}",
                        now.uid, now.public_key, now.revision
                    ),
                ),
            }))
        }
        "status" => {
            let device = selected(form)?;
            let state =
                local(move |cancel| Session::open(&port)?.status(&device.public_key, cancel))
                    .await?;
            Ok(
                json!({ "status": format!("Wi-Fi {} · {}", if state.wifi_connected { "connected" } else { "disconnected" }, state.phase) }),
            )
        }
        "confirm-pins" => {
            let pins: CameraPins = serde_json::from_str(text(&values, "pins"))
                .map_err(|_| "Enter the verified camera pin map in workflow settings first")?;
            pins.validate()?;
            Ok(
                json!({ "confirmed_pins": true, "status": "Camera pin mapping confirmed for this setup. Changing it requires confirmation again." }),
            )
        }
        // Ailuros 14, existing projects: the old project is read and reviewed, never written;
        // the reviewed port goes into the empty folder chosen after.
        "port-review" => local(move |_| port_review(project)).await,
        "port" => {
            let form = form.clone();
            local(move |_| port_write(&form, project)).await
        }
        _ => Err("This firmware step is not one the Program knows".into()),
    }
}

/// `Review Rust port`: the reviewed Rust port of the old project at `root`, which is read and
/// never written. The answer gives the form the review and the old folder it was taken from.
fn port_review(root: PathBuf) -> Result<J, String> {
    if root.as_os_str().is_empty() {
        return Err("Choose the old firmware project's folder first".into());
    }
    let reviewed = project::port::review(&project::port::open(&root)?);
    let status = format!(
        "{}\nChoose an empty folder outside the old project, then press Write reviewed Rust port.",
        reviewed.lines().join("\n")
    );
    Ok(json!({
        "status": status,
        "port": { "old": root.to_string_lossy(), "review": reviewed },
    }))
}

/// `Write reviewed Rust port`: the port the form's review describes, into `destination`. The old
/// project is read again, and nothing is written when its review changed.
fn port_write(form: &J, destination: PathBuf) -> Result<J, String> {
    let port = kept(form, "port").ok_or("Review the Rust port of an old project first")?;
    let reviewed: project::port::Review = port
        .get("review")
        .cloned()
        .ok_or("The review of the port is missing; review it again")
        .and_then(|v| {
            serde_json::from_value(v).map_err(|_| "The review of the port does not read")
        })?;
    let old = PathBuf::from(text(&port, "old"));
    if destination.as_os_str().is_empty() {
        return Err("Choose an empty folder for the Rust port".into());
    }
    let written = project::port::write(&old, &reviewed, &destination)?;
    Ok(json!({
        "status": format!(
            "Wrote the reviewed Rust port: {} files, with {} naming every gap. The old project \
             is unchanged, and its board, boot and calibration data stay with its device. Check \
             board binding, then compile.",
            written.len(),
            project::port::FILE
        ),
        "port": J::Null,
    }))
}

/// The answer to the firmware question; `None`: another question.
pub async fn answer(engine: &engine::Engine, what: &str, form: &J) -> Option<Result<J, Arc<str>>> {
    if what != lince_life::karma::firmware::FIRMWARE {
        return None;
    }
    Some(step(engine, form).await.map_err(Arc::from))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The IDE names a document by its grant: the project is the nearest `board.json` folder above
    /// it inside that grant, and a single-file or read-only grant is refused before any build.
    #[test]
    fn a_document_grant_resolves_its_enclosing_firmware_project() {
        use engine::file_grants::{FileGrants, Mode, Origin, Scope};
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("firmware/head");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("board.json"), b"{}").unwrap();
        std::fs::write(root.join("src/main.rs"), b"fn main() {}").unwrap();
        let grants = FileGrants::default();
        let writable = grants
            .mint(folder.path(), Mode::ReadWrite, Scope::Folder, Origin::Picked, false)
            .unwrap();
        let found = project_of(&grants, &writable.source("firmware/head/src/main.rs"), "main.rs")
            .unwrap();
        assert_eq!(found, root.canonicalize().unwrap());
        assert!(
            project_of(&grants, &writable.source(""), "")
                .unwrap_err()
                .contains("No firmware project")
        );
        let read_only = grants
            .mint(folder.path(), Mode::Read, Scope::Folder, Origin::Picked, false)
            .unwrap();
        assert!(
            project_of(&grants, &read_only.source("firmware/head/src/main.rs"), "main.rs")
                .unwrap_err()
                .contains("reading only")
        );
        let one_file = grants
            .mint(&root.join("src/main.rs"), Mode::ReadWrite, Scope::File, Origin::Picked, false)
            .unwrap();
        assert!(
            project_of(&grants, &one_file.source(""), "main.rs")
                .unwrap_err()
                .contains("opened on its own")
        );
    }

    /// Ailuros 14, existing projects, on Karma's route: `Review Rust port` on the old project's
    /// folder, then `Write reviewed Rust port` with the project field on an empty folder and the
    /// review the form kept. The old project's sources never move.
    #[test]
    fn an_old_project_is_reviewed_and_its_port_written_from_the_review_the_form_kept() {
        let scratch = tempfile::tempdir().unwrap();
        let old = scratch.path().join("old");
        project::export_for_board(&old, "goouuu-esp32s3-cam-v1.5").unwrap();
        let before = project::source_sha384(&old).unwrap();
        assert!(port_review(PathBuf::new()).is_err());

        let answer = port_review(old.clone()).unwrap();
        let status = answer["status"].as_str().unwrap();
        for part in [
            "Ported to src/signing.rs",
            "Driver gaps",
            "components/lince_camera/camera.c",
            "Test gaps",
            "components/lince_core/test/outbox_test.c",
            "Kept with the original device",
            "NVS at 0x9000",
            "Write reviewed Rust port",
        ] {
            assert!(status.contains(part), "{part}: {status}");
        }
        assert_eq!(project::source_sha384(&old).unwrap(), before);

        let other = scratch.path().join("other");
        let unreviewed = port_write(&json!({ "op": "port" }), other.clone()).unwrap_err();
        assert!(unreviewed.contains("Review the Rust port"), "{unreviewed}");
        assert!(!other.exists());

        let rust = scratch.path().join("rust");
        let form = json!({ "op": "port", "project": rust, "port": answer["port"].clone() });
        let written = port_write(&form, rust.clone()).unwrap();
        assert!(written["port"].is_null(), "the form forgets the review once it is written");
        let kept = project::port::Review::read(
            &std::fs::read(rust.join(project::port::FILE)).unwrap(),
        )
        .unwrap();
        assert_eq!(serde_json::to_value(&kept).unwrap(), answer["port"]["review"]);
        assert_eq!(project::board(&rust).unwrap().chip, "esp32c3");
        assert_eq!(project::source_sha384(&old).unwrap(), before);
        // The same review cannot write over the port it already wrote.
        assert!(port_write(&form, rust.clone()).is_err());
    }

    #[test]
    fn a_step_needs_what_the_steps_before_it_found() {
        let device = json!({ "revision": 3, "data": { "uid": "r_0123456789ABCDEFGHJKMNPQRS", "public_key": "02ab", "signal_uid": "r_S", "credential_epoch": 1 } });
        assert_eq!(
            selected(&json!({})).err().as_deref(),
            Some("Enroll or select a device first")
        );
        assert_eq!(
            selected(&json!({ "device": device })).err().as_deref(),
            Some("Inspect the connected firmware first")
        );
        let identity = |key: &str| json!({ "protocol": 1, "chip": "esp32s3", "public_key": key, "firmware": "f", "provisioning": true, "flash_bytes": 1, "psram_bytes": 1 });
        assert_eq!(
            selected(&json!({ "device": device, "identity": identity("03cd") }))
                .err()
                .as_deref(),
            Some("The connected firmware key differs from this enrolled device")
        );
        let ok = selected(&json!({ "device": device, "identity": identity("02ab") }))
            .expect("the selected device");
        assert_eq!((ok.revision, ok.signal_uid.as_str()), (3, "r_S"));
        assert_eq!(jpeg(&json!({ "workflow": "camera" })), Ok(true));
        assert_eq!(
            jpeg(&json!({ "workflow": "custom", "custom_output": "scalar" })),
            Ok(false)
        );
        assert!(jpeg(&json!({ "workflow": "wish" })).is_err());
        let form = json!({ "confirmed_pins": false, "values": { "workflow": "camera" } });
        assert_eq!(
            configuration(&form, &ok, "aud").err().as_deref(),
            Some(
                "Review the actual board wiring, enter its pin map and choose Confirm camera wiring"
            )
        );
        let form =
            json!({ "values": { "workflow": "scalar", "value": "12.5", "interval": "soon" } });
        assert_eq!(
            configuration(&form, &ok, "aud").err().as_deref(),
            Some("Enter whole numbers for workflow settings")
        );
    }
}
