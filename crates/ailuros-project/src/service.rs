//! Observed replacements (02). A connector proposal changes the drawing. Only a person
//! recording what happened at a placement advances this log. No step operates hardware.
//! The log and any change to the installed interval land in the same guarded journal edit.

use std::collections::BTreeMap;

use lince_ailuros_package::manifest::Role;
use lince_scene::doc::{DocOp, Document};
use lince_scene::ids::SlotId;
use serde::{Deserialize, Serialize};

use crate::objects::{Discipline, ObjectKey, ObjectRef, Resolved};
use crate::session::Session;
use crate::sources::{Family, SourceHandler, Support};
use crate::{Error, ProjectId, units};

pub const PATH: &str = "assembly/service.json";
const SCHEMA: &str = "ailuros.service/1";

/// Identification is a second reading of the serial after fitting, never the proposed identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    PowerDown,
    Remove,
    Fit(String),
    Identify(String),
    Return,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// First inventory of a previously unused placement and serial.
    Commissioned,
    PoweredDown,
    Removed,
    Fitted,
    Identified,
    Returned,
}

impl Phase {
    pub fn in_service(self) -> bool {
        matches!(self, Self::Commissioned | Self::Returned)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Unit {
    serial: String,
    since: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    at: u64,
    phase: Phase,
    // At removal this names the interval that ended. None means powered down while empty.
    unit: Option<Unit>,
}

impl Event {
    fn installed(&self) -> Option<&Unit> {
        if self.phase == Phase::Removed {
            None
        } else {
            self.unit.as_ref()
        }
    }

    /// The same rules apply when reading a saved sequence and when appending to it.
    fn check(&self, previous: Option<&Event>) -> Result<(), Error> {
        use Phase::*;
        if self.at == 0 || previous.is_some_and(|p| p.at > self.at) {
            return Err(refuse("record observations in time order from instant 1"));
        }
        if let Some(unit) = &self.unit
            && (unit.since == 0
                || unit.since > self.at
                || unit.serial.trim().is_empty()
                || unit.serial.trim() != unit.serial
                || unit.serial.chars().any(char::is_control))
        {
            return Err(refuse("check the serial and the installation start time"));
        }
        let before = previous.map(|p| p.phase);
        let held = previous.and_then(Event::installed);
        match self.phase {
            Commissioned
                if previous.is_none() && self.unit.as_ref().is_some_and(|u| u.since == self.at) => {
            }
            Commissioned => return Err(refuse("only a first installation can be commissioned")),
            PoweredDown
                if previous.is_none()
                    || (before.is_some_and(Phase::in_service) && held == self.unit.as_ref()) => {}
            PoweredDown => return Err(refuse("this placement is already out of service")),
            Removed
                if matches!(before, Some(PoweredDown | Fitted | Identified))
                    && held.is_some()
                    && held == self.unit.as_ref() => {}
            Removed => {
                return Err(refuse(
                    "confirm power off before removing the installed unit",
                ));
            }
            Fitted
                if matches!(before, Some(Removed | PoweredDown))
                    && held.is_none()
                    && self.unit.as_ref().is_some_and(|u| u.since == self.at) => {}
            Fitted => {
                return Err(refuse(
                    "confirm power off and remove the old unit before fitting",
                ));
            }
            Identified if before == Some(Fitted) && held == self.unit.as_ref() => {}
            Identified => return Err(refuse("fit a unit, then read its serial again")),
            Returned if before == Some(Identified) && held == self.unit.as_ref() => {}
            Returned => {
                return Err(refuse(
                    "identify the fitted unit before returning it to service",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Log {
    schema: String,
    placements: BTreeMap<String, Vec<Event>>,
}

fn refuse(why: &str) -> Error {
    Error::Refused(format!("{PATH}: {why}"))
}

fn installed(doc: &Document, slot: SlotId) -> Result<Option<Unit>, Error> {
    let placed = doc
        .placements
        .get(&slot)
        .ok_or_else(|| refuse(&format!("placement {slot} is absent from this revision")))?;
    Ok(placed.installed().map(|i| Unit {
        serial: i.unit.to_string(),
        since: i.from,
    }))
}

impl Log {
    fn read(bytes: &[u8]) -> Result<Self, Error> {
        let log: Self = serde_json::from_slice(bytes).map_err(|e| refuse(&e.to_string()))?;
        if log.schema != SCHEMA {
            return Err(refuse(&format!("expected {SCHEMA}, found {}", log.schema)));
        }
        for (slot, events) in &log.placements {
            crate::objects::parse_pid("placement", slot)?;
            if events.is_empty() {
                return Err(refuse("a placement needs at least one observation"));
            }
            let mut previous = None;
            for event in events {
                event.check(previous)?;
                previous = Some(event);
            }
        }
        Ok(log)
    }

    fn check_scene(&self, doc: &Document) -> Result<(), Error> {
        for (key, events) in &self.placements {
            let slot = SlotId(crate::objects::parse_pid("placement", key)?);
            if installed(doc, slot)?.as_ref() != events.last().and_then(Event::installed) {
                return Err(refuse(&format!(
                    "a drawing cannot change the observed installation at {key}. Use Physical units"
                )));
            }
            let earlier = &doc.placements[&slot].service.earlier;
            let mut intervals = earlier.iter();
            for event in events.iter().filter(|e| e.phase == Phase::Removed) {
                if !intervals.any(|i| {
                    event.unit.as_ref().is_some_and(|u| {
                        i.from == u.since && &*i.unit == u.serial.as_str() && i.to == Some(event.at)
                    })
                }) {
                    return Err(refuse(&format!("missing observed interval at {key}")));
                }
            }
        }
        Ok(())
    }
}

impl Session {
    /// Once the project has observations, the scene and its service record must travel
    /// together. Only the guarded edit path can check that the two still agree.
    pub(crate) fn protects_observation(&self, path: &str) -> bool {
        path == PATH || (path == crate::scene::PATH && self.bytes_of(PATH).is_some())
    }

    /// A project made before service observations has no open replacement.
    pub fn service_phase(&self, slot: SlotId) -> Result<Option<Phase>, Error> {
        let Some(bytes) = self.bytes_of(PATH) else {
            return Ok(None);
        };
        let log = Log::read(bytes)?;
        log.check_scene(self.scene())?;
        Ok(log
            .placements
            .get(&slot.to_string())
            .and_then(|v| v.last())
            .map(|e| e.phase))
    }

    pub(crate) fn observe(
        &self,
        slot: SlotId,
        at: u64,
        action: &Action,
    ) -> Result<(Vec<u8>, Vec<DocOp>), Error> {
        let doc = self.scene();
        let mut log = match self.bytes_of(PATH) {
            Some(bytes) => Log::read(bytes)?,
            None => Log {
                schema: SCHEMA.to_owned(),
                placements: BTreeMap::new(),
            },
        };
        log.check_scene(doc)?;
        let mut unit = installed(doc, slot)?;
        let events = log.placements.entry(slot.to_string()).or_default();
        let phase = match action {
            Action::PowerDown => Phase::PoweredDown,
            Action::Remove => Phase::Removed,
            Action::Fit(serial) => {
                let serial = serial.trim();
                if let Some(other) = doc.installed_at(serial) {
                    return Err(refuse(&format!(
                        "remove {serial} at {other} before fitting it here"
                    )));
                }
                let initial = events.is_empty()
                    && unit.is_none()
                    && doc.placements[&slot].service.earlier.is_empty()
                    && doc.history_of(serial).is_empty();
                unit = Some(Unit {
                    serial: serial.to_owned(),
                    since: at,
                });
                if initial {
                    Phase::Commissioned
                } else {
                    Phase::Fitted
                }
            }
            Action::Identify(read) => {
                if !unit.as_ref().is_some_and(|u| u.serial == read.trim()) {
                    return Err(refuse(
                        "the freshly read serial does not match the fitted unit",
                    ));
                }
                Phase::Identified
            }
            Action::Return => Phase::Returned,
        };
        let event = Event { at, phase, unit };
        event.check(events.last())?;
        let ops = match action {
            Action::Remove => units::remove(doc, slot, at)?,
            Action::Fit(serial) => units::fit(doc, slot, serial, at)?,
            _ => Vec::new(),
        };
        events.push(event);
        let mut bytes = serde_json::to_vec_pretty(&log).map_err(|e| refuse(&e.to_string()))?;
        bytes.push(b'\n');
        Ok((bytes, ops))
    }
}

pub(crate) fn check_scene(bytes: &[u8], doc: &Document) -> Result<(), Error> {
    Log::read(bytes)?.check_scene(doc)
}

pub(crate) struct ServiceSource;

impl SourceHandler for ServiceSource {
    fn family(&self) -> &'static Family {
        &Family {
            id: "assembly-service",
            directory: "assembly/",
            extensions: &["/service.json"],
            role: Role::Source,
            operations: &["read", "observe-replacement"],
        }
    }

    fn validate(&self, _path: &str, bytes: &[u8]) -> Result<(), Error> {
        Log::read(bytes).map(|_| ())
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        if !matches!(key, ObjectKey::Source { .. }) {
            return Err(refuse("select the service record itself"));
        }
        Log::read(bytes)?;
        Ok(Resolved {
            object: ObjectRef::new(
                project.clone(),
                Vec::new(),
                Discipline::Assembly,
                key.clone(),
            )?,
            revision: None,
            kind: key.kind(),
            value: None,
            links: Vec::new(),
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match Log::read(bytes) {
            Ok(_) => Support::Writable,
            Err(e) => Support::read_only(e.to_string()),
        }
    }
}
