//! G-Command Tauri v2 desktop application entry point.
//!
//! Enforces single-instance execution, installs an emergency panic hook to revert GPU OC
//! to stock on unwind, sets up the Win32 system tray with ephemeral WebView2 lifecycle
//! (0 `msedgewebview2.exe` processes while minimized to tray), and starts the daemon.

pub mod autostart;
pub mod backend;
pub mod commands;
pub mod daemon;
pub mod memory;
pub mod state;
pub mod tray;

use std::sync::{Arc, OnceLock, Weak};

use tauri::RunEvent;

use crate::memory::SingleInstanceGuard;
use crate::state::AppState;

static PANIC_STATE: OnceLock<Weak<AppState>> = OnceLock::new();

fn install_panic_safety_hook(state: &Arc<AppState>) {
    let _ = PANIC_STATE.set(Arc::downgrade(state));
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(weak) = PANIC_STATE.get() {
            if let Some(app_state) = weak.upgrade() {
                app_state.safe_shutdown();
            }
        }
        prev_hook(info);
    }));
}

fn should_use_mock() -> bool {
    let env_mock = std::env::var("GCOMMAND_MOCK")
        .map(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes"))
        .unwrap_or(false);
    let arg_mock = std::env::args().any(|a| a == "--mock");
    env_mock || arg_mock
}

fn should_start_minimized() -> bool {
    std::env::args().any(|a| a == "--minimized" || a == "--tray")
}

/// Launch the G-Command Tauri v2 desktop application.
pub fn run() {
    let _instance_guard = match SingleInstanceGuard::acquire() {
        Ok(guard) => guard,
        Err(msg) => {
            eprintln!("G-Command: {msg}");
            return;
        }
    };

    let use_mock = should_use_mock();
    let start_minimized = should_start_minimized();

    let app_state = Arc::new(AppState::initialize(use_mock));
    install_panic_safety_hook(&app_state);

    let state_for_setup = Arc::clone(&app_state);
    let state_for_run = Arc::clone(&app_state);

    let app = tauri::Builder::default()
        .manage(Arc::clone(&app_state))
        .invoke_handler(tauri::generate_handler![
            commands::get_status,
            commands::get_telemetry,
            commands::set_thermal_mode,
            commands::set_g_mode,
            commands::set_fan_boost,
            commands::get_rgb_state,
            commands::apply_rgb,
            commands::identify_rgb_zones,
            commands::get_oc_state,
            commands::apply_gpu_oc,
            commands::confirm_gpu_oc,
            commands::reset_gpu_oc,
            commands::set_tcc_offset,
            commands::set_power_boost,
            commands::list_profiles,
            commands::save_profile,
            commands::delete_profile,
            commands::activate_profile,
            commands::export_diagnostics,
            commands::get_settings,
            commands::save_settings,
            commands::get_app_memory_mb,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            tray::setup_tray(&handle, Arc::clone(&state_for_setup))?;

            if start_minimized {
                memory::trim_working_set();
            } else {
                tray::show_or_create_main_window(&handle, &state_for_setup)?;
            }

            daemon::start_daemon(handle, Arc::clone(&state_for_setup));
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to build G-Command Tauri application");

    app.run(move |_app_handle, event| match event {
        RunEvent::ExitRequested { api, .. } => {
            // Keep background daemon + tray alive when the ephemeral WebView window is destroyed!
            if !state_for_run
                .shutting_down
                .load(std::sync::atomic::Ordering::SeqCst)
            {
                api.prevent_exit();
                memory::trim_working_set();
            } else {
                state_for_run.safe_shutdown();
            }
        }
        RunEvent::Exit => {
            state_for_run.safe_shutdown();
        }
        _ => {}
    });
}
