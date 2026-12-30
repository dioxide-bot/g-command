//! Win32 System Tray menu and Ephemeral WebView2 Lifecycle manager.
//!
//! When minimizing or closing to tray (`destroyWebviewOnTray == true`), G-Command destroys
//! the `WebviewWindow` (`window.destroy()`) and trims the Rust process working set so
//! **0 `msedgewebview2.exe` processes** run in the background (~8-15 MB RAM while gaming).
//! Clicking the tray icon recreates the dashboard on demand with tight Chromium memory caps.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use gcommand_core::{HardwareBackend, ThermalMode};
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use crate::memory;
use crate::state::AppState;

const MENU_OPEN: &str = "tray_open";
const MENU_TOGGLE_GMODE: &str = "tray_toggle_gmode";
const MENU_BALANCED: &str = "tray_balanced";
const MENU_PERFORMANCE: &str = "tray_performance";
const MENU_FULL_SPEED: &str = "tray_full_speed";
const MENU_RESET_OC: &str = "tray_reset_oc";
const MENU_QUIT: &str = "tray_quit";

/// Build and register the G-Command system tray icon and context menu.
pub fn setup_tray(app: &AppHandle, state: Arc<AppState>) -> tauri::Result<()> {
    let open_item = MenuItem::with_id(app, MENU_OPEN, "Open G-Command", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let gmode_item = MenuItem::with_id(
        app,
        MENU_TOGGLE_GMODE,
        "Toggle G-Mode (Full Speed)",
        true,
        None::<&str>,
    )?;
    let balanced_item = MenuItem::with_id(app, MENU_BALANCED, "Balanced", true, None::<&str>)?;
    let perf_item = MenuItem::with_id(app, MENU_PERFORMANCE, "Performance", true, None::<&str>)?;
    let full_speed_item =
        MenuItem::with_id(app, MENU_FULL_SPEED, "Full Speed", true, None::<&str>)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let reset_oc_item = MenuItem::with_id(
        app,
        MENU_RESET_OC,
        "Reset GPU OC to Stock",
        true,
        None::<&str>,
    )?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, MENU_QUIT, "Quit", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &open_item,
            &sep1,
            &gmode_item,
            &balanced_item,
            &perf_item,
            &full_speed_item,
            &sep2,
            &reset_oc_item,
            &sep3,
            &quit_item,
        ],
    )?;

    let icon = Image::from_bytes(include_bytes!("../icons/32x32.png"))?;

    let state_for_menu = Arc::clone(&state);
    let state_for_click = Arc::clone(&state);

    TrayIconBuilder::with_id("g-command-tray")
        .icon(icon)
        .tooltip("G-Command — Dell G-Series Control Center")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app_handle, event| {
            handle_tray_menu_event(app_handle, &state_for_menu, event.id.as_ref());
        })
        .on_tray_icon_event(move |tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = show_or_create_main_window(tray.app_handle(), &state_for_click);
            }
        })
        .build(app)?;

    Ok(())
}

fn handle_tray_menu_event(app: &AppHandle, state: &Arc<AppState>, id: &str) {
    match id {
        MENU_OPEN => {
            let _ = show_or_create_main_window(app, state);
        }
        MENU_TOGGLE_GMODE => {
            state.notify_manual_override();
            let currently_on = state
                .backend
                .thermal()
                .read_telemetry()
                .map(|t| t.g_mode_active)
                .unwrap_or(false);
            let _ = state.backend.thermal().set_g_mode(!currently_on);
        }
        MENU_BALANCED => {
            state.notify_manual_override();
            let _ = state
                .backend
                .thermal()
                .set_thermal_mode(ThermalMode::Balanced);
        }
        MENU_PERFORMANCE => {
            state.notify_manual_override();
            let _ = state
                .backend
                .thermal()
                .set_thermal_mode(ThermalMode::BalancedPerformance);
        }
        MENU_FULL_SPEED => {
            state.notify_manual_override();
            let _ = state.backend.thermal().set_full_speed(true);
        }
        MENU_RESET_OC => {
            state.notify_manual_override();
            let _ = state.backend.reset_gpu_oc_safe();
        }
        MENU_QUIT => {
            state.safe_shutdown();
            app.exit(0);
        }
        _ => {}
    }
}

/// Show the existing `"main"` window or recreate it on demand with strict WebView2 memory caps.
pub fn show_or_create_main_window(app: &AppHandle, state: &Arc<AppState>) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window("main") {
        state.window_visible.store(true, Ordering::SeqCst);
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return Ok(());
    }

    let mut builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("G-Command")
        .inner_size(1180.0, 760.0)
        .min_inner_size(960.0, 640.0)
        .center()
        .resizable(true)
        .visible(true);

    #[cfg(windows)]
    {
        builder = builder
            .additional_browser_args(memory::WEBVIEW2_BROWSER_ARGS)
            .data_directory(memory::webview2_data_dir());
    }

    let window = builder.build()?;
    state.window_visible.store(true, Ordering::SeqCst);

    let win_clone = window.clone();
    let state_clone = Arc::clone(state);

    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            if state_clone.shutting_down.load(Ordering::SeqCst) {
                return;
            }
            let settings = state_clone.current_settings();
            if settings.minimize_to_tray_on_close {
                api.prevent_close();
                state_clone.window_visible.store(false, Ordering::SeqCst);
                if settings.destroy_webview_on_tray {
                    // Destroy WebView2 completely so 0 msedgewebview2.exe processes run while gaming.
                    let _ = win_clone.destroy();
                } else {
                    let _ = win_clone.hide();
                }
                memory::trim_working_set();
            } else {
                state_clone.safe_shutdown();
            }
        }
        WindowEvent::Destroyed => {
            state_clone.window_visible.store(false, Ordering::SeqCst);
            memory::trim_working_set();
        }
        _ => {}
    });

    Ok(())
}
