//! The emulator in a window of its own.

mod picture;
#[cfg(feature = "sound")]
mod sound;
#[cfg(not(feature = "sound"))]
mod sound {
    /// Stands in when built without sound.
    pub struct Sound;
    impl Sound {
        pub fn open() -> Result<Sound, String> {
            Err("built without sound".into())
        }
        pub fn push(&self, _: &[[i16; 2]]) {}
    }
}

use bb5_core::controls::{Key, CONTROLS};
use bb5_core::frontend::{describe, resume, switch_on, Pace, RESTARTED};
use bb5_core::{Machine, Stop};
use bb5_fw::Package;
use picture::{Picture, HEIGHT, WIDTH};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key as Pressed, NamedKey};
use winit::window::{Window, WindowId};

const USAGE: &str = "usage: bb5-desktop [FIRMWARE.zip] [--new]

Without a firmware file, drop one on the window. The phone is saved next to it as FIRMWARE.phone
when the window closes, and continues from there. --new ignores a saved phone and replaces it.

Keys: digits * # | arrows, Enter | Q and E soft keys | S send, Esc end (hold: off or on)
      Page up and down: volume | F fold | Ctrl+R restart | Ctrl+M sound off or on";

/// The firmware's key for a key on the keyboard.
fn control(key: &Pressed) -> Option<&'static str> {
    Some(match key {
        Pressed::Named(NamedKey::ArrowUp) => "up",
        Pressed::Named(NamedKey::ArrowDown) => "down",
        Pressed::Named(NamedKey::ArrowLeft) => "left",
        Pressed::Named(NamedKey::ArrowRight) => "right",
        Pressed::Named(NamedKey::Enter) => "select",
        Pressed::Named(NamedKey::Escape) => "end",
        Pressed::Named(NamedKey::PageUp) => "volume-up",
        Pressed::Named(NamedKey::PageDown) => "volume-down",
        Pressed::Character(c) => match c.to_lowercase().as_str() {
            "*" => "star",
            "#" => "hash",
            "q" => "left-soft",
            "e" => "right-soft",
            "s" => "send",
            "f" => "fold",
            digit => CONTROLS.iter().find(|c| c.name.len() == 1 && c.name == digit)?.name,
        },
        _ => return None,
    })
}

struct Phone {
    firmware: PathBuf,
    machine: Machine,
    pace: Pace,
    crashed: bool,
}

impl Phone {
    fn open(firmware: &Path, new: bool) -> Result<(Phone, String), String> {
        let zip = std::fs::read(firmware).map_err(|e| format!("{}: {e}", firmware.display()))?;
        let package = Package::from_zip(&zip).map_err(|e| e.to_string())?;
        let set = package.select(None).ok_or("this file holds no complete firmware")?;
        let flash = set.flash(64 << 20).map_err(|e| e.to_string())?;
        let mut note = String::new();
        let mut machine = Machine::new(flash.bytes.clone());
        let saved = std::fs::read(firmware.with_extension("phone")).ok().filter(|_| !new);
        let mut continued = false;
        if let Some(saved) = saved {
            match resume(&mut machine, &saved) {
                Ok(was_running) => {
                    continued = true;
                    if !was_running {
                        note = RESTARTED.into();
                    }
                }
                Err(e) => {
                    // Keep what could not be read; closing the window would replace it.
                    let aside = firmware.with_extension("unreadable.phone");
                    std::fs::rename(firmware.with_extension("phone"), &aside).map_err(|e| e.to_string())?;
                    note = format!("Saved phone not used ({e}); it is now {}", aside.display());
                    machine = Machine::new(flash.bytes);
                }
            }
        }
        if !continued {
            switch_on(&mut machine);
        }
        Ok((Phone { firmware: firmware.into(), machine, pace: Pace::default(), crashed: false }, note))
    }

    fn restart(&mut self) {
        self.machine.power_on();
        switch_on(&mut self.machine);
        self.crashed = false;
    }

    fn save(&self) -> Result<(), String> {
        // Going back to a crashed phone would be no use.
        if self.crashed {
            return Ok(());
        }
        // Written aside first, so that a full disk cannot spoil the old one.
        let (to, part) = (self.firmware.with_extension("phone"), self.firmware.with_extension("phone.part"));
        std::fs::write(&part, self.machine.save()).and_then(|()| std::fs::rename(&part, &to)).map_err(|e| format!("{}: {e}", to.display()))
    }
}

type Surface = softbuffer::Surface<Rc<Window>, Rc<Window>>;

struct App {
    open: Option<PathBuf>,
    new: bool,
    phone: Option<Phone>,
    window: Option<(Rc<Window>, Surface)>,
    picture: Picture,
    message: String,
    /// Keys held on the keyboard, and the one under the mouse.
    held: Vec<&'static str>,
    clicked: Option<&'static str>,
    mouse: (f64, f64),
    ctrl: bool,
    sound: Option<sound::Sound>,
    began: Instant,
}

impl App {
    fn open(&mut self, firmware: &Path, new: bool) {
        self.close();
        match Phone::open(firmware, new) {
            Ok((phone, note)) => {
                self.phone = Some(phone);
                self.message = note;
            }
            Err(e) => self.message = e,
        }
    }

    fn close(&mut self) {
        if let Some(Err(e)) = self.phone.take().map(|p| p.save()) {
            eprintln!("bb5-desktop: the phone was not saved: {e}");
        }
    }

    fn press(&mut self, name: &'static str, down: bool) {
        if let (Some(phone), Some(key)) = (&mut self.phone, Key::parse(name)) {
            key.set(&mut phone.machine, down);
        }
    }

