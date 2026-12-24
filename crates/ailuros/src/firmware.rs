pub mod origin;
pub mod record;
pub mod stepping;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha384};

use crate::Result;
use crate::profile::{self, Chip};
use crate::project::c3::{self, Pin, PinBindings, PinRole, TargetDescriptor};

pub const PATH: &str = "firmware/controllers.json";
pub const SCHEMA: &str = "lince.firmware-controllers/1";
pub const ROOT: &str = "firmware/";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Controller {
    pub placement: String,
    pub folder: String,
}

impl Controller {
    pub fn path(&self, file: &str) -> String {
        format!("{ROOT}{}/{file}", self.folder)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    schema: String,
    controllers: Vec<Controller>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Controllers {
    list: Vec<Controller>,
}

fn folder_name(folder: &str) -> Result<()> {
    let ok = !folder.is_empty()
        && folder.len() <= 48
        && folder.starts_with(|c: char| c.is_ascii_lowercase())
        && folder
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "`{folder}` cannot name a firmware folder: use lowercase letters, digits and `-`, \
             starting with a letter"
        ))
    }
}

impl Controllers {
    pub fn read(bytes: Option<&[u8]>) -> Result<Controllers> {
        let Some(bytes) = bytes else {
            return Ok(Controllers::default());
        };
        let file: File = serde_json::from_slice(bytes)
            .map_err(|e| format!("{PATH} is not a firmware controller record: {e}"))?;
        if file.schema != SCHEMA {
            return Err(format!(
                "{PATH} declares the schema {:?}; this build reads {SCHEMA}",
                file.schema
            ));
        }
        let mut list: Vec<Controller> = Vec::with_capacity(file.controllers.len());
        for controller in file.controllers {
            folder_name(&controller.folder).map_err(|e| format!("{PATH}: {e}"))?;
            if controller.placement.trim().is_empty() {
                return Err(format!("{PATH} names a firmware project with no placement"));
            }
            if list.iter().any(|c| c.placement == controller.placement) {
                return Err(format!(
                    "{PATH} gives placement {} two firmware projects",
                    controller.placement
                ));
            }
            if list.iter().any(|c| c.folder == controller.folder) {
                return Err(format!(
                    "{PATH} gives the folder firmware/{} to two placements",
                    controller.folder
                ));
            }
            list.push(controller);
        }
        list.sort_by(|a, b| a.folder.cmp(&b.folder));
        Ok(Controllers { list })
    }

    pub fn bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = serde_json::to_vec_pretty(&File {
            schema: SCHEMA.into(),
            controllers: self.list.clone(),
        })
        .map_err(|e| format!("{PATH} could not be written: {e}"))?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    pub fn all(&self) -> &[Controller] {
        &self.list
    }

    pub fn of(&self, placement: &str) -> Option<&Controller> {
        self.list.iter().find(|c| c.placement == placement)
    }

    pub fn add(&mut self, placement: &str, described: &str) -> Result<&Controller> {
        if placement.trim().is_empty() {
            return Err("Select the controller the firmware runs on".into());
        }
        if let Some(existing) = self.of(placement) {
            return Err(format!(
                "This controller already has Rust firmware in firmware/{}",
                existing.folder
            ));
        }
        let mut base: String = described
            .trim()
            .chars()
            .map(|c| c.to_ascii_lowercase())
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>()
            .split('-')
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("-");
        base.truncate(40);
        let base = base.trim_end_matches('-').to_owned();
        let base = if base.starts_with(|c: char| c.is_ascii_lowercase()) {
            base
        } else {
            "controller".to_owned()
        };
        let mut folder = base.clone();
        let mut n = 2u32;
        while self.list.iter().any(|c| c.folder == folder) {
            folder = format!("{base}-{n}");
            n += 1;
        }
        folder_name(&folder)?;
        self.list.push(Controller {
            placement: placement.to_owned(),
            folder: folder.clone(),
        });
        self.list.sort_by(|a, b| a.folder.cmp(&b.folder));
        Ok(self
            .list
            .iter()
            .find(|c| c.folder == folder)
            .expect("just added"))
    }
}

