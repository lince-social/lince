//! A display's mode changed while the host runs (H-28; the Stage's DS-126).
//!
//! Nothing new sets a mode. The host already sets one when a connector wants another than its
//! slot shows (`reconcile`: "another monitor on the connector"): rings of the new size with a
//! modifier tier the kernel's test accepts, then one blocking mode set on the helper thread,
//! the output unpresentable meanwhile and described again when it is done. A mode change asked
//! for from the desktop takes exactly that path: the configuration's request for the connector
//! is replaced and a probe is started.
//!
//! **This host keeps no timer.** The Stage's mode trial is the only caller
//! (`Stage::try_output_mode`): it arms the deadline that asks for the mode before again, and
//! only then calls here. A mode set that fails leaves the slot off (`modeset_done`); the
//! Stage's deadline then asks for the mode before, which brings the connector back through the
//! same path.
//!
//! Never run: the owner's real Park session is its first run (`HANDOFF.md`, "Never run").

use super::DrmHost;
use super::slot::SlotState;
use crate::config::OutputConfig;
use crate::kms::modes::{ModeChoice, ModeRequest, select_mode};
use lince_stage::host::{OutputId, OutputMode};

impl DrmHost {
    /// The modes output `o`'s connector offers as the newest probe saw them, with the one its
    /// slot shows. None for a slot that is off.
    pub(super) fn offered_modes(&self, o: OutputId) -> Vec<OutputMode> {
        let Some(slot) = self.slots.get(o).filter(|s| s.state != SlotState::Off) else {
            return Vec::new();
        };
        let Some(conn) = self.snapshot.connector(slot.connector) else {
            return Vec::new();
        };
        conn.modes
            .iter()
            .map(|m| {
                let (width, height) = m.size();
                OutputMode {
                    width,
                    height,
                    refresh_mhz: m.refresh_mhz(),
                    preferred: m.is_preferred(),
                    current: *m == slot.mode,
                }
            })
            .collect()
    }

    /// Asks for the mode of `width` × `height` at the rate nearest `refresh_mhz` on output `o`.
    /// It must be one the connector offers. `Ok`: a probe was started, whose `reconcile` sets
    /// the mode. `Err` says why not; nothing changed.
    pub(super) fn change_mode(
        &mut self,
        o: OutputId,
        width: u32,
        height: u32,
        refresh_mhz: u32,
    ) -> Result<(), String> {
        if !self.active {
            return Err("The displays belong to another virtual terminal now.".into());
        }
        let Some(slot) = self.slots.get(o) else {
            return Err("This display is not connected.".into());
        };
        if matches!(slot.state, SlotState::Modesetting { .. }) {
            return Err(format!(
                "{} is changing its mode: try again in a moment.",
                slot.name
            ));
        }
        let Some(conn) = self.snapshot.connector(slot.connector) else {
            return Err(format!("{} is not connected.", slot.name));
        };
        let (Ok(w), Ok(h)) = (u16::try_from(width), u16::try_from(height)) else {
            return Err(format!("{} offers no {width}×{height} mode.", conn.name));
        };
        let request = ModeRequest {
            width: w,
            height: h,
            refresh_mhz: Some(refresh_mhz),
        };
        if !matches!(
            select_mode(&conn.modes, Some(&request)),
            Some((_, ModeChoice::Configured))
        ) {
            return Err(format!("{} offers no {width}×{height} mode.", conn.name));
        }
        let name = conn.name.clone();
        match self.cfg.outputs.iter_mut().find(|c| c.name == name) {
            Some(c) => c.mode = Some(request),
            None => {
                let mut c = OutputConfig::named(&name);
                c.mode = Some(request);
                self.cfg.outputs.push(c);
            }
        }
        self.start_probe(false);
        Ok(())
    }
}
