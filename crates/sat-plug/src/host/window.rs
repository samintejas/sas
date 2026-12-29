//! The window a plugin's editor sits in. It belongs to the host process, so
//! a plugin that breaks takes only its own window with it.
//!
//! Sizes are in the units plugins use: physical pixels, and points on macOS.

use std::time::Duration;

use winit::application::ApplicationHandler;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::platform::pump_events::EventLoopExtPumpEvents;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{WindowId, WindowLevel};

/// What happened to the window.
pub(crate) enum Event {
    /// Its close button was pressed.
    Closed,
    Resized(u32, u32),
    /// A key the plugin did not take.
    Key(String),
}

/// The window an editor is built in, as the platform names it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Parent {
    X11(u32),
    Win32(isize),
    Cocoa(*mut std::ffi::c_void),
}

/// The process's windows. The event loop starts with the first one, so a
/// host that never shows a window needs no display.
#[derive(Default)]
pub(crate) struct Windows {
    events: Option<EventLoop<()>>,
}

fn event_loop() -> Result<EventLoop<()>, String> {
    let mut b = EventLoop::builder();
    // plugins on Linux draw into X11 windows (Xwayland's under Wayland)
    #[cfg(target_os = "linux")]
    {
        use winit::platform::x11::EventLoopBuilderExtX11;
        if std::env::var_os("DISPLAY").is_none() {
            return Err("plugin windows need an X display (Xwayland)".into());
        }
        b.with_x11();
    }
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        b.with_activation_policy(ActivationPolicy::Accessory);
    }
    // winit panics where a system library is missing; that must not end the
    // plugin, which plays on without its window
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| b.build()));
    let el = built
        .map_err(|_| {
            if cfg!(target_os = "linux") {
                "a library is missing: install libxkbcommon-x11"
            } else {
                "no window system"
            }
        })?
        .map_err(|e| format!("no window system: {e}"))?;
    el.set_control_flow(ControlFlow::Poll);
    Ok(el)
}

struct Collect(Vec<Event>);

impl ApplicationHandler for Collect {
    fn resumed(&mut self, _: &ActiveEventLoop) {}

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, e: WindowEvent) {
        match e {
            WindowEvent::CloseRequested => self.0.push(Event::Closed),
            WindowEvent::Resized(s) if s.width > 0 && s.height > 0 => {
                self.0.push(Event::Resized(s.width, s.height));
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && !event.repeat
                    && event.logical_key == Key::Named(NamedKey::Space) =>
            {
                self.0.push(Event::Key("space".into()));
            }
            _ => {}
        }
    }
}

impl Windows {
    /// On Windows and macOS a plugin's timers run off the thread's event
    /// loop, window or not.
    pub(crate) fn ready(&mut self) {
        if cfg!(any(windows, target_os = "macos")) && self.events.is_none() {
            self.events = event_loop().ok();
        }
    }

    /// A new window, hidden until it has been fitted to the editor.
    #[allow(deprecated)] // made between pumps, where there is no active loop
    pub(crate) fn open(&mut self, title: &str) -> Result<Window, String> {
        if self.events.is_none() {
            self.events = Some(event_loop()?);
        }
        let Some(el) = &self.events else { return Err("no window system".into()) };
        let attrs = winit::window::Window::default_attributes()
            .with_title(title)
            .with_visible(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(winit::dpi::PhysicalSize::new(400, 300));
        let win = el.create_window(attrs).map_err(|e| format!("no window: {e}"))?;
        Ok(Window { win, size: (400, 300) })
    }

    /// Lets the window system work, and returns what happened.
    pub(crate) fn events(&mut self) -> Vec<Event> {
        let Some(el) = &mut self.events else { return Vec::new() };
        let mut c = Collect(Vec::new());
        let _ = el.pump_app_events(Some(Duration::ZERO), &mut c);
        // only the last size counts
        let last = c.0.iter().rposition(|e| matches!(e, Event::Resized(..)));
        let mut i = 0;
        c.0.retain(|e| {
            i += 1;
            !matches!(e, Event::Resized(..)) || Some(i - 1) == last
        });
        c.0
    }
}

/// An open window.
pub(crate) struct Window {
    win: winit::window::Window,
    size: (u32, u32),
}

impl Window {
    pub(crate) fn parent(&self) -> Result<Parent, String> {
        match self.win.window_handle().map_err(|e| e.to_string())?.as_raw() {
            // (a C long, which is not as long everywhere)
            #[allow(clippy::unnecessary_cast)]
            RawWindowHandle::Xlib(h) => Ok(Parent::X11(h.window as u32)),
            RawWindowHandle::Xcb(h) => Ok(Parent::X11(h.window.get())),
            RawWindowHandle::Win32(h) => Ok(Parent::Win32(h.hwnd.get())),
            RawWindowHandle::AppKit(h) => Ok(Parent::Cocoa(h.ns_view.as_ptr())),
            _ => Err("plugin windows are not supported on this window system".into()),
        }
    }

