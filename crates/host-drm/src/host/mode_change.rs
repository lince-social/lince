use super::DrmHost;
use super::slot::SlotState;
use crate::config::OutputConfig;
use crate::kms::modes::{ModeChoice, ModeRequest, select_mode};
use lince_stage::host::{OutputId, OutputMode};

impl DrmHost {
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
