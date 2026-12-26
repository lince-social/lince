use super::{
    AcquiredTarget, ClipboardEvent, CursorUpdate, Host, HostEvent, OutputDesc, PresentInfo,
};
use crate::gpu::swapchain::Swapchain;
use crate::gpu::target::TargetFormat;
use crate::gpu::wsi::NativeWindow;
use crate::gpu::{Gpu, GpuError, GpuResult};
use crate::scene::damage::Region;
use crate::stage::{PointerCtl, TouchPhase};
use crate::time::{NS_PER_SEC, Ns, now_ns};
use ash::vk;
use lince_wire::Mods;
use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, OnceLock, mpsc};
use std::thread;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, NamedKey, PhysicalKey};
use winit::window::{Fullscreen, Window, WindowId};

#[derive(Debug)]
enum Command {
    Cursor(Option<lince_wire::CursorShape>),
    Exit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Metrics {
    size: PhysicalSize<u32>,
    scale: f32,
    period: Ns,
}

impl Metrics {
    fn of(window: &Window) -> Self {
        Self {
            size: window.inner_size(),
            scale: window.scale_factor() as f32,
            period: window
                .current_monitor()
                .and_then(|m| m.refresh_rate_millihertz())
                .filter(|hz| *hz != 0)
                .map_or(NS_PER_SEC / 60, |hz| 1000 * NS_PER_SEC / u64::from(hz)),
        }
    }
}

#[derive(Debug)]
enum Event {
    Input(HostEvent),
    Change(Metrics),
    Focus,
    Redraw,
}

#[derive(Debug)]
pub struct Connection {
    native: NativeWindow,
    metrics: Metrics,
    stage: Arc<OnceLock<thread::Thread>>,
    events: mpsc::Receiver<Event>,
    commands: EventLoopProxy<Command>,
}

struct App {
    size: (u32, u32),
    fullscreen: bool,
    window: Option<Arc<Window>>,
    start: Option<mpsc::Sender<io::Result<(NativeWindow, Metrics)>>>,
    stage: Arc<OnceLock<thread::Thread>>,
    events: mpsc::Sender<Event>,
    pointer: [f64; 2],
    composing: bool,
}

impl App {
    fn send(&self, event: Event) {
        if self.events.send(event).is_ok()
            && let Some(stage) = self.stage.get()
        {
            stage.unpark();
        }
    }

    fn input(&self, event: HostEvent) {
        self.send(Event::Input(event));
    }

    fn point(&self, kind: PointerCtl) {
        self.input(HostEvent::Pointer {
            output: 0,
            kind,
            pos: self.pointer,
            t_dev: now_ns(),
        });
    }

    fn key(&self, code: u32, symbol: u32, pressed: bool, repeat: bool, text: Option<char>) {
        self.input(HostEvent::NativeKey {
            code,
            symbol,
            pressed,
            repeat,
            text,
            t_dev: now_ns(),
        });
    }