    pub(crate) fn scale(&self) -> f64 {
        self.win.scale_factor()
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        self.size
    }

    pub(crate) fn resize(&mut self, w: u32, h: u32) {
        self.size = (w.max(1), h.max(1));
        let _ = if cfg!(target_os = "macos") {
            self.win.request_inner_size(winit::dpi::LogicalSize::new(self.size.0, self.size.1))
        } else {
            self.win.request_inner_size(winit::dpi::PhysicalSize::new(self.size.0, self.size.1))
        };
    }

    /// Sizes the window to a new editor.
    pub(crate) fn fit(&mut self, w: u32, h: u32, resizable: bool) {
        // sized first: a window that may not change size ignores a request
        self.resize(w, h);
        self.win.set_resizable(resizable);
    }

    /// The window became `w` by `h` and the editor took `a` by `b`.
    pub(crate) fn took(&mut self, w: u32, h: u32, a: u32, b: u32) {
        self.size = (w, h);
        if (a, b) != (w, h) {
            self.resize(a, b);
        }
    }

    pub(crate) fn show(&self) {
        self.win.set_visible(true);
        self.win.focus_window();
    }

    pub(crate) fn raise(&self) {
        self.win.set_minimized(false);
        self.win.focus_window();
    }

    /// Above the app's window, or among the others.
    pub(crate) fn float(&self, on: bool) {
        self.win.set_window_level(if on { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal });
    }
}

/// Waits up to `most` for any of `fds` (file, flags: 1 read, 2 write, 4
/// error); returns those that are ready.
#[cfg(unix)]
pub(crate) fn poll_fds(fds: &[(i32, u32)], most: Duration) -> Vec<(i32, u32)> {
    let mut p: Vec<libc::pollfd> = fds
        .iter()
        .map(|&(fd, f)| {
            let read = if f & 1 != 0 { libc::POLLIN } else { 0 };
            let write = if f & 2 != 0 { libc::POLLOUT } else { 0 };
            libc::pollfd { fd, events: read | write, revents: 0 }
        })
        .collect();
    // SAFETY: a list of that many entries.
    let n = unsafe { libc::poll(p.as_mut_ptr(), p.len() as libc::nfds_t, most.as_millis() as i32) };
    if n < 0 {
        std::thread::sleep(most);
        return Vec::new();
    }
    p.iter()
        .filter(|p| p.revents != 0)
        .map(|p| {
            let has = |m: i16| p.revents & m != 0;
            let bad = has(libc::POLLERR) || has(libc::POLLHUP) || has(libc::POLLNVAL);
            (p.fd, has(libc::POLLIN) as u32 | (has(libc::POLLOUT) as u32) << 1 | (bad as u32) << 2)
        })
        .collect()
}

#[cfg(not(unix))]
pub(crate) fn poll_fds(_: &[(i32, u32)], most: Duration) -> Vec<(i32, u32)> {
    std::thread::sleep(most);
    Vec::new()
}
