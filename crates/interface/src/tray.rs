use std::sync::mpsc;
#[cfg(target_os = "linux")]
use std::time::Duration;

use lince_stage::host::{Host, Shown};
use lince_stage::stage::Stage;

#[cfg(unix)]
use crate::adding::Adder;

#[derive(Debug)]
#[cfg_attr(
    not(target_os = "linux"),
    allow(dead_code, reason = "The system tray runs on Linux")
)]
pub enum Message {
    Start { end: mpsc::Sender<()>, tray: bool },
    Close,
    Show(Option<String>),
    Quit,
    Available(bool),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    Nothing,
    Hide,
    Show(Option<String>),
    End,
}

#[derive(Debug, Default)]
pub struct Window {
    end: Option<mpsc::Sender<()>>,
    tray: bool,
    available: bool,
    hidden: bool,
}

impl Window {
    fn decide(&mut self, message: Message) -> Step {
        match message {
            Message::Start { end, tray } => {
                self.end = Some(end);
                self.tray = tray;
                Step::Nothing
            }
            Message::Close if self.tray && self.available => {
                self.hidden = true;
                Step::Hide
            }
            Message::Close | Message::Quit => Step::End,
            Message::Show(token) => {
                self.hidden = false;
                Step::Show(token)
            }
            Message::Available(available) => {
                self.available = available;
                if !available && self.hidden {
                    self.hidden = false;
                    Step::Show(None)
                } else {
                    Step::Nothing
                }
            }
        }
    }