    fn commit(&self, text: &str) {
        for c in text.chars().filter(|c| !c.is_control()) {
            self.key(c as u32, c as u32, true, false, Some(c));
            self.key(c as u32, c as u32, false, false, None);
        }
    }
}

fn keysym(key: &Key) -> u32 {
    use NamedKey::*;
    match key {
        Key::Character(s) => s.chars().next().map_or(0, |c| c as u32),
        Key::Named(k) => match k {
            Escape => 0xff1b,
            Enter => 0xff0d,
            Tab => 0xff09,
            Backspace => 0xff08,
            Delete => 0xffff,
            Insert => 0xff63,
            Home => 0xff50,
            End => 0xff57,
            ArrowLeft => 0xff51,
            ArrowUp => 0xff52,
            ArrowRight => 0xff53,
            ArrowDown => 0xff54,
            PageUp => 0xff55,
            PageDown => 0xff56,
            Space => 32,
            Shift => 0xffe1,
            Control => 0xffe3,
            Alt => 0xffe9,
            Super | Meta => 0xffeb,
            F1 => 0xffbe,
            F2 => 0xffbf,
            F3 => 0xffc0,
            F4 => 0xffc1,
            F5 => 0xffc2,
            F6 => 0xffc3,
            F7 => 0xffc4,
            F8 => 0xffc5,
            F9 => 0xffc6,
            F10 => 0xffc7,
            F11 => 0xffc8,
            F12 => 0xffc9,
            _ => 0,
        },
        _ => 0,
    }
}

impl ApplicationHandler<Command> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        let Some(tx) = self.start.take() else { return };
        let attrs = Window::default_attributes()
            .with_title("Lince")
            .with_inner_size(PhysicalSize::new(self.size.0, self.size.1))
            .with_fullscreen(self.fullscreen.then_some(Fullscreen::Borderless(None)));
        let result = el
            .create_window(attrs)
            .map_err(io::Error::other)
            .and_then(|w| {
                let window = Arc::new(w);
                window.set_ime_allowed(true);
                let metrics = Metrics::of(&window);
                let native = NativeWindow::new(window.clone()).map_err(io::Error::other)?;
                self.window = Some(window);
                Ok((native, metrics))
            });
        let _ = tx.send(result);
    }

    fn user_event(&mut self, el: &ActiveEventLoop, event: Command) {
        match event {
            Command::Exit => el.exit(),
            Command::Cursor(shape) => {
                if let Some(window) = &self.window {
                    window.set_cursor_visible(shape.is_some());
                    if let Some(shape) = shape {
                        window.set_cursor(cursor_icon(shape));
                    }
                }
            }
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => self.input(HostEvent::Close),
            WindowEvent::Resized(_)
            | WindowEvent::ScaleFactorChanged { .. }
            | WindowEvent::Moved(_) => {
                if let Some(w) = &self.window {
                    self.send(Event::Change(Metrics::of(w)));
                }
            }
            WindowEvent::RedrawRequested => self.send(Event::Redraw),
            WindowEvent::Occluded(hidden) => self.input(HostEvent::Presentable {
                output: 0,
                presentable: !hidden,
            }),
            WindowEvent::Focused(true) => self.send(Event::Focus),
            WindowEvent::Focused(false) => {
                self.composing = false;
                self.input(HostEvent::KeyboardLeft);
                self.input(HostEvent::Modifiers { masks: [0; 4] });
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = [position.x, position.y];
                self.point(PointerCtl::Motion);
            }
            WindowEvent::CursorLeft { .. } => self.point(PointerCtl::Leave),
            WindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    MouseButton::Left => 0x110,
                    MouseButton::Right => 0x111,
                    MouseButton::Middle => 0x112,
                    MouseButton::Back => 0x113,
                    MouseButton::Forward => 0x114,
                    _ => return,
                };
                self.point(if state.is_pressed() {
                    PointerCtl::Press { button }
                } else {
                    PointerCtl::Release { button }
                });
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(x, y) => [-x, -y],
                    MouseScrollDelta::PixelDelta(p) => [-p.x as f32 / 40., -p.y as f32 / 40.],
                };
                self.point(PointerCtl::Wheel { steps });
            }
            WindowEvent::ModifiersChanged(m) => {
                let s = m.state();
                let mut mask = 0;
                if s.shift_key() {
                    mask |= Mods::SHIFT;
                }
                if s.control_key() || cfg!(target_os = "macos") && s.super_key() {
                    mask |= Mods::CTRL;
                }
                if s.alt_key() {
                    mask |= Mods::ALT;
                }
                if s.super_key() && !cfg!(target_os = "macos") {
                    mask |= Mods::SUPER;
                }
                self.input(HostEvent::Modifiers {
                    masks: [mask, 0, 0, 0],
                });
            }
            WindowEvent::Ime(Ime::Preedit(s, _)) => self.composing = !s.is_empty(),
            WindowEvent::Ime(Ime::Disabled) => self.composing = false,
            WindowEvent::Ime(Ime::Commit(s)) => {
                self.composing = false;
                self.commit(&s);
            }
            WindowEvent::KeyboardInput { event, .. } if !self.composing => {
                let symbol = keysym(&event.logical_key);
                let code = match event.physical_key {
                    PhysicalKey::Code(c) => 0x1000000 + c as u32,
                    _ => symbol,
                };
                let pressed = event.state.is_pressed();
                let text = event
                    .text
                    .as_deref()
                    .filter(|_| pressed)
                    .and_then(|s| s.chars().next())
                    .filter(|c| !c.is_control());
                self.key(code, symbol, pressed, event.repeat, text);
            }
            WindowEvent::Touch(t) => {
                let phase = match t.phase {
                    winit::event::TouchPhase::Started => TouchPhase::Down,
                    winit::event::TouchPhase::Moved => TouchPhase::Motion,
                    winit::event::TouchPhase::Ended => TouchPhase::Up,
                    winit::event::TouchPhase::Cancelled => TouchPhase::Cancel,
                };
                self.input(HostEvent::Touch {
                    output: 0,
                    id: t.id as u32,
                    phase,
                    pos: [t.location.x, t.location.y],
                    t_dev: now_ns(),
                });
                self.input(HostEvent::TouchFrame);
            }
            _ => {}
        }
    }
}

struct Exit(EventLoopProxy<Command>);

impl Drop for Exit {
    fn drop(&mut self) {
        let _ = self.0.send_event(Command::Exit);
    }
}

