// non-lean-yet
// Scope: fn options, fn headless, mod tests.
// BeautifulRust (baseline lines):
// - [review: §3 Ownership] Check clones for ownership transfer or a borrow. Sites 52, 58, 59.

use cell::fiote::laboratory::{HELLO, Options, Preparation, Report};
use std::io::{self, Write};

/// One greeting through the user's own assistant, as the Laboratory's panel sends it in the
/// running interface: the backend prepares a test thread with the chosen connection, the
/// greeting goes in as any message of the user's does, and the backend waits for the finished
/// reply and reads it back from storage. A connection that is not set up is reported as blocked
/// with the backend's own line. Ctrl+C ends the wait; the conversation is retained either way.
async fn conversation(
    engine: &engine::Engine,
    host: &cell::fiote::Host,
    options: &Options,
    started: std::time::Instant,
) -> Report {
    let stopped = |outcome: &str, stage: &str, detail: String, report: Report| Report {
        outcome: outcome.into(),
        stage: stage.into(),
        detail,
        elapsed_ms: started.elapsed().as_millis() as u64,
        ..report
    };
    let prepared = match host.laboratory_prepare(options).await {
        Ok(Preparation::Ready(prepared)) => prepared,
        Ok(Preparation::Setup { record, detail }) => {
            let report = Report {
                record: Some(record),
                ..Default::default()
            };
            return stopped("blocked", "connection", detail, report);
        }
        Err(error) => return stopped("blocked", "connection", error, Report::default()),
    };
    let Some(thread) = prepared.report.thread.clone() else {
        let detail = "The test conversation was not made.".to_string();
        return stopped("failed", "conversation", detail, prepared.report);
    };
    let send = engine::actions::Action::CreateMessage {
        thread,
        body: HELLO.to_string(),
        content: Vec::new(),
        author: None,
        state: nucleus::MessageState::Finished,
        parent: None,
        references: Vec::new(),
    };
    if let Err(error) = engine.act(send, None).await {
        return stopped("failed", "send", error.to_string(), prepared.report);
    }
    // The sender lives in the task that waits for Ctrl+C: the check ends by itself if it goes.
    let (cancel, cancelled) = tokio::sync::watch::channel(false);
    let interrupt = tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            cancel.send_replace(true);
        }
        cancel.closed().await;
    });
    let report = host.laboratory_verify(prepared.report, cancelled).await;
    interrupt.abort();
    report
}

pub fn options(args: &[String]) -> io::Result<Options> {
    let options = Options {
        record: super::arg_value(args, "--laboratory-record"),
        separate: super::has_arg(args, "--laboratory-separate"),
        profile: super::arg_value(args, "--laboratory-profile"),
        model: super::arg_value(args, "--laboratory-model"),
        reasoning: super::arg_value(args, "--laboratory-reasoning"),
    };
    for flag in [
        "--laboratory-record",
        "--laboratory-profile",
        "--laboratory-model",
        "--laboratory-reasoning",
        "--laboratory-output",
    ] {
        if super::has_arg(args, flag)
            && super::arg_value(args, flag).is_none_or(|value| value.starts_with("--"))
        {
            return Err(io::Error::other(format!("Provide a value after {flag}")));
        }
    }
    Ok(options)
}

pub fn headless(args: &[String]) -> io::Result<()> {
    let options = options(args)?;
    let output = super::arg_value(args, "--laboratory-output")
        .map(|path| {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
        })
        .transpose()?;
    if let Some(directory) = super::arg_value(args, "--directory") {
        utils::config::set_lince_data_dir_override(directory.into())?;
    }
    let data = utils::config::lince_data_dir()
        .ok_or_else(|| io::Error::other("Cannot locate Lince data"))?;
    let started = std::time::Instant::now();
    let report = (|| -> io::Result<Report> {
        let _lock = utils::instance::claim_headless(&data)?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_stack_size(32 * 1024 * 1024)
            .build()?;
        let cell = runtime.block_on(cell::Cell::open_mobile(cell::CellOptions::default()))?;
        let result = (|| -> io::Result<Report> {
            let engine = cell.runtime().engine.clone();
            let host = std::sync::Arc::new(
                runtime
                    .block_on(cell::fiote::Host::open(engine.clone(), data.join("fiote")))
                    .map_err(io::Error::other)?,
            );
            let report = runtime.block_on(conversation(&engine, &host, &options, started));
            runtime.block_on(host.stop_all());
            Ok(report)
        })();
        runtime.block_on(cell.shutdown());
        result
    })()
    .unwrap_or_else(|error| Report {
        outcome: "blocked".into(),
        stage: "startup".into(),
        detail: format!("Cannot start the live test: {error}"),
        elapsed_ms: started.elapsed().as_millis() as u64,
        ..Default::default()
    });
    let bytes = serde_json::to_vec_pretty(&report)?;
    if let Some(mut file) = output {
        file.write_all(&bytes)?;
    } else {
        println!("{}", String::from_utf8_lossy(&bytes));
    }
    if report.outcome == "passed" {
        Ok(())
    } else {
        Err(io::Error::other(
            "Fiote live test did not pass; see its report",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_require_values_and_leave_account_credentials_out() {
        assert!(options(&["lince".into(), "--laboratory-record".into()]).is_err());
        let parsed = options(&[
            "lince".into(),
            "--laboratory-record".into(),
            "r_test".into(),
            "--laboratory-separate".into(),
        ])
        .unwrap();
        assert_eq!(parsed.record.as_deref(), Some("r_test"));
        assert!(parsed.separate);
    }
}
