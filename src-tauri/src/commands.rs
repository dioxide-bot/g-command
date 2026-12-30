//! All 21 Tauri v2 IPC commands matching `ui/src/lib/ipc.ts` 1:1 (plus `get_app_memory_mb`).
//!
//! Note: Tauri v2 automatically converts JS `camelCase` argument keys to Rust `snake_case`
//! parameter names. Every single command name, argument name, and JSON payload field matches
//! `ui/src/lib/ipc.ts` and `ui/src/types/ipc.ts` verbatim.

use std::sync::Arc;

use gcommand_core::{
    clamp_fan_boost, clamp_tcc_offset, current_timestamp_ms, sanitize_config, AppSettings,
    AppStatus, BiosOcReport, ConfigStore, DiagnosticReport, GameProfile, GpuCapabilities,
    GpuOcConfig, HardwareBackend, OcPendingState, PowerBoostMode, PowerPlanPreset, RgbColor,
    RgbState, RgbZoneConfig, TccConfig, TelemetrySnapshot, ThermalMode,
};
use gcommand_profiles::apply_profile_to_backend;
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::autostart;
use crate::memory::{self, MAX_MEMORY_BUDGET_MB};
use crate::state::AppState;

/// Wrapper around `gcommand_core::AppStatus` adding live process RAM usage and budget ceiling
/// (`appMemoryMb`, `maxMemoryBudgetMb`) to match `ui/src/types/ipc.ts` without modifying `gcommand-core`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStatusResponse {
    #[serde(flatten)]
    pub status: AppStatus,
    pub app_memory_mb: f64,
    pub max_memory_budget_mb: u32,
}

/// Combined Overclock / BIOS / Power state snapshot matching `OcStateSnapshot` in `ui/src/types/ipc.ts`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcStateSnapshot {
    pub gpu: GpuCapabilities,
    pub current_gpu_oc: GpuOcConfig,
    pub pending_oc: Option<OcPendingState>,
    pub bios_oc: BiosOcReport,
    pub active_power_plan: PowerPlanPreset,
    pub active_cpu_boost: PowerBoostMode,
    pub dgpu_sleeping: bool,
    pub on_ac_power: bool,
}

/// Push event payload emitted on `"profile://switched"` matching `ProfileSwitchedEvent`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSwitchedEvent {
    pub profile_id: String,
    pub trigger_process: Option<String>,
}

/// 1. `get_status`
#[tauri::command]
pub fn get_status(app_state: State<'_, Arc<AppState>>) -> Result<AppStatusResponse, String> {
    let caps = app_state
        .capabilities
        .read()
        .map_err(|_| "capabilities lock poisoned".to_string())?
        .clone();
    let active_profile_id = app_state
        .active_profile_id
        .read()
        .ok()
        .and_then(|g| g.clone());
    let detected_game = app_state.detected_game.read().ok().and_then(|g| g.clone());

    let status = AppStatus {
        version: env!("CARGO_PKG_VERSION").to_string(),
        is_mock: app_state.backend.is_mock(),
        elevated_admin: memory::is_elevated_admin(),
        vanguard_safe: true,
        dirty_shutdown_recovered: app_state.dirty_shutdown_recovered,
        active_profile_id,
        detected_game,
        pending_oc: app_state.backend.pending_oc_state(),
        active_alerts: app_state.current_alerts(),
        capabilities: caps,
    };

    Ok(AppStatusResponse {
        status,
        app_memory_mb: memory::get_process_memory_mb(),
        max_memory_budget_mb: MAX_MEMORY_BUDGET_MB,
    })
}

/// 2. `get_telemetry`
#[tauri::command]
pub fn get_telemetry(app_state: State<'_, Arc<AppState>>) -> Result<TelemetrySnapshot, String> {
    app_state
        .read_telemetry_snapshot()
        .map_err(|e| e.to_string())
}

/// 3. `set_thermal_mode`
#[tauri::command]
pub fn set_thermal_mode(
    mode: ThermalMode,
    app_state: State<'_, Arc<AppState>>,
) -> Result<TelemetrySnapshot, String> {
    app_state.notify_manual_override();
    match mode {
        ThermalMode::GMode => app_state
            .backend
            .thermal()
            .set_g_mode(true)
            .map_err(|e| e.to_string())?,
        ThermalMode::FullSpeed => app_state
            .backend
            .thermal()
            .set_full_speed(true)
            .map_err(|e| e.to_string())?,
        other => app_state
            .backend
            .thermal()
            .set_thermal_mode(other)
            .map_err(|e| e.to_string())?,
    }

    if let Ok(mut cfg) = app_state.config.write() {
        cfg.default_thermal_mode = mode;
    }
    let _ = app_state.save_current_config();

    app_state
        .read_telemetry_snapshot()
        .map_err(|e| e.to_string())
}