    fn key(&mut self, name: &'static str, down: bool) {
        if self.held.contains(&name) != down {
            self.held.retain(|&h| h != name);
            if down {
                self.held.push(name);
            }
            self.press(name, down);
        }
    }

    fn click(&mut self, down: bool) {
        if let Some(name) = self.clicked.take() {
            self.press(name, false);
        }
        if let (true, Some((window, _))) = (down, &self.window) {
            let size = window.inner_size();
            self.clicked = picture::hit(self.mouse, (size.width, size.height));
            if let Some(name) = self.clicked {
                self.press(name, true);
            }
        }
    }

    fn release_all(&mut self) {
        self.click(false);
        for name in std::mem::take(&mut self.held) {
            self.press(name, false);
        }
    }

    fn draw(&mut self) -> Result<(), softbuffer::SoftBufferError> {
        let Some((window, surface)) = &mut self.window else { return Ok(()) };
        let size = window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return Ok(()) };
        surface.resize(w, h)?;
        let mut buffer = surface.buffer_mut()?;
        self.picture.show(&mut buffer, (size.width, size.height));
        buffer.present()
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        let size = LogicalSize::new(WIDTH as f64 * 1.5, HEIGHT as f64 * 1.5);
        let attributes = Window::default_attributes().with_title("Nokia 6555").with_inner_size(size);
        let made = events.create_window(attributes).map_err(|e| e.to_string()).and_then(|w| {
            let window = Rc::new(w);
            let context = softbuffer::Context::new(window.clone()).map_err(|e| e.to_string())?;
            let surface = Surface::new(&context, window.clone()).map_err(|e| e.to_string())?;
            Ok((window, surface))
        });
        match made {
            Ok(window) => self.window = Some(window),
            Err(e) => {
                eprintln!("bb5-desktop: no window: {e}");
                events.exit();
            }
        }
        if let Some(firmware) = self.open.take() {
            let new = self.new;
            self.open(&firmware, new);
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::DroppedFile(file) => self.open(&file, false),
            WindowEvent::ModifiersChanged(m) => self.ctrl = m.state().control_key(),
            WindowEvent::KeyboardInput { event, .. } => {
                let down = event.state == ElementState::Pressed;
                if self.ctrl && down && event.logical_key == Pressed::Character("m".into()) {
                    if !event.repeat {
                        self.sound = if self.sound.is_some() { None } else { open_sound() };
                    }
                } else if self.ctrl && down {
                    if matches!(&event.logical_key, Pressed::Character(c) if c.as_str() == "r") && !event.repeat {
                        self.release_all();
                        self.message.clear();
                        if let Some(phone) = &mut self.phone {
                            phone.restart();
                        }
                    }
                } else if let Some(name) = control(&event.logical_key) {
                    self.key(name, down);
                }
            }
            WindowEvent::CursorMoved { position, .. } => self.mouse = (position.x, position.y),
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => self.click(state == ElementState::Pressed),
            // A key let go while the window has no focus would stay down.
            WindowEvent::Focused(false) => self.release_all(),
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.draw() {
                    eprintln!("bb5-desktop: cannot draw: {e}");
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let mut message = &self.message;
        let stopped;
        if let Some(phone) = &mut self.phone {
            if !phone.crashed {
                let began = self.began;
                let stop = phone.pace.run(&mut phone.machine, 12.0, || began.elapsed().as_secs_f64() * 1000.0);
                phone.crashed = !matches!(stop, Stop::Budget | Stop::PowerOff);
                // Collected for the command line's reports only; they would grow without end here.
                phone.machine.soc.dsp.log.clear();
                let heard = phone.machine.soc.take_sound();
                if let Some(sound) = &self.sound {
                    sound.push(&heard);
                }
                phone.machine.soc.trace.messages.clear();
                if let Some(text) = describe(stop) {
                    stopped = text;
                    self.message.clone_from(&stopped);
                    message = &stopped;
                } else if self.message.starts_with("The phone is off") {
                    self.message.clear();
                    message = &self.message;
                }
            }
        } else if message.is_empty() {
            self.message = "Drop a firmware zip here.".into();
            message = &self.message;
        }
        let pressed = self.held.iter().copied().chain(self.clicked).collect();
        if self.picture.update(self.phone.as_ref().map(|p| &p.machine), message, pressed) {
            if let Some((window, _)) = &self.window {
                window.request_redraw();
            }
        }
        events.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(2)));
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.close();
    }
}

fn open_sound() -> Option<sound::Sound> {
    sound::Sound::open().map_err(|e| eprintln!("bb5-desktop: no sound: {e}")).ok()
}

fn main() {
    let (mut open, mut new) = (None, false);
    for arg in std::env::args_os().skip(1) {
        match arg.to_str() {
            Some("--new") => new = true,
            Some(a) if a.starts_with('-') => {
                println!("{USAGE}");
                std::process::exit((a != "--help" && a != "-h") as i32);
            }
            _ => open = Some(PathBuf::from(arg)),
        }
    }
    let mut app = App {
        open,
        new,
        phone: None,
        window: None,
        picture: Picture::default(),
        message: String::new(),
        held: Vec::new(),
        clicked: None,
        mouse: (0.0, 0.0),
        ctrl: false,
        sound: open_sound(),
        began: Instant::now(),
    };
    if let Err(e) = EventLoop::new().and_then(|events| events.run_app(&mut app)) {
        eprintln!("bb5-desktop: {e}");
        std::process::exit(1);
    }
}
