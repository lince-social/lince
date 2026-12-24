use std::rc::Rc;
use std::sync::Arc;

use lince_content::world::World;
use lince_fiote_castle::session::voice::{Command, INPUT, Operation};
use lince_life::Life;
use lince_life::castle::cues::Speech;

const OWNER: &str = "time-castle";
const VIEW: &str = "cues";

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