/// 4. `set_g_mode`
#[tauri::command]
pub fn set_g_mode(
    enabled: bool,
    app_state: State<'_, Arc<AppState>>,
) -> Result<TelemetrySnapshot, String> {
    app_state.notify_manual_override();
    app_state
        .backend
        .thermal()
        .set_g_mode(enabled)
        .map_err(|e| e.to_string())?;
    app_state
        .read_telemetry_snapshot()
        .map_err(|e| e.to_string())
}

/// 5. `set_fan_boost` (JS: `{ fanId, boostPercent }`)
#[tauri::command]
pub fn set_fan_boost(
    fan_id: u8,
    boost_percent: u8,
    app_state: State<'_, Arc<AppState>>,
) -> Result<TelemetrySnapshot, String> {
    app_state.notify_manual_override();
    let clamped = clamp_fan_boost(boost_percent);
    app_state
        .backend
        .thermal()
        .set_fan_boost(fan_id, clamped)
        .map_err(|e| e.to_string())?;
    app_state
        .read_telemetry_snapshot()
        .map_err(|e| e.to_string())
}

/// 6. `get_rgb_state`
#[tauri::command]
pub fn get_rgb_state(app_state: State<'_, Arc<AppState>>) -> Result<RgbState, String> {
    let cfg = app_state
        .config
        .read()
        .map_err(|_| "config lock poisoned".to_string())?;
    Ok(cfg.rgb.clone())
}

/// 7. `apply_rgb` (JS: `{ state }`)
#[tauri::command]
pub fn apply_rgb(
    mut state: RgbState,
    app_state: State<'_, Arc<AppState>>,
) -> Result<RgbState, String> {
    state.brightness = gcommand_core::clamp_rgb_brightness(state.brightness);
    if state.enabled {
        app_state
            .backend
            .rgb()
            .apply_state(&state)
            .map_err(|e| e.to_string())?;
    } else {
        app_state
            .backend
            .rgb()
            .turn_off(&state.zone_config)
            .map_err(|e| e.to_string())?;
    }

    if let Ok(mut cfg) = app_state.config.write() {
        cfg.rgb = state.clone();
    }
    let _ = app_state.save_current_config();

    Ok(state)
}

/// 8. `identify_rgb_zones` (JS: `{ zoneIds }`)
#[tauri::command]
pub fn identify_rgb_zones(
    zone_ids: Option<[u8; 4]>,
    app_state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    let mut zone_config = app_state
        .config
        .read()
        .map(|c| c.rgb.zone_config.clone())
        .unwrap_or_else(|_| RgbZoneConfig::g15_default());

    if let Some(ids) = zone_ids {
        zone_config.zone_ids = ids;
    }

    // Light Zone 1 = Red, Zone 2 = Green, Zone 3 = Blue, Zone 4 = Amber at 100% brightness.
    let identify_colors = [
        RgbColor::new(255, 0, 0),
        RgbColor::new(0, 255, 0),
        RgbColor::new(0, 0, 255),
        RgbColor::AMBER,
    ];

    app_state
        .backend
        .rgb()
        .apply_frame(&identify_colors, 100, &zone_config)
        .map_err(|e| e.to_string())
}

/// 9. `get_oc_state`
#[tauri::command]
pub fn get_oc_state(app_state: State<'_, Arc<AppState>>) -> Result<OcStateSnapshot, String> {
    let on_ac_power = app_state.backend.is_on_ac_power();
    let game_active = app_state
        .detected_game
        .read()
        .ok()
        .is_some_and(|g| g.is_some());

    let gpu = app_state
        .backend
        .overclock()
        .probe_gpu()
        .unwrap_or_default();
    let metrics = app_state
        .backend
        .overclock()
        .read_gpu_metrics(on_ac_power, game_active)
        .unwrap_or_default();
    let mut bios_oc = app_state
        .backend
        .overclock()
        .get_bios_oc_report()
        .unwrap_or_default();
    if let Ok(tcc) = app_state.backend.thermal().get_tcc_config() {
        bios_oc.tcc = tcc;
    }
    if let Ok(mem_oc) = app_state.backend.thermal().get_memory_oc_status() {
        bios_oc.memory_oc = mem_oc;
    }

    let active_power_plan = app_state
        .backend
        .overclock()
        .get_power_plan()
        .unwrap_or(PowerPlanPreset::Balanced);
    let active_cpu_boost = app_state
        .backend
        .overclock()
        .get_cpu_boost_mode()
        .unwrap_or(PowerBoostMode::EfficientAggressive);

    Ok(OcStateSnapshot {
        gpu,
        current_gpu_oc: app_state.backend.active_gpu_oc(),
        pending_oc: app_state.backend.pending_oc_state(),
        bios_oc,
        active_power_plan,
        active_cpu_boost,
        dgpu_sleeping: metrics.sleeping_d3cold,
        on_ac_power,
    })
}