pub fn members(controller: &Controller, board: &str) -> Result<Vec<(String, Vec<u8>)>> {
    let (_, files) = c3::starter(board)?;
    Ok(files
        .into_iter()
        .map(|(file, bytes)| (controller.path(&file), bytes))
        .collect())
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Application { Sensor, Isolated, Paired }
pub const UNCONFIGURED:&str="pub const PROFILE: Option<lince_head_firmware::local::Config> = None;\n";
pub fn isolated_bindings() -> PinBindings {
    PinBindings { by_signal: BTreeMap::from([
        ("sim_rx".into(), Pin { gpio: 6, net: None, role: PinRole::Input }),
        ("sim_tx".into(), Pin { gpio: 7, net: None, role: PinRole::Output }),
        ("isolated".into(), Pin { gpio: 4, net: None, role: PinRole::Input }),
    ]) }
}
pub fn motion_bindings()->PinBindings {
    use PinRole::{Input, Output};
    let by_signal=[("serial_rx",6,Input),("serial_tx",7,Output),
        ("pod_rx",0,Input),("pod_tx",10,Output),("stop_chain",4,Input),
        ("local_enable",5,Input),("bridge_gate",3,Output),("watchdog",1,Output)]
        .into_iter().map(|(name,gpio,role)|(name.into(),c3::Pin{gpio,net:None,role})).collect();
    PinBindings{by_signal}
}
impl Application {
    pub fn members(self,controller:&Controller,board:&str)->Result<Vec<(String,Vec<u8>)>>{
        let mut files=members(controller,board)?;
        if self==Self::Sensor {return Ok(files)}
        let mut set=|path:&str,bytes:Vec<u8>|{
            let path=controller.path(path);
            if let Some((_,content))=files.iter_mut().find(|(p,_)|p==&path){ *content=bytes; }
            else {files.push((path,bytes))}
        };
        set("src/motion.rs",include_bytes!("../firmware/c3/src/motion.rs").to_vec());
        let modules=if self==Self::Isolated{
            let bindings = isolated_bindings();
            set("src/main.rs",include_bytes!("../firmware/c3/src/isolated.rs").to_vec());
            set("src/loopback.rs",include_bytes!("../firmware/c3/src/loopback.rs").to_vec());
            set("pins.json",bindings.bytes(Chip::Esp32C3)?);
            "\npub mod motion;\npub mod loopback;\n"
        }else{
            set("src/main.rs",include_bytes!("../firmware/c3/src/pair.rs").to_vec());
            set("src/local.rs",include_bytes!("../firmware/c3/src/local.rs").to_vec());
            set("src/configured.rs",UNCONFIGURED.as_bytes().to_vec());
            set("pins.json",motion_bindings().bytes(Chip::Esp32C3)?);
            "\npub mod motion;\npub mod local;\n"
        };
        let source=files.iter_mut().find(|(p,_)|*p==controller.path("src/lib.rs")).ok_or("Missing C3 library.")?;
        source.1.extend_from_slice(modules.as_bytes());
        Ok(files)
    }
}

pub fn targets() -> Vec<(&'static str, Result<Chip>)> {
    profile::catalog()
        .into_iter()
        .map(|(id, _)| {
            let chip = profile::builtin(id).and_then(|p| p.chip());
            let usable = chip.and_then(|chip| match chip {
                Chip::Esp32C3 => Ok(chip),
                Chip::Esp32S3 => Err(format!(
                    "{id} is an ESP32-S3: it keeps its ESP-IDF project, and Rust firmware \
                     here builds for the ESP32-C3"
                )),
            });
            (id, usable)
        })
        .collect()
}

pub fn retarget(current: &[u8], board: &str, transport: &str) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut descriptor = TargetDescriptor::read(current)?;
    let chip = match targets().into_iter().find(|(id, _)| *id == board) {
        Some((_, usable)) => usable?,
        None => return Err(format!("{board} is not in the board catalogue")),
    };
    let profile = profile::builtin(board)?;
    descriptor.chip = chip.id().into();
    descriptor.target = profile::architecture(chip).target.into();
    descriptor.board = if chip == Chip::Esp32C3 {
        c3::BOARD.into()
    } else {
        board.into()
    };
    descriptor.transport = transport.into();
    let target = descriptor.bytes()?;
    let board = serde_json::to_vec_pretty(&profile).map_err(|e| e.to_string())?;
    Ok((target, board))
}

pub fn role(word: &str) -> Result<PinRole> {
    Ok(match word.trim() {
        "input" => PinRole::Input,
        "output" => PinRole::Output,
        "open-drain" => PinRole::OpenDrain,
        "analog" => PinRole::Analog,
        "clock" => PinRole::Clock,
        "reset" => PinRole::Reset,
        other => {
            return Err(format!(
                "`{other}` is not a pin role: input, output, open-drain, analog, clock or reset"
            ));
        }
    })
}

pub fn role_word(role: PinRole) -> &'static str {
    match role {
        PinRole::Input => "input",
        PinRole::Output => "output",
        PinRole::OpenDrain => "open-drain",
        PinRole::Analog => "analog",
        PinRole::Clock => "clock",
        PinRole::Reset => "reset",
    }
}