    pub fn take<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        message: Message,
        content: Option<&lince_content::jobs::Poster>,
    ) {
        match self.decide(message) {
            Step::Nothing => {}
            Step::Hide => {
                if stage.set_host_shown(false, None) == Shown::Unsupported {
                    self.hidden = false;
                    self.end(content);
                }
            }
            Step::Show(token) => {
                let _ = stage.set_host_shown(true, token.as_deref());
            }
            Step::End => {
                if self.hidden {
                    self.hidden = false;
                    let _ = stage.set_host_shown(true, None);
                }
                self.end(content);
            }
        }
    }

    fn end(&self, content: Option<&lince_content::jobs::Poster>) {
        if let Some(end) = self.end.clone() {
            if let Some(content) = content {
                content.post(move |w| crate::ide::request_exit(w, end));
            } else {
                let _ = end.send(());
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn icon() -> Result<ksni::Icon, image::ImageError> {
    let logo = image::load_from_memory(include_bytes!(
        "../../../institute/assets/logo/black_in_white.png"
    ))?;
    let logo = logo
        .resize(32, 32, image::imageops::FilterType::Lanczos3)
        .into_rgba8();
    let data = logo
        .pixels()
        .flat_map(|p| [p[3], p[0], p[1], p[2]])
        .collect();
    Ok(ksni::Icon {
        width: logo.width() as i32,
        height: logo.height() as i32,
        data,
    })
}

#[cfg(target_os = "linux")]
struct Item {
    adder: Adder,
    icon: ksni::Icon,
}

#[cfg(target_os = "linux")]
impl Item {
    fn show(&self) {
        let _ = self
            .adder
            .window(Message::Show(ksni::current_xdg_activation_token()));
    }
}

#[cfg(target_os = "linux")]
impl ksni::Tray for Item {
    fn id(&self) -> String {
        "lince".into()
    }

    fn title(&self) -> String {
        "Lince".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![self.icon.clone()]
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.show();
    }

    fn watcher_online(&self) {
        let _ = self.adder.window(Message::Available(true));
    }

    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        let _ = self.adder.window(Message::Available(false));
        true
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        vec![
            ksni::menu::StandardItem {
                label: "Show Lince".into(),
                activate: Box::new(|item: &mut Self| item.show()),
                ..Default::default()
            }
            .into(),
            ksni::menu::StandardItem {
                label: "Quit Lince".into(),
                activate: Box::new(|item: &mut Self| {
                    let _ = item.adder.window(Message::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

#[cfg(target_os = "linux")]
#[derive(Debug)]
pub struct Tray {
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    join: Option<std::thread::JoinHandle<()>>,
}

#[cfg(target_os = "linux")]
pub fn start(adder: Adder) -> Option<Tray> {
    let unavailable = |adder: &Adder, why: &dyn std::fmt::Display| {
        eprintln!("lince-interface: no tray icon, closing the window ends Lince: {why}");
        let _ = adder.window(Message::Available(false));
    };
    let icon = match icon() {
        Ok(icon) => icon,
        Err(e) => {
            unavailable(&adder, &e);
            return None;
        }
    };
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let thread_adder = adder.clone();
    let spawned = std::thread::Builder::new()
        .name("tray".into())
        .stack_size(1 << 20)
        .spawn(move || {
            let adder = thread_adder;
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(e) => return unavailable(&adder, &e),
            };
            runtime.block_on(async move {
                use ksni::TrayMethods;
                match (Item {
                    adder: adder.clone(),
                    icon,
                })
                .spawn()
                .await
                {
                    Ok(handle) => {
                        let _ = adder.window(Message::Available(true));
                        let _ = stopped.await;
                        let _ =
                            tokio::time::timeout(Duration::from_secs(1), handle.shutdown()).await;
                    }
                    Err(e) => unavailable(&adder, &format_args!("{e:?}")),
                }
            });
        });
    match spawned {
        Ok(join) => Some(Tray {
            stop: Some(stop),
            join: Some(join),
        }),
        Err(e) => {
            unavailable(&adder, &e);
            None
        }
    }
}

#[cfg(target_os = "linux")]
impl Drop for Tray {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[cfg(unix)]
pub use utils::instance::{Claim, Instance, claim};
#[cfg(windows)]
pub type Instance = std::fs::File;

#[cfg(unix)]
pub fn attach(instance: &Instance, adder: Adder) {
    instance.on_show(move || {
        let _ = adder.window(Message::Show(None));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn started(tray: bool) -> (Window, mpsc::Receiver<()>) {
        let (end, ended) = mpsc::channel();
        let mut window = Window::default();
        assert_eq!(window.decide(Message::Start { end, tray }), Step::Nothing);
        (window, ended)
    }

    #[test]
    fn a_close_hides_the_window_only_while_the_tray_shows_the_icon() {
        let (mut window, _ended) = started(false);
        assert_eq!(window.decide(Message::Available(true)), Step::Nothing);
        assert_eq!(window.decide(Message::Close), Step::End);
        let (mut window, _ended) = started(true);
        assert_eq!(window.decide(Message::Close), Step::End);
        assert_eq!(window.decide(Message::Available(false)), Step::Nothing);
        assert_eq!(window.decide(Message::Close), Step::End);
        assert_eq!(window.decide(Message::Available(true)), Step::Nothing);
        assert_eq!(window.decide(Message::Close), Step::Hide);
        assert!(window.hidden);
        assert_eq!(
            window.decide(Message::Show(Some("token".into()))),
            Step::Show(Some("token".into()))
        );
        assert!(!window.hidden);
        assert_eq!(window.decide(Message::Quit), Step::End);
    }

    #[test]
    fn a_tray_that_leaves_brings_a_hidden_window_back() {
        let (mut window, _ended) = started(true);
        window.decide(Message::Available(true));
        assert_eq!(window.decide(Message::Close), Step::Hide);
        assert_eq!(window.decide(Message::Available(false)), Step::Show(None));
        assert_eq!(window.decide(Message::Available(false)), Step::Nothing);
        assert_eq!(window.decide(Message::Close), Step::End);
        window.decide(Message::Available(true));
        assert_eq!(window.decide(Message::Close), Step::Hide);
    }

    #[test]
    fn the_end_reaches_the_main_threads_wait_and_nothing_does_before_the_start() {
        let window = Window::default();
        window.end(None);
        let (window, ended) = started(false);
        window.end(None);
        assert!(ended.try_recv().is_ok());
    }

    #[test]
    fn the_logo_is_a_pixmap_of_at_most_32_by_32() {
        let icon = icon().expect("the logo decodes");
        assert!(icon.width > 0 && icon.width <= 32 && icon.height > 0 && icon.height <= 32);
        assert_eq!(icon.data.len(), (icon.width * icon.height * 4) as usize);
    }
}