/// 10. `apply_gpu_oc` (JS: `{ config }`)
#[tauri::command]
pub fn apply_gpu_oc(
    config: GpuOcConfig,
    app_state: State<'_, Arc<AppState>>,
) -> Result<OcPendingState, String> {
    app_state.notify_manual_override();
    app_state
        .backend
        .preview_gpu_oc(config)
        .map_err(|e| e.to_string())
}

/// 11. `confirm_gpu_oc`
#[tauri::command]
pub fn confirm_gpu_oc(app_state: State<'_, Arc<AppState>>) -> Result<GpuOcConfig, String> {
    let confirmed = app_state
        .backend
        .confirm_gpu_oc()
        .map_err(|e| e.to_string())?;

    if let Ok(mut cfg) = app_state.config.write() {
        cfg.saved_gpu_oc = confirmed;
        cfg.oc_stability_verified = true;
    }
    let _ = app_state.save_current_config();

    Ok(confirmed)
}

/// 12. `reset_gpu_oc`
#[tauri::command]
pub fn reset_gpu_oc(app_state: State<'_, Arc<AppState>>) -> Result<GpuOcConfig, String> {
    app_state.notify_manual_override();
    let stock = app_state
        .backend
        .reset_gpu_oc_safe()
        .map_err(|e| e.to_string())?;

    if let Ok(mut cfg) = app_state.config.write() {
        cfg.saved_gpu_oc = stock;
    }
    let _ = app_state.save_current_config();

    Ok(stock)
}

/// 13. `set_tcc_offset` (JS: `{ offsetC }`)
#[tauri::command]
pub fn set_tcc_offset(
    offset_c: u8,
    app_state: State<'_, Arc<AppState>>,
) -> Result<TccConfig, String> {
    app_state.notify_manual_override();
    let existing = app_state.backend.thermal().get_tcc_config().ok();
    let bios_max = existing.map(|t| t.max_offset_c);
    let clamped = clamp_tcc_offset(offset_c, bios_max);

    app_state
        .backend
        .thermal()
        .set_tcc_offset(clamped)
        .map_err(|e| e.to_string())?;

    if let Ok(mut cfg) = app_state.config.write() {
        cfg.default_tcc_offset_c = clamped;
    }
    let _ = app_state.save_current_config();

    app_state
        .backend
        .thermal()
        .get_tcc_config()
        .map_err(|e| e.to_string())
}

/// 14. `set_power_boost` (JS: `{ mode }`)
#[tauri::command]
pub fn set_power_boost(
    mode: PowerBoostMode,
    app_state: State<'_, Arc<AppState>>,
) -> Result<PowerBoostMode, String> {
    app_state.notify_manual_override();
    app_state
        .backend
        .overclock()
        .set_cpu_boost_mode(mode)
        .map_err(|e| e.to_string())?;

    if let Ok(mut cfg) = app_state.config.write() {
        cfg.default_cpu_boost = mode;
    }
    let _ = app_state.save_current_config();

    Ok(mode)
}

/// 15. `list_profiles`
#[tauri::command]
pub fn list_profiles(app_state: State<'_, Arc<AppState>>) -> Result<Vec<GameProfile>, String> {
    let cfg = app_state
        .config
        .read()
        .map_err(|_| "config lock poisoned".to_string())?;
    Ok(cfg.profiles.clone())
}

/// 16. `save_profile` (JS: `{ profile }`)
#[tauri::command]
pub fn save_profile(
    profile: GameProfile,
    app_state: State<'_, Arc<AppState>>,
) -> Result<Vec<GameProfile>, String> {
    let profiles = {
        let mut cfg = app_state
            .config
            .write()
            .map_err(|_| "config lock poisoned".to_string())?;
        ConfigStore::upsert_profile(&mut cfg, profile).map_err(|e| e.to_string())?;
        cfg.profiles.clone()
    };
    app_state.save_current_config().map_err(|e| e.to_string())?;
    Ok(profiles)
}

/// 17. `delete_profile` (JS: `{ id }`)
#[tauri::command]
pub fn delete_profile(
    id: String,
    app_state: State<'_, Arc<AppState>>,
) -> Result<Vec<GameProfile>, String> {
    let profiles = {
        let mut cfg = app_state
            .config
            .write()
            .map_err(|_| "config lock poisoned".to_string())?;
        ConfigStore::delete_profile(&mut cfg, &id).map_err(|e| e.to_string())?;
        cfg.profiles.clone()
    };
    app_state.save_current_config().map_err(|e| e.to_string())?;
    Ok(profiles)
}

