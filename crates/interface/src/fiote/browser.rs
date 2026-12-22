//! Hand a private sign-in URL to the desktop that owns the window. A successful
//! OpenURI *call* only creates a request. Its Response says whether it opened.

use futures::StreamExt;
use std::{collections::HashMap, process::Child, time::Duration};
use zbus::{
    Connection, Proxy,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

const DESKTOP: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Opened,
    Unconfirmed,
    Cancelled,
    Failed,
}

impl Outcome {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::Opened => "Finish in your browser. If no tab appeared, choose Copy link.",
            Self::Unconfirmed => {
                "The desktop has not confirmed a tab. If none appeared, choose Copy link."
            }
            Self::Cancelled => "Browser selection cancelled. Choose Open again or Copy link.",
            Self::Failed => {
                "Could not open the browser. Choose Copy link and paste it in your browser on this computer."
            }
        }
    }
}

/// Use a fresh connection for each launch. This gives each request a unique path
/// and closes an outstanding chooser when the request times out.
async fn portal(connection: &Connection, url: &str) -> Option<Outcome> {
    let sender = connection
        .unique_name()?
        .as_str()
        .trim_start_matches(':')
        .replace('.', "_");
    let token = "fiote_sign_in";
    let path = format!("{PATH}/request/{sender}/{token}");
    let request = Proxy::new(
        connection,
        DESKTOP,
        path.as_str(),
        "org.freedesktop.portal.Request",
    )
    .await
    .ok()?;
    // Subscribe before calling. With a default browser the response can be immediate.
    let mut responses = request.receive_signal("Response").await.ok()?;
    let open = Proxy::new(connection, DESKTOP, PATH, "org.freedesktop.portal.OpenURI")
        .await
        .ok()?;
    let options = HashMap::from([("handle_token", Value::from(token))]);
    let handle: OwnedObjectPath = tokio::time::timeout(
        Duration::from_secs(5),
        open.call("OpenURI", &("", url, options)),
    )
    .await
    .ok()?
    .ok()?;
    if handle.as_str() != path {
        // The request was accepted, but we have no matching response subscription.
        return Some(Outcome::Unconfirmed);
    }
    // Once a chooser is up, timing out must not launch a second browser.
    let Ok(Some(response)) = tokio::time::timeout(Duration::from_secs(30), responses.next()).await
    else {
        return Some(Outcome::Unconfirmed);
    };
    let (status, _): (u32, HashMap<String, OwnedValue>) = response.body().deserialize().ok()?;
    match status {
        0 => Some(Outcome::Opened),
        // Don't override a cancelled chooser by opening a different browser.
        1 => Some(Outcome::Cancelled),
        _ => None,
    }
}

pub(super) fn open(
    url: &str,
    in_park: bool,
    mut launch: impl FnMut(&str, &[String]) -> std::io::Result<Child>,
) -> Outcome {
    // In Park the enclosing session may have a different display. Launch directly
    // with Park's Wayland socket instead. The windowed host can use its desktop bus.
    if !in_park
        && let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        && let Some(outcome) = runtime.block_on(async {
            let connection = tokio::time::timeout(Duration::from_secs(3), Connection::session())
                .await
                .ok()?
                .ok()?;
            portal(&connection, url).await
        })
    {
        return outcome;
    }
    for (program, args) in [
        ("xdg-open", vec![url.to_owned()]),
        ("gio", vec!["open".into(), url.to_owned()]),
    ] {
        let Ok(mut child) = launch(program, &args) else {
            continue;
        };
        // A launcher can exec a browser and stay alive for the whole session.
        // Detect prompt errors, then reap it separately without opening another tab.
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = std::thread::Builder::new()
            .name("fiote-launcher".into())
            .spawn(move || {
                let _ = tx.send(child.wait().is_ok_and(|s| s.success()));
            });
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(true) => return Outcome::Opened,
            Ok(false) => continue,
            Err(_) => return Outcome::Unconfirmed,
        }
    }
    Outcome::Failed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    use zbus::connection::Builder;

    const LINK: &str = "https://example.invalid/auth?state=a%2Bb&scope=one+two";

    struct Portal;

    #[zbus::interface(name = "org.freedesktop.portal.OpenURI")]
    impl Portal {
        #[zbus(name = "OpenURI")]
        async fn open_uri(
            &self,
            parent: &str,
            url: &str,
            options: HashMap<String, OwnedValue>,
            #[zbus(header)] header: zbus::message::Header<'_>,
            #[zbus(connection)] connection: &Connection,
        ) -> OwnedObjectPath {
            assert!(parent.is_empty());
            let token = <&str>::try_from(&options["handle_token"]).unwrap();
            let sender = header.sender().unwrap();
            let name = sender.as_str().trim_start_matches(':').replace('.', "_");
            let path = format!("{PATH}/request/{name}/{token}");
            let code: u32 = url
                .strip_prefix(LINK)
                .unwrap()
                .strip_prefix("#")
                .unwrap()
                .parse()
                .unwrap();
            let results = HashMap::<String, OwnedValue>::new();
            // Deliberately respond before returning the handle.
            connection
                .emit_signal(
                    Some(sender.as_str()),
                    path.as_str(),
                    "org.freedesktop.portal.Request",
                    "Response",
                    &(code, results),
                )
                .await
                .unwrap();
            path.try_into().unwrap()
        }
    }

    #[tokio::test]
    async fn private_portal_reports_open_cancel_and_failure_before_the_call_returns() {
        // Never register a mock service on the user's session bus.
        struct Bus(Child);
        impl Drop for Bus {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let mut bus = Bus(Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap());
        let mut address = String::new();
        BufReader::new(bus.0.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let address = address.trim();
        let _server = Builder::address(address)
            .unwrap()
            .name(DESKTOP)
            .unwrap()
            .serve_at(PATH, Portal)
            .unwrap()
            .build()
            .await
            .unwrap();
        for (status, expected) in [
            (0, Some(Outcome::Opened)),
            (1, Some(Outcome::Cancelled)),
            (2, None),
        ] {
            let connection = Builder::address(address).unwrap().build().await.unwrap();
            let url = format!("{LINK}#{status}");
            let result = tokio::time::timeout(Duration::from_secs(5), portal(&connection, &url))
                .await
                .unwrap();
            assert_eq!(result, expected);
        }
    }

    #[test]
    fn direct_launch_uses_a_second_helper_only_after_a_failure() {
        let mut tried = Vec::new();
        let status = open(LINK, true, |program, args| {
            tried.push(program.to_owned());
            assert_eq!(args.last().unwrap(), LINK);
            Command::new(if program == "xdg-open" {
                "false"
            } else {
                "true"
            })
            .spawn()
        });
        assert_eq!(status, Outcome::Opened);
        assert_eq!(tried, ["xdg-open", "gio"]);
        assert_eq!(
            open(LINK, true, |_, _| Err(std::io::ErrorKind::NotFound.into())),
            Outcome::Failed
        );
    }
}
