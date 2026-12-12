//! Local operator command. Requests have the same wire shape as the
//! authenticated Facade and the Laboratory composer.
use nucleus::geist::Request;
use serde_json::json;
use std::io::{self, BufRead, Write};

pub(super) fn run(args: &[String]) -> io::Result<()> {
    let mut opts = cell::CellOptions::default();
    let mut stream = false;
    let mut serve = false;
    #[cfg(target_os = "linux")]
    let mut socket = None::<std::path::PathBuf>;
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        match flag.as_str() {
            "--help" | "-h" => {
                println!("lince geist [--directory PATH] [--stream] [--serve]");
                #[cfg(target_os = "linux")]
                println!("Use --worker-socket PATH for an operator-only Laboratory worker bridge.");
                println!("Read a JSON request from stdin. Use --stream for one request per line.");
                println!(r#"Begin with {{"do":"describe"}} or {{"do":"list"}}."#);
                return Ok(());
            }
            "--directory" => {
                opts.data_dir = Some(
                    rest.next()
                        .ok_or_else(|| io::Error::other("Missing Cell directory"))?
                        .into(),
                )
            }
            "--stream" => stream = true,
            "--serve" => {
                serve = true;
                stream = true;
            }
            #[cfg(target_os = "linux")]
            "--worker-socket" => {
                socket = Some(
                    rest.next()
                        .ok_or_else(|| io::Error::other("Missing private socket path"))?
                        .into(),
                )
            }
            _ => return Err(io::Error::other(format!("Unknown Geist option {flag}"))),
        }
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(32 << 20)
        .build()?;
    let cell = if serve {
        runtime.block_on(cell::Cell::open(opts))?
    } else {
        runtime.block_on(cell::Cell::open_command(opts))?
    };
    let result = (|| {
        #[cfg(target_os = "linux")]
        if let Some(path) = socket {
            return runtime.block_on(cell::geist::bridge::serve(cell.engine().clone(), &path));
        }
        let mut input = io::stdin().lock();
        let mut output = io::stdout().lock();
        loop {
            use std::io::Read;
            const LIMIT: u64 = 64 << 20;
            let mut bytes = Vec::new();
            let mut bounded = input.by_ref().take(LIMIT + 1);
            let read = if stream {
                bounded.read_until(b'\n', &mut bytes)?
            } else {
                bounded.read_to_end(&mut bytes)?
            };
            if read == 0 && stream {
                if serve {
                    runtime.block_on(tokio::signal::ctrl_c())?;
                }
                break;
            }
            if read as u64 > LIMIT {
                return Err(io::Error::other("Request exceeds 64 MiB"));
            }
            let parsed = serde_json::from_slice::<Request>(&bytes);
            let wait = !stream
                && matches!(&parsed,Ok(Request::Train{operation,..}) if operation.get("Start").is_some() || operation.get("Resume").is_some());
            let answer = parsed.map_err(io::Error::other).and_then(|request| {
                runtime
                    .block_on(cell.engine().geist(None, request))
                    .map_err(io::Error::other)
            });
            let mut value = match answer {
                Ok(v) => v,
                Err(e) if stream => json!({"error":e.to_string()}),
                Err(e) => return Err(e),
            };
            if wait && value["status"] == "Running" && value["id"].is_string() {
                let id = value["id"].clone();
                while value["status"] == "Running" {
                    value = runtime
                        .block_on(cell.engine().geist(
                            None,
                            Request::Train {
                                operation: json!({"Wait":{"id":id}}),
                                provider: None,
                            },
                        ))
                        .map_err(io::Error::other)?;
                }
            }
            serde_json::to_writer(&mut output, &value)?;
            writeln!(output)?;
            output.flush()?;
            if !stream {
                break;
            }
        }
        Ok(())
    })();
    runtime.block_on(cell.shutdown());
    result
}