/// 18. `activate_profile` (JS: `{ id }`)
#[tauri::command]
pub fn activate_profile(
    id: String,
    app: AppHandle,
    app_state: State<'_, Arc<AppState>>,
) -> Result<TelemetrySnapshot, String> {
    let profile = {
        let cfg = app_state
            .config
            .read()
            .map_err(|_| "config lock poisoned".to_string())?;
        cfg.profiles
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| format!("profile '{id}' not found"))?
    };

    app_state.notify_manual_override();
    let _report = apply_profile_to_backend(&profile, &app_state.backend);

    if let Ok(mut active) = app_state.active_profile_id.write() {
        *active = Some(profile.id.clone());
    }

    let _ = app.emit(
        "profile://switched",
        ProfileSwitchedEvent {
            profile_id: profile.id,
            trigger_process: None,
        },
    );

    app_state
        .read_telemetry_snapshot()
        .map_err(|e| e.to_string())
}

/// 19. `export_diagnostics`
#[tauri::command]
pub fn export_diagnostics(app_state: State<'_, Arc<AppState>>) -> Result<DiagnosticReport, String> {
    let capabilities = app_state.backend.probe_hardware().unwrap_or_else(|_| {
        app_state
            .capabilities
            .read()
            .map(|c| c.clone())
            .unwrap_or_default()
    });

    let telemetry = app_state
        .read_telemetry_snapshot()
        .map_err(|e| e.to_string())?;
    let rgb_state = app_state
        .config
        .read()
        .map(|c| c.rgb.clone())
        .unwrap_or_default();
    let active_power_plan = app_state
        .backend
        .overclock()
        .get_power_plan()
        .unwrap_or(PowerPlanPreset::Balanced);
    let active_cpu_boost = app_state
        .backend
        .overclock()
        .get_cpu_boost_mode()
        .unwrap_or(PowerBoostMode::EfficientAggressive);

    let os_info = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
    let mem_mb = memory::get_process_memory_mb();

    let report = DiagnosticReport {
        schema_version: 1,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        generated_at_ms: current_timestamp_ms(),
        os_info,
        capabilities,
        telemetry,
        rgb_state,
        active_power_plan,
        active_cpu_boost,
        notes: vec![
            "Sanitized diagnostic bundle: usernames, hostnames, and Dell Service Tags are excluded.".to_string(),
            format!("App working-set RAM: {mem_mb:.1} MB (hard ceiling: {MAX_MEMORY_BUDGET_MB} MB)."),
            "100% Riot Vanguard & Valve VAC safe (zero custom kernel drivers or process handles).".to_string(),
        ],
        sanitized: true,
    };

    // Best-effort persist a copy next to config.json for easy GitHub Issue attachment.
    if let Some(dir) = app_state.config_store.path().parent() {
        let diag_path = dir.join("g-command-diagnostics.json");
        if let Ok(json) = serde_json::to_vec_pretty(&report) {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(diag_path, json);
        }
    }

    Ok(report)
}

/// 20. `get_settings`
#[tauri::command]
pub fn get_settings(app_state: State<'_, Arc<AppState>>) -> Result<AppSettings, String> {
    let cfg = app_state
        .config
        .read()
        .map_err(|_| "config lock poisoned".to_string())?;
    Ok(cfg.settings.clone())
}

/// 21. `save_settings` (JS: `{ settings }`)
#[tauri::command]
pub fn save_settings(
    settings: AppSettings,
    app_state: State<'_, Arc<AppState>>,
) -> Result<AppSettings, String> {
    let (prev_autostart, sanitized_settings) = {
        let mut cfg = app_state
            .config
            .write()
            .map_err(|_| "config lock poisoned".to_string())?;
        let prev = cfg.settings.start_with_windows;
        cfg.settings = settings;
        sanitize_config(&mut cfg);
        (prev, cfg.settings.clone())
    };

    // Apply live runtime tuning immediately.
    app_state
        .backend
        .apply_runtime_settings(&sanitized_settings);
    if let Ok(mut engine) = app_state.profile_engine.lock() {
        engine.set_auto_switch_enabled(sanitized_settings.auto_switch_game_profiles);
    }

    // Sync Windows Task Scheduler elevated logon task if `start_with_windows` changed.
    if prev_autostart != sanitized_settings.start_with_windows {
        if let Err(err) = autostart::sync_autostart(sanitized_settings.start_with_windows) {
            // Roll back the flag if Task Scheduler rejected the update (e.g. non-elevated).
            if let Ok(mut cfg) = app_state.config.write() {
                cfg.settings.start_with_windows = prev_autostart;
            }
            return Err(err);
        }
    }

    app_state.save_current_config().map_err(|e| e.to_string())?;

    Ok(sanitized_settings)
}

/// 22. `get_app_memory_mb` — live process working-set RAM in MB (<= 385 MB budget monitor).
#[tauri::command]
pub fn get_app_memory_mb() -> f64 {
    memory::get_process_memory_mb()
}
