//! Windows implementation of the tray icon and its message pump.

use std::ffi::c_void;
use std::sync::mpsc::SyncSender;

use gpui_kit::Window;
use tokio::sync::mpsc::UnboundedSender;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

use super::Command;

type Hwnd = *mut c_void;

const WM_QUIT: u32 = 0x0012;
const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;

#[repr(C)]
#[derive(Default, Copy, Clone)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt: Point,
    lprivate: u32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn PostThreadMessageW(thread: u32, msg: u32, wparam: usize, lparam: isize) -> i32;
    fn ShowWindowAsync(hwnd: Hwnd, cmd: i32) -> i32;
    fn SetForegroundWindow(hwnd: Hwnd) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
}

pub(super) fn post_quit(thread_id: u32) {
    unsafe {
        PostThreadMessageW(thread_id, WM_QUIT, 0, 0);
    }
}

pub(super) fn set_visible(window: &Window, visible: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let hwnd = handle.hwnd.get() as Hwnd;
    unsafe {
        ShowWindowAsync(hwnd, if visible { SW_SHOW } else { SW_HIDE });
        if visible {
            SetForegroundWindow(hwnd);
        }
    }
}

pub(super) fn run(commands: UnboundedSender<Command>, thread_id_tx: SyncSender<u32>) {
    let thread_id = unsafe { GetCurrentThreadId() };
    let _ = thread_id_tx.send(thread_id);

    let icon = match Icon::from_resource(1, Some((32, 32))) {
        Ok(icon) => icon,
        Err(err) => {
            log::error!("CAPS: could not load the tray icon resource: {err}");
            return;
        }
    };

    let menu = Menu::new();
    let toggle = MenuItem::with_id("toggle", "Show/Hide CAPS", true, None);
    let quit = MenuItem::with_id("quit", "Quit CAPS", true, None);
    let _ = menu.append(&toggle);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&quit);

    let tray_events = commands.clone();
    TrayIconEvent::set_event_handler(Some(move |event| match event {
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Down,
            ..
        } => {
            let _ = tray_events.send(Command::Toggle);
        }
        _ => {}
    }));

    let menu_events = commands;
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(
        move |event: MenuEvent| match event.id().as_ref() {
            "toggle" => {
                let _ = menu_events.send(Command::Toggle);
            }
            "quit" => {
                let _ = menu_events.send(Command::Quit);
            }
            _ => {}
        },
    )));

    let tray = match TrayIconBuilder::new()
        .with_icon(icon)
        .with_tooltip("CAPS")
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()
    {
        Ok(tray) => tray,
        Err(err) => {
            log::error!("CAPS: could not create the tray icon: {err}");
            return;
        }
    };

    let mut msg = Msg {
        hwnd: std::ptr::null_mut(),
        message: 0,
        wparam: 0,
        lparam: 0,
        time: 0,
        pt: Point::default(),
        lprivate: 0,
    };
    loop {
        let result = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
        if result == -1 {
            log::error!(
                "CAPS: tray message loop failed: {}",
                std::io::Error::last_os_error()
            );
            break;
        }
        if result == 0 {
            break;
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // Dropping the tray icon removes it from the notification area.
    drop(tray);
}
