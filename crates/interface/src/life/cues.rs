use std::rc::Rc;
use std::sync::Arc;

use lince_content::world::World;
use lince_fiote_castle::session::voice::{Command, INPUT, Operation};
use lince_life::Life;
use lince_life::castle::cues::{Speech, Voice};

const OWNER: &str = "time-castle";
const VIEW: &str = "cues";

pub fn install(life: &Life) {
    life.set_speech(Speech {
        speak: Rc::new(|w: &mut World, text: &str, voice: &str, volume: u8| {
            let command = Command {
                owner: OWNER.into(),
                view: VIEW.into(),
                microphone: None,
                speaker: None,
                op: Operation::Read {
                    text: text.into(),
                    voice: voice.into(),
                    volume,
                },
            };
            let body =
                serde_json::to_string(&command).map_err(|e| Arc::<str>::from(e.to_string()))?;
            Ok(w.run(None, None, &format!("{INPUT}{body}")))
        }),
        voices: Rc::new(|w, answer| {
            let Some(host) = w.ext::<Arc<cell::speech::Host>>() else {
                return answer(w, Err("Speech is unavailable in this Cell.".into()));
            };
            let host = Arc::clone(&host);
            w.job(
                move || host.title_voices(),
                move |w, names| {
                    answer(
                        w,
                        names
                            .map(|names| {
                                names
                                    .into_iter()
                                    .map(|name| Voice {
                                        id: name.as_str().into(),
                                        name: name.replace('_', " ").into(),
                                    })
                                    .collect()
                            })
                            .map_err(Into::into),
                    );
                },
            );
        }),
    });
}