pub fn map_pin(
    pins: &[u8],
    chip: Chip,
    signal: &str,
    gpio: u8,
    role: PinRole,
    net: Option<&str>,
) -> Result<Vec<u8>> {
    let mut bindings = PinBindings::read(pins, chip)?;
    let net = net.map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned);
    bindings
        .by_signal
        .insert(signal.trim().to_owned(), Pin { gpio, net, role });
    bindings.bytes(chip)
}

pub fn wired(target: &TargetDescriptor, pins: &PinBindings, nets: Option<&BTreeSet<String>>) -> Result<()> {
    if target.transport != "wired" {
        return Ok(());
    }
    let Some(nets) = nets else {
        return Err(
            "A wired build references the actual nets of the project's sheet, and this project \
             has no net list to resolve its pins against"
                .into(),
        );
    };
    pins.wired(nets)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    HostTests,
    TargetBuild,
    Simulation,
    Installation,
    Enrollment,
}

impl Stage {
    pub const ALL: [Stage; 5] = [
        Stage::HostTests,
        Stage::TargetBuild,
        Stage::Simulation,
        Stage::Installation,
        Stage::Enrollment,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Stage::HostTests => "Host tests",
            Stage::TargetBuild => "Target build",
            Stage::Simulation => "Simulation",
            Stage::Installation => "Installation",
            Stage::Enrollment => "Enrollment",
        }
    }

    pub fn produced_by(self) -> &'static str {
        match self {
            Stage::HostTests => {
                "the portable sources' own tests on this computer; they start no device"
            }
            Stage::TargetBuild => {
                "a locked, offline Cargo build for the selected target and its image; an image is \
                 not an installation"
            }
            Stage::Simulation => {
                "the Laboratory's RV32I subset with labelled peripherals; it cannot certify a C3 \
                 image or its timing"
            }
            Stage::Installation => {
                "a write through the authorized device adapter, verified by reading back"
            }
            Stage::Enrollment => "Karma's enrollment of the installed unit's identity",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Passed(String),
    Failed(String),
    Unavailable(String),
}

impl Outcome {
    pub fn passed(&self) -> bool {
        matches!(self, Outcome::Passed(_))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub outcome: Outcome,
    pub sources: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Results {
    by_stage: BTreeMap<Stage, Record>,
}

impl Results {
    pub fn record(&mut self, stage: Stage, record: Record) {
        self.by_stage.insert(stage, record);
    }

    pub fn of(&self, stage: Stage) -> Option<&Record> {
        self.by_stage.get(&stage)
    }

    pub fn line(&self, stage: Stage, sources_now: &str) -> String {
        match self.by_stage.get(&stage) {
            None => format!("not run · {}", stage.produced_by()),
            Some(record) if record.sources != sources_now => format!(
                "stale · the sources changed after it {} · run it again",
                match &record.outcome {
                    Outcome::Passed(_) => "passed",
                    Outcome::Failed(_) => "failed",
                    Outcome::Unavailable(_) => "was unavailable",
                }
            ),
            Some(Record {
                outcome: Outcome::Passed(what),
                ..
            }) => format!("passed · {what}"),
            Some(Record {
                outcome: Outcome::Failed(why),
                ..
            }) => format!("failed · {why}"),
            Some(Record {
                outcome: Outcome::Unavailable(why),
                ..
            }) => format!("unavailable · {why} · the question stays open"),
        }
    }
}

pub fn sources<'a>(files: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> String {
    let mut sorted: Vec<(&str, &[u8])> = files.into_iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let mut hasher = Sha384::new();
    for (path, bytes) in sorted {
        hasher.update((path.len() as u64).to_le_bytes());
        hasher.update(path.as_bytes());
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file<'a>(files: &'a [(String, Vec<u8>)], path: &str) -> &'a [u8] {
        &files
            .iter()
            .find(|(p, _)| p == path)
            .unwrap_or_else(|| panic!("{path} is generated"))
            .1
    }

