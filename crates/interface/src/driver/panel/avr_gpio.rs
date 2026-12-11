use super::instrument::{Instrument, Task};

pub(super) const PANEL: Instrument = Instrument {
    title: TITLE,
    caption: CAPTION,
    initial: INITIAL,
    actions: &ACTIONS,
    done: DONE,
    task: Task::Confined(run),
};

const TITLE: &str = "AVR GPIO";
const CAPTION: &str = "AVR assembly or ELF followed by a file path";
const INITIAL: &str = lince_laboratory::avr_gpio::PROGRAM;
const ACTIONS: [&str; 2] = ["Assemble and run", "Check peripheral refusal"];
const DONE: &str = "AVR run complete";

fn run(action: &str, input: &str, cancel: &lince_worker::Cancel) -> Result<Vec<String>, String> {
    use lince_worker::{
        Budget, Discard, Input, Job, JobResult, Launcher, Limits, Outcome, Request, Requirement,
        SealedBlob,
    };
    use std::io::Read;
    let bytes = if action == ACTIONS[1] {
        b"CHECK-PERIPHERAL".to_vec()
    } else if let Some(path) = input.trim().strip_prefix("ELF ") {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        if !file.metadata().map_err(|e| e.to_string())?.is_file() {
            return Err("Choose a regular AVR executable".into());
        }
        let mut bytes = Vec::new();
        file.take(131_073)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 131_072 || !bytes.starts_with(b"\x7fELF") {
            return Err("Expected AVR ELF up to 128 KiB".into());
        }
        bytes
    } else {
        input.as_bytes().to_vec()
    };
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let launcher = Launcher::this_program(scratch.path()).map_err(|e| e.to_string())?;
    let limits = Limits::EMULATOR;
    let lease = Budget::new(limits.memory, limits.cores)
        .reserve(&limits)
        .map_err(|e| e.to_string())?;
    let request = Request {
        name: "AVR GPIO".into(),
        job: Job::Method {
            name: lince_laboratory::avr_gpio::METHOD.into(),
            input: 0,
            parameters: vec![],
        },
        inputs: vec![Input::Sealed(
            SealedBlob::from_bytes("avr-program", &bytes).map_err(|e| e.to_string())?,
        )],
        limits,
        readable: vec![],
        requirement: Requirement::Confined,
    };
    match launcher.run(request, lease, cancel, &mut Discard).outcome {
        Outcome::Completed(JobResult::Method { answer, .. }) => Ok(String::from_utf8(answer)
            .map_err(|e| e.to_string())?
            .lines()
            .map(str::to_owned)
            .collect()),
        e => Err(e.words()),
    }
}
