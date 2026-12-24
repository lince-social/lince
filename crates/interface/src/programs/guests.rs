use lince_stage::host::Host;
use lince_stage::stage::Stage;
use lince_stage::stage::guests::Withdrawal;

use super::Programs;
use crate::media::guests;

impl Programs {
    pub(super) fn guests_follow<H: Host>(&mut self, stage: &mut Stage<H>) {
        self.guests_work(stage);
        self.publish_shared(stage);
    }

    pub(crate) fn publish_shared<H: Host>(&self, stage: &Stage<H>) {
        let mut list: Vec<(lince_wire::WindowId, u8)> = stage
            .guest_shares()
            .iter()
            .map(|s| (s.window, s.guests.len().min(usize::from(u8::MAX)) as u8))
            .collect();
        list.sort_unstable();
        self.window_list.set_shared(list);
    }

    fn guests_work<H: Host>(&mut self, stage: &mut Stage<H>) {
        let work = guests::take_work();
        let why = if self.locked() {
            Some(Withdrawal::SessionLocked)
        } else if work.ended {
            Some(Withdrawal::CallEnded)
        } else {
            None
        };
        if let Some(why) = why {
            if stage.withdraw_guest_grants(why) > 0 || guests::shared().is_some() {
                guests::set_shared(None);
            }
            return;
        }
        let Some(shared) = guests::shared() else {
            return;
        };
        if work.stop {
            stage.revoke_guest_media(shared.window);
            guests::set_shared(None);
            return;
        }
        if !stage
            .guest_shares()
            .iter()
            .any(|s| s.window == shared.window)
        {
            guests::set_shared(None);
            return;
        }
        for (guest, ev) in work.events {
            let _ = stage.guest_input(shared.window, &guest, ev);
        }
    }
}
