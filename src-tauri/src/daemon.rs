//! Lightweight background daemon thread (0 async runtime overhead, bounded memory):
//! - Every 1s: 15-second OC confirmation timeout check, AC->DC battery OC guard,
//!   and ThermalGuard sustained overheat auto-revert.
//! - Active UI window: emits `telemetry://update` at `poll_interval_active_ms` (default 1s).
//! - Minimized to tray: drops telemetry polling to `poll_interval_tray_ms` (default 4s)
//!   with zero IPC serialization while no WebView exists.
//! - Every 2s: `ProfileEngine` Valorant / CS2 auto-switch tick emitting `profile://switched`.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use gcommand_core::{
    current_timestamp_ms, HardwareBackend, OcPollResult, SafetyAlert, SafetyAlertKind,
    ThermalGuardAction,
};
use gcommand_profiles::ProfileTransition;
use tauri::{AppHandle, Emitter};

use crate::commands::ProfileSwitchedEvent;
use crate::state::AppState;

/// Spawn the single background daemon OS thread.
pub fn start_daemon(app: AppHandle, state: Arc<AppState>) {
    let _ = thread::Builder::new()
        .name("gcommand-daemon".to_string())
        .spawn(move || {
            run_daemon_loop(app, state);
        });
}

fn run_daemon_loop(app: AppHandle, state: Arc<AppState>) {
    let mut last_telemetry = Instant::now() - Duration::from_secs(10);
    let mut last_profile_poll = Instant::now() - Duration::from_secs(10);
    let mut last_on_ac = state.backend.is_on_ac_power();

    while !state.shutting_down.load(Ordering::SeqCst) {
        let now = Instant::now();
        let settings = state.current_settings();

        // 1. Poll 15-second GPU OC confirmation watchdog every 1s.
        if let Ok(OcPollResult::TimedOutRevert {
            revert_to,
            expired_target,
        }) = state.backend.poll_oc_confirmation()
        {
            let alert = SafetyAlert {
                kind: SafetyAlertKind::OcRevertedTimeout,
                message: format!(
                    "Unconfirmed GPU OC (+{}/+{} MHz) timed out after 15s and reverted to {}/{} MHz.",
                    expired_target.core_offset_mhz,
                    expired_target.mem_offset_mhz,
                    revert_to.core_offset_mhz,
                    revert_to.mem_offset_mhz
                ),
                timestamp_ms: current_timestamp_ms(),
            };
            push_and_emit_alert(&app, &state, alert);
        }

        // 2. Detect AC -> DC battery transition and reset active GPU OC safely.
        let on_ac = state.backend.is_on_ac_power();
        if last_on_ac && !on_ac {
            if let Ok(Some(alert)) = state.backend.handle_power_source_change(false) {
                push_and_emit_alert(&app, &state, alert);
            }
        }
        last_on_ac = on_ac;

        // 3. Telemetry poll & ThermalGuard (1s when UI visible, 4s when minimized to tray).
        let ui_visible = state.window_visible.load(Ordering::SeqCst);
        let poll_interval = Duration::from_millis(if ui_visible {
            settings.poll_interval_active_ms.max(250)
        } else {
            settings.poll_interval_tray_ms.max(1000)
        });

        if now.duration_since(last_telemetry) >= poll_interval {
            last_telemetry = now;
            if let Ok(snapshot) = state.read_telemetry_snapshot() {
                // Evaluate sustained over-temperature emergency guard.
                if let Ok(ThermalGuardAction::EmergencyRevert { reason }) = state
                    .backend
                    .evaluate_thermal_guard(snapshot.cpu_temp_c, snapshot.gpu_temp_c)
                {
                    let _ = state.backend.thermal().set_full_speed(true);
                    let alert = SafetyAlert {
                        kind: SafetyAlertKind::ThermalThrottleGuard,
                        message: format!(
                            "Thermal Emergency Guard triggered ({reason}): GPU OC reset to stock and Full-Speed Fans engaged."
                        ),
                        timestamp_ms: current_timestamp_ms(),
                    };
                    push_and_emit_alert(&app, &state, alert);
                }

                // Only serialize & emit telemetry events when the WebView window is actually open.
                if ui_visible {
                    let _ = app.emit("telemetry://update", &snapshot);
                }
            }
        }

        // 4. Every 2s: Game watcher / ProfileEngine auto-switch (Valorant, CS2, custom profiles).
        if settings.auto_switch_game_profiles
            && now.duration_since(last_profile_poll) >= Duration::from_secs(2)
        {
            last_profile_poll = now;
            let profiles = state
                .config
                .read()
                .map(|c| c.profiles.clone())
                .unwrap_or_default();

            let transition = if let Ok(mut engine) = state.profile_engine.lock() {
                engine
                    .poll(state.backend.game_watcher(), &profiles, &state.backend)
                    .ok()
            } else {
                None
            };

            if let Some(transition) = transition {
                handle_profile_transition(&app, &state, transition);
            }
        }

        thread::sleep(Duration::from_secs(1));
    }
}

fn push_and_emit_alert(app: &AppHandle, state: &Arc<AppState>, alert: SafetyAlert) {
    state.push_alert(alert.clone());
    if state.window_visible.load(Ordering::SeqCst) {
        let _ = app.emit("safety://alert", &alert);
    }
}

fn handle_profile_transition(
    app: &AppHandle,
    state: &Arc<AppState>,
    transition: ProfileTransition,
) {
    match transition {
        ProfileTransition::Activated {
            profile_id,
            executable,
            ..
        } => {
            if let Ok(mut active) = state.active_profile_id.write() {
                *active = Some(profile_id.clone());
            }
            if let Ok(mut game) = state.detected_game.write() {
                *game = Some(executable.clone());
            }
            if state.window_visible.load(Ordering::SeqCst) {
                let _ = app.emit(
                    "profile://switched",
                    ProfileSwitchedEvent {
                        profile_id,
                        trigger_process: Some(executable),
                    },
                );
            }
        }
        ProfileTransition::Switched {
            to_profile_id,
            executable,
            ..
        } => {
            if let Ok(mut active) = state.active_profile_id.write() {
                *active = Some(to_profile_id.clone());
            }
            if let Ok(mut game) = state.detected_game.write() {
                *game = Some(executable.clone());
            }
            if state.window_visible.load(Ordering::SeqCst) {
                let _ = app.emit(
                    "profile://switched",
                    ProfileSwitchedEvent {
                        profile_id: to_profile_id,
                        trigger_process: Some(executable),
                    },
                );
            }
        }
        ProfileTransition::RevertedToBaseline { .. }
        | ProfileTransition::ExitPreservedManualOverride { .. } => {
            if let Ok(mut active) = state.active_profile_id.write() {
                *active = None;
            }
            if let Ok(mut game) = state.detected_game.write() {
                *game = None;
            }
            if state.window_visible.load(Ordering::SeqCst) {
                let _ = app.emit(
                    "profile://switched",
                    ProfileSwitchedEvent {
                        profile_id: "balanced-daily".to_string(),
                        trigger_process: None,
                    },
                );
            }
        }
        ProfileTransition::NoChange
        | ProfileTransition::LaunchDebouncing { .. }
        | ProfileTransition::LaunchCancelled { .. }
        | ProfileTransition::ExitDebouncing { .. }
        | ProfileTransition::ExitCancelled { .. } => {}
    }
}
