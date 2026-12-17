mod controller;
mod i18n;
mod profile;
mod tray;
mod ui;
mod virtual_pad;

use controller::ControllerModel;
use eframe::egui;
use std::{
    path::PathBuf,
    sync::{atomic::AtomicBool, mpsc, Arc, RwLock},
};

fn main() -> eframe::Result<()> {
    let mut screenshot = None;
    let mut self_test = None;
    let mut demo_model = None;
    let mut start_minimized = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--screenshot" => screenshot = args.next().map(PathBuf::from),
            "--self-test" => self_test = args.next().map(PathBuf::from),
            "--demo-controller" => {
                demo_model = match args.next().as_deref() {
                    Some("ds4") => Some(ControllerModel::DualShock4),
                    Some("dualsense") => Some(ControllerModel::DualSense),
                    _ => None,
                }
            }
            "--minimized" => start_minimized = true,
            _ => {}
        }
    }

    let tray_path = tray::preference_path();
    let tray_preferences = tray_path
        .as_deref()
        .map(|path| tray::load_preferences(path))
        .unwrap_or_default();
    start_minimized |= tray_preferences.start_minimized;
    // winit's Wayland backend cannot hide a mapped window, report native
    // minimization, or unminimize it. Prefer XWayland when available so the
    // tray hide/restore commands work in a Wayland desktop session.
    #[cfg(target_os = "linux")]
    let wayland_display = std::env::var_os("WAYLAND_DISPLAY");
    #[cfg(target_os = "linux")]
    let wayland_socket = std::env::var_os("WAYLAND_SOCKET");
    #[cfg(target_os = "linux")]
    let force_xwayland = (wayland_display.is_some() || wayland_socket.is_some())
        && std::env::var_os("DISPLAY").is_some();
    #[cfg(not(target_os = "linux"))]
    let force_xwayland = false;
    #[cfg(target_os = "linux")]
    if force_xwayland {
        std::env::remove_var("WAYLAND_DISPLAY");
        std::env::remove_var("WAYLAND_SOCKET");
    }
    let (tx, rx) = mpsc::channel();
    let active_profile = Arc::new(RwLock::new(profile::Profile::default()));
    let rumble_test_requested = Arc::new(AtomicBool::new(false));
    let demo_mode_enabled = Arc::new(AtomicBool::new(demo_model.is_some()));
    let shutdown_requested = Arc::new(AtomicBool::new(false));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1240.0, 820.0])
            .with_min_inner_size([960.0, 680.0])
            .with_active(screenshot.is_none() && self_test.is_none())
            .with_visible(!start_minimized),
        ..Default::default()
    };
    eframe::run_native(
        "DualPad · controles Linux",
        options,
        Box::new(move |cc| {
            // The Wayland variables only need to be absent while winit chooses
            // XWayland. Restore them before GTK and the HID monitor initialize.
            #[cfg(target_os = "linux")]
            if force_xwayland {
                if let Some(value) = wayland_display.clone() {
                    std::env::set_var("WAYLAND_DISPLAY", value);
                }
                if let Some(value) = wayland_socket.clone() {
                    std::env::set_var("WAYLAND_SOCKET", value);
                }
            }
            let monitor_thread = controller::start_monitor(
                tx,
                active_profile.clone(),
                rumble_test_requested.clone(),
                demo_mode_enabled.clone(),
                shutdown_requested.clone(),
            );
            Ok(Box::new(ui::ControlApp::new(
                cc,
                rx,
                active_profile,
                rumble_test_requested,
                shutdown_requested,
                demo_mode_enabled,
                demo_model,
                tray_preferences,
                start_minimized,
                tray_path,
                monitor_thread,
                screenshot,
                self_test,
            )))
        }),
    )
}