pub fn run<T: Send>(
    size: (u32, u32),
    fullscreen: bool,
    f: impl FnOnce(Connection) -> io::Result<T> + Send,
) -> io::Result<T> {
    let el = EventLoop::<Command>::with_user_event()
        .build()
        .map_err(io::Error::other)?;
    let commands = el.create_proxy();
    let (tx, rx) = mpsc::channel();
    let (start, ready) = mpsc::channel();
    let stage = Arc::new(OnceLock::new());
    let mut app = App {
        size,
        fullscreen,
        window: None,
        start: Some(start),
        stage: stage.clone(),
        events: tx,
        pointer: [0.; 2],
        composing: false,
    };
    thread::scope(|scope| {
        let join = thread::Builder::new()
            .name("interface".into())
            .stack_size(32 << 20)
            .spawn_scoped(scope, move || {
                let _exit = Exit(commands.clone());
                let (native, metrics) = ready.recv().map_err(io::Error::other)??;
                f(Connection {
                    native,
                    metrics,
                    stage,
                    events: rx,
                    commands,
                })
            })?;
        let result = el.run_app(&mut app);
        app.input(HostEvent::Close);
        app.start.take();
        let output = join
            .join()
            .map_err(|_| io::Error::other("interface thread panicked"))?;
        result.map_err(io::Error::other)?;
        output
    })
}
fn cursor_icon(shape: lince_wire::CursorShape) -> winit::window::CursorIcon {
    use lince_wire::CursorShape as S;
    use winit::window::CursorIcon as I;
    match shape {
        S::Pointer => I::Pointer,
        S::Text => I::Text,
        S::Move => I::Move,
        S::Grab => I::Grab,
        S::Grabbing => I::Grabbing,
        S::Crosshair => I::Crosshair,
        S::NotAllowed => I::NotAllowed,
        S::Wait => I::Wait,
        S::ResizeN => I::NResize,
        S::ResizeS => I::SResize,
        S::ResizeE => I::EResize,
        S::ResizeW => I::WResize,
        S::ResizeNe => I::NeResize,
        S::ResizeNw => I::NwResize,
        S::ResizeSe => I::SeResize,
        S::ResizeSw => I::SwResize,
        _ => I::Default,
    }
}

#[derive(Debug)]
pub struct NativeHost {
    gpu: Gpu,
    swapchain: Swapchain,
    metrics: Metrics,
    desc: OutputDesc,
    events: mpsc::Receiver<Event>,
    commands: EventLoopProxy<Command>,
    clipboard: VecDeque<ClipboardEvent>,
    frame: u64,
    images: Vec<u64>,
    submitted: Option<u64>,
    pending: Option<HostEvent>,
    resize: bool,
    lost: bool,
    retry_at: Option<Ns>,
}

impl NativeHost {
    pub fn new(gpu: &Gpu, connection: Connection) -> GpuResult<Self> {
        let Connection {
            native,
            metrics,
            stage,
            events,
            commands,
        } = connection;
        let _ = stage.set(thread::current());
        let sc = Swapchain::new(
            gpu,
            native,
            metrics.size.width.max(1),
            metrics.size.height.max(1),
        )?;
        let info = sc.info();
        let desc = OutputDesc {
            name: "window0".into(),
            width: info.width,
            height: info.height,
            period_ns: metrics.period,
            scale: metrics.scale,
            phase: None,
            present_latency_ns: 0,
            needs_present_wait: true,
            reports_presentation: false,
            shows_at_once_when_idle: true,
        };
        let mut host = Self {
            gpu: gpu.clone(),
            swapchain: sc,
            metrics,
            desc,
            events,
            commands,
            clipboard: VecDeque::new(),
            frame: 0,
            images: vec![0; info.images as usize],
            submitted: None,
            pending: None,
            resize: false,
            lost: false,
            retry_at: None,
        };
        host.focus();
        Ok(host)
    }

    fn focus(&mut self) {
        self.clipboard.push_back(ClipboardEvent::Selection(
            crate::shell::clipboard::TEXT_MIMES
                .iter()
                .map(|m| Box::from(*m))
                .collect(),
        ));
    }

    fn failed(&mut self, error: GpuError) {
        if matches!(error, GpuError::Vk(vk::Result::ERROR_OUT_OF_DATE_KHR, _)) {
            self.resize = true;
            self.retry_at = Some(now_ns() + self.metrics.period);
        } else {
            eprintln!("Lince presentation failed: {error}");
            self.lost = true;
        }
    }

