//! System tray integration: puts CAPS in the notification area and lets the
//! user hide the capsule there instead of closing it.
//!
//! The tray icon lives on its own thread so that it can own a native message
//! loop. GPUI already owns the process's main loop, and the two must not share
//! a queue; a click in the notification area would otherwise sit behind a GPUI
//! frame until the pointer moved over the capsule again. The tray thread pumps
//! its own Windows messages and forwards user intent to the app through a
//! channel that GPUI polls on the main thread.

use std::time::Duration;

use gpui_kit::Window;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

#[cfg(target_os = "windows")]
mod windows;

/// What the tray asks the capsule to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Toggle,
    Quit,
}

/// Owns the tray thread and knows how to stop it when the app exits.
pub struct Tray {
    #[cfg(target_os = "windows")]
    thread: Option<std::thread::JoinHandle<()>>,
    #[cfg(target_os = "windows")]
    thread_id: u32,
}

/// Spawns the tray icon and returns a receiver for its commands.
///
/// Returns `None` when the platform has no tray support or the thread could not
/// be started; the app then simply runs without a tray icon.
pub fn start() -> Option<(Tray, UnboundedReceiver<Command>)> {
    #[cfg(target_os = "windows")]
    {
        let (commands_tx, commands_rx) = unbounded_channel();
        let (id_tx, id_rx) = std::sync::mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("caps-tray".into())
            .spawn(move || windows::run(commands_tx, id_tx))
            .ok()?;
        let thread_id = id_rx.recv_timeout(Duration::from_secs(2)).ok()?;
        Some((
            Tray {
                thread: Some(thread),
                thread_id,
            },
            commands_rx,
        ))
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = unbounded_channel::<Command>();
        None
    }
}

impl Tray {
    /// Asks the tray thread to leave its message loop and removes the icon.
    pub fn shutdown(mut self) {
        #[cfg(target_os = "windows")]
        if let Some(thread) = self.thread.take() {
            windows::post_quit(self.thread_id);
            // The tray thread can be inside the modal context-menu loop when
            // the app quits. Wait briefly for it to drop the icon, then detach;
            // the process is going away anyway.
            let deadline = std::time::Instant::now() + Duration::from_millis(1000);
            while !thread.is_finished() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

/// Shows or hides the capsule's native window.
#[cfg(target_os = "windows")]
pub fn set_visible(window: &Window, visible: bool) {
    windows::set_visible(window, visible);
}

/// Shows or hides the capsule's native window.
#[cfg(not(target_os = "windows"))]
pub fn set_visible(_window: &Window, _visible: bool) {}