    #[test]
    fn a_controller_gets_a_rust_project_whose_target_pins_and_results_stay_apart() {
        let mut controllers = Controllers::default();
        let head = controllers.add("slot-1", "Head").unwrap().clone();
        assert_eq!(head.folder, "head");
        assert!(controllers.add("slot-1", "Head").unwrap_err().contains("already has"));
        assert_eq!(controllers.add("slot-2", "Head").unwrap().folder, "head-2");
        assert_eq!(controllers.add("slot-3", "  ").unwrap().folder, "controller");
        let back = Controllers::read(Some(&controllers.bytes().unwrap())).unwrap();
        assert_eq!(back, controllers);

        let files = members(&head, profile::C3_BOARD).unwrap();
        for path in [
            "firmware/head/Cargo.toml",
            "firmware/head/Cargo.lock",
            "firmware/head/rust-toolchain.toml",
            "firmware/head/src/main.rs",
            "firmware/head/src/sample.rs",
            "firmware/head/target.json",
            "firmware/head/board.json",
            "firmware/head/pins.json",
        ] {
            assert!(files.iter().any(|(p, _)| p == path), "{path}");
        }
        for (path, bytes) in &files {
            let text = String::from_utf8_lossy(bytes);
            for secret in ["PRIVATE KEY", "/home/"] {
                assert!(!text.contains(secret), "{path} carries no {secret}");
            }
        }
        let target = TargetDescriptor::read(file(&files, "firmware/head/target.json")).unwrap();
        assert_eq!(
            (target.chip.as_str(), target.target.as_str(), target.transport.as_str()),
            ("esp32c3", "riscv32imc-unknown-none-elf", "wired")
        );
        let pins = file(&files, "firmware/head/pins.json");

        let s3 = retarget(file(&files, "firmware/head/target.json"), "esp32s3", "wired");
        assert!(s3.unwrap_err().contains("ESP-IDF"));
        let (radio, _) = retarget(
            file(&files, "firmware/head/target.json"),
            profile::C3_BOARD,
            "radio",
        )
        .unwrap();
        assert_eq!(TargetDescriptor::read(&radio).unwrap().transport, "radio");
        assert!(retarget(&radio, profile::C3_BOARD, "smoke").is_err());

        let reserved = map_pin(pins, Chip::Esp32C3, "sensor", 12, PinRole::Analog, None);
        assert!(reserved.unwrap_err().contains("in-package SPI flash"));
        let twice = map_pin(pins, Chip::Esp32C3, "indicator", 3, PinRole::Output, None);
        assert!(twice.unwrap_err().contains("both claim GPIO3"));
        let analog = map_pin(pins, Chip::Esp32C3, "sensor", 6, PinRole::Analog, None);
        assert!(analog.unwrap_err().contains("GPIO0–GPIO4"));
        assert!(role("tri-state").is_err());

        let bindings = PinBindings::read(pins, Chip::Esp32C3).unwrap();
        assert!(wired(&target, &bindings, None).unwrap_err().contains("no net list"));
        let nets: BTreeSet<String> = ["SENSE", "PRESENT", "LED"].map(String::from).into();
        assert!(wired(&target, &bindings, Some(&nets)).unwrap_err().contains("names no net"));
        let mut mapped = pins.to_vec();
        for (signal, gpio, role, net) in [
            ("sensor", 3, PinRole::Analog, "SENSE"),
            ("sensor_present", 4, PinRole::Input, "PRESENT"),
            ("indicator", 8, PinRole::Output, "LAMP"),
        ] {
            mapped = map_pin(&mapped, Chip::Esp32C3, signal, gpio, role, Some(net)).unwrap();
        }
        let bindings = PinBindings::read(&mapped, Chip::Esp32C3).unwrap();
        assert!(
            wired(&target, &bindings, Some(&nets))
                .unwrap_err()
                .contains("`LAMP`, which the sheet does not have")
        );
        mapped = map_pin(&mapped, Chip::Esp32C3, "indicator", 8, PinRole::Output, Some("LED")).unwrap();
        let bindings = PinBindings::read(&mapped, Chip::Esp32C3).unwrap();
        wired(&target, &bindings, Some(&nets)).unwrap();
        let radio_target = TargetDescriptor::read(&radio).unwrap();
        wired(&radio_target, &bindings, None).unwrap();

        let before = sources(files.iter().map(|(p, b)| (p.as_str(), b.as_slice())));
        let mut results = Results::default();
        for stage in Stage::ALL {
            assert!(results.line(stage, &before).starts_with("not run · "));
        }
        results.record(
            Stage::HostTests,
            Record {
                outcome: Outcome::Passed("3 tests".into()),
                sources: before.clone(),
            },
        );
        assert_eq!(results.line(Stage::HostTests, &before), "passed · 3 tests");
        assert!(results.line(Stage::TargetBuild, &before).starts_with("not run"));
        assert!(results.line(Stage::Installation, &before).starts_with("not run"));
        let mut edited = files.clone();
        edited
            .iter_mut()
            .find(|(p, _)| p == "firmware/head/pins.json")
            .unwrap()
            .1 = mapped;
        let after = sources(edited.iter().map(|(p, b)| (p.as_str(), b.as_slice())));
        assert_ne!(before, after);
        assert!(results.line(Stage::HostTests, &after).starts_with("stale · "));
    }
}