    fn recreate(&mut self, events: &mut Vec<HostEvent>) {
        let size = self.metrics.size;
        if size.width == 0 || size.height == 0 {
            events.push(HostEvent::Presentable {
                output: 0,
                presentable: false,
            });
            self.resize = false;
            self.retry_at = None;
            return;
        }
        if let Err(e) = self
            .gpu
            .wait_idle()
            .and_then(|_| self.swapchain.create(size.width, size.height))
        {
            self.failed(e);
            return;
        }
        let info = self.swapchain.info();
        self.images = vec![0; info.images as usize];
        self.desc.width = info.width;
        self.desc.height = info.height;
        self.resize = false;
        self.retry_at = None;
        events.push(HostEvent::Presentable {
            output: 0,
            presentable: true,
        });
        events.push(HostEvent::OutputChanged { output: 0 });
        events.push(HostEvent::Resized {
            output: 0,
            width: info.width,
            height: info.height,
        });
    }
}

impl Host for NativeHost {
    fn outputs(&self) -> &[OutputDesc] {
        std::slice::from_ref(&self.desc)
    }

    fn target_formats(&self) -> Vec<TargetFormat> {
        vec![self.swapchain.info().format]
    }

    fn acquire(&mut self, _: usize) -> Option<AcquiredTarget> {
        if self.resize || self.lost || self.metrics.size.width == 0 || self.metrics.size.height == 0
        {
            return None;
        }
        match self.swapchain.acquire(self.desc.period_ns) {
            Ok(Some((mut image, wait))) => {
                let last = self.images[image.index as usize];
                if last != 0 {
                    image.age = (self.frame + 1 - last).try_into().unwrap_or(0);
                }
                Some(AcquiredTarget {
                    image,
                    wait: Some(wait),
                })
            }
            Ok(None) => {
                self.retry_at = Some(now_ns() + 1_000_000);
                None
            }
            Err(e) => {
                self.failed(e);
                None
            }
        }
    }

    fn present(&mut self, output: usize, frame: PresentInfo, damage: &Region, _: CursorUpdate) {
        let Some(wait) = frame.present_wait else {
            self.lost = true;
            return;
        };
        let serial = frame.serial;
        let index = frame.target.index;
        let (rects, count) = damage.scissors(crate::geom::IRect::from_size(
            frame.target.width,
            frame.target.height,
        ));
        let rects = if damage.is_full() {
            &[][..]
        } else {
            &rects[..count]
        };
        match self.swapchain.present(index, wait, rects) {
            Ok(()) => {
                self.frame += 1;
                self.images[index as usize] = self.frame;
                self.submitted = Some(serial);
            }
            Err(e) => {
                self.failed(e);
                self.pending = Some(HostEvent::Discarded { output, serial });
            }
        }
    }

    fn frame_completed(&mut self, output: usize, serial: u64, ts: Ns) {
        if self.submitted == Some(serial) {
            self.submitted = None;
            self.pending = Some(HostEvent::Flip { output, serial, ts });
        }
    }

    fn poll(&mut self, now: Ns, events: &mut Vec<HostEvent>) {
        events.extend(self.pending.take());
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Input(e) => events.push(e),
                Event::Focus => self.focus(),
                Event::Change(m) if m != self.metrics => {
                    self.resize |= self.metrics.size != m.size;
                    self.retry_at = None;
                    self.metrics = m;
                    self.desc.period_ns = m.period;
                    self.desc.scale = m.scale;
                    events.push(HostEvent::OutputChanged { output: 0 });
                }
                Event::Change(_) => {}
                Event::Redraw => events.push(HostEvent::TargetReady { output: 0 }),
            }
        }
        if self.retry_at.is_some_and(|at| at <= now) {
            self.retry_at = None;
            events.push(HostEvent::TargetReady { output: 0 });
        }
        if self.resize && self.retry_at.is_none() {
            self.recreate(events);
        }
    }

    fn wants_poll(&self) -> bool {
        self.pending.is_some() || !self.clipboard.is_empty() || self.lost
    }
    fn wake_deadline(&self) -> Option<Ns> {
        self.retry_at
    }
    fn disconnected(&self) -> bool {
        self.lost
    }
    fn set_cursor_shape(&mut self, _: usize, shape: Option<lince_wire::CursorShape>) {
        let _ = self.commands.send_event(Command::Cursor(shape));
    }
    fn clipboard_event(&mut self) -> Option<ClipboardEvent> {
        self.clipboard.pop_front()
    }
    fn set_clipboard_text(&mut self, text: &str) {
        let _ = arboard::Clipboard::new().and_then(|mut cb| cb.set_text(text));
    }
    fn read_clipboard(&mut self, ticket: u64, _: &str) -> bool {
        let data = arboard::Clipboard::new()
            .and_then(|mut cb| cb.get_text())
            .ok()
            .filter(|s| s.len() <= crate::shell::clipboard::PASTE_LIMIT)
            .map(|s| Arc::from(s.into_bytes()));
        self.clipboard
            .push_back(ClipboardEvent::Read { ticket, data });
        true
    }
}
