//! The Time Castle's sound in the program (TC82–TC87): what its cue service asks of the Program.
//!
//! A blip goes through the cue output the media side installs (`lince_component_hosts::SoundCue`,
//! `crate::media::install`: the one audio service of `media::devices`); nothing is created here.
//! A spoken title is read by the Cell's voice, through the run the assistant's "read aloud" uses
//! (`lince_fiote_castle::session::voice`, answered by `adapter::fiote`): it ends when the title was
//! said, fails with the Cell's reason when there is no voice, and waits its turn behind a reply
//! being read. That voice is the only one the backend has, and it has no volume of its own: the
//! voice list is empty and a spoken title plays at the voice's level (`crates/life/HANDOFF.md`,
//! "Waits on the backend").

use std::rc::Rc;
use std::sync::Arc;

use lince_content::world::World;
use lince_fiote_castle::session::voice::{Command, INPUT, Operation};
use lince_life::Life;
use lince_life::castle::cues::Speech;

/// Who asks for the speech, as the voice run names its owner and its view.
const OWNER: &str = "time-castle";
const VIEW: &str = "cues";

/// Gives Life the Program's speech.
pub fn install(life: &Life) {
    life.set_speech(Speech {
        speak: Rc::new(|w: &mut World, text: &str, _voice: &str, _volume: u8| {
            let command = Command {
                owner: OWNER.into(),
                view: VIEW.into(),
                microphone: None,
                speaker: None,
                op: Operation::Read { text: text.into() },
            };
            let body =
                serde_json::to_string(&command).map_err(|e| Arc::<str>::from(e.to_string()))?;
            Ok(w.run(None, None, &format!("{INPUT}{body}")))
        }),
        voices: Rc::new(|_: &mut World| Ok(Vec::new())),
    });
}
