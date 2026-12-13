#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod app;
mod music;
mod providers;
mod tray;
mod ui;

use crate::{app::storage, music::audio_spectrum, ui::windowing};

use gpui_kit::{
    component::{Root, Theme, ThemeMode},
    *,
};

fn main() {
    #[cfg(windows)]
    let _instance = match storage::lock_instance() {
        Ok(Some(guard)) => Some(guard),
        Ok(None) => return,
        Err(err) => {
            log::warn!("CAPS: could not check for another instance: {err}");
            None
        }
    };
    let Ok(runtime) = tokio::runtime::Runtime::new() else {
        log::error!("CAPS: could not start its async runtime, exiting");
        return;
    };
    let _runtime_guard = runtime.enter();
    audio_spectrum::start_monitor();
    let (tray_handle, tray_commands) = match tray::start() {
        Some((tray, commands)) => (Some(tray), Some(commands)),
        None => (None, None),
    };
    gpui_kit::application()
        .with_assets(assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            gpui_kit::component::set_locale(&storage::load_state().settings.language);
            Theme::change(ThemeMode::Dark, None, cx);
            ui::input_theme(false, cx);
            // Prefer the platform's own UI face, in the order Windows itself
            // uses. `Arial` used to win this list by accident, which is why the
            // capsule rendered like a document instead of like the system.
            let available = cx.text_system().all_font_names();
            let family = [
                "Segoe UI Variable Text",
                "Segoe UI Variable Display",
                "Segoe UI Variable",
                "Segoe UI",
                "Microsoft YaHei UI",
                "MiSans",
                "Noto Sans",
                "Arial",
            ]
            .into_iter()
            .find(|name| available.iter().any(|font| font == name))
            .unwrap_or("Segoe UI");
            cx.global_mut::<Theme>().font_family = family.into();
            let options = windowing::options(cx);
            cx.spawn(async move |cx| {
                match cx
                    .open_window(options, |window, cx| {
                        window.set_window_title("CAPS");
                        // The popup is a rectangle whose visible shapes are smaller
                        // than its bounds. Its margins must carry real per-pixel alpha,
                        // or the rounded, antialiased edges would composite against an
                        // opaque plate instead of the desktop. (`windowing` hands the
                        // painted shape to the system as a window region as well, which
                        // is what keeps the non-client frame out of the picture.)
                        window.set_background_appearance(WindowBackgroundAppearance::Transparent);
                        windowing::install_mouse_handling(window);
                        let view = cx.new(|cx| app::Caps::new(window, cx));
                        cx.new(|cx| Root::new(view, window, cx).bg(rgba(0x00000000)))
                    })
                    .await
                {
                    Ok(window) => {
                        if let Some(mut commands) = tray_commands {
                            let window: AnyWindowHandle = window.into();
                            cx.spawn(async move |cx| {
                                let mut visible = true;
                                while let Some(command) = commands.recv().await {
                                    match command {
                                        tray::Command::Toggle => {
                                            visible = !visible;
                                            let _ = window.update(cx, |_, window, _| {
                                                tray::set_visible(window, visible);
                                            });
                                        }
                                        tray::Command::Quit => {
                                            cx.update(|app| app.quit());
                                        }
                                    }
                                }
                            })
                            .detach();
                        }
                    }
                    Err(err) => log::error!("CAPS: could not open its window: {err}"),
                }
            })
            .detach();
        });
    if let Some(tray) = tray_handle {
        tray.shutdown();
    }
    drop(_runtime_guard);
    runtime.shutdown_timeout(std::time::Duration::from_secs(2));
}
