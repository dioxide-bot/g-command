//! Thread-safe shared application state (`AppState`) owned by Tauri and the background daemon.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, RwLock};

use gcommand_core::{
    current_timestamp_ms, default_zone_config_for_model, AppConfig, AppSettings, ConfigStore,
    CoreError, CoreResult, HardwareBackend, HardwareCapabilities, SafetyAlert, SafetyAlertKind,
    TelemetrySnapshot,
};
use gcommand_profiles::{ProfileEngine, ProfileEngineConfig};

use crate::backend::ManagedBackend;

/// Maximum number of safety alerts retained in memory (keeps RAM strictly bounded).
const MAX_STORED_ALERTS: usize = 16;

/// Shared application state accessed by Tauri IPC commands, the system tray, and the daemon.
pub struct AppState {
    pub backend: ManagedBackend,
    pub config_store: ConfigStore,
    pub config: RwLock<AppConfig>,
    pub capabilities: RwLock<HardwareCapabilities>,
    pub profile_engine: Mutex<ProfileEngine>,
    pub active_profile_id: RwLock<Option<String>>,
    pub detected_game: RwLock<Option<String>>,
    pub alerts: Mutex<Vec<SafetyAlert>>,
    pub window_visible: AtomicBool,
    pub shutting_down: AtomicBool,
    pub dirty_shutdown_recovered: bool,
}

impl AppState {
    /// Initialize hardware backend, load persisted configuration, probe capabilities,
    /// and wire initial safety alerts (dirty-shutdown recovery, AWCC service conflicts).
    pub fn initialize(use_mock: bool) -> Self {
        let backend = ManagedBackend::init(use_mock);
        let config_store = ConfigStore::default_store();
        let mut config = config_store.load().unwrap_or_default();

        let capabilities = backend.probe_hardware().unwrap_or_default();

        // Populate DMI-appropriate default zone IDs if user hasn't custom-remapped them.
        if !config.rgb.zone_config.custom_remapped {
            config.rgb.zone_config = default_zone_config_for_model(&capabilities.device_model);
        }

        // Apply runtime settings (thermal guard thresholds & battery NVAPI pause).
        backend.apply_runtime_settings(&config.settings);

        let dirty_shutdown_recovered = backend.dirty_shutdown_recovered();

        let mut initial_alerts = backend.drain_oc_alerts();
        if dirty_shutdown_recovered
            && !initial_alerts
                .iter()
                .any(|a| a.kind == SafetyAlertKind::DirtyShutdownReset)
        {
            initial_alerts.push(SafetyAlert {
                kind: SafetyAlertKind::DirtyShutdownReset,
                message: "Previous session ended unexpectedly while GPU OC was active. Clocks have been reset to stock 0 / 0 MHz.".to_string(),
                timestamp_ms: current_timestamp_ms(),
            });
        }

        if capabilities.awcc_conflicts.has_conflict {
            initial_alerts.push(SafetyAlert {
                kind: SafetyAlertKind::AwccConflict,
                message: capabilities.awcc_conflicts.summary.clone(),
                timestamp_ms: current_timestamp_ms(),
            });
        }

        // Apply saved RGB state on startup (best-effort; ignore on single-color EC keyboards).
        if config.rgb.enabled {
            let _ = backend.rgb().apply_state(&config.rgb);
        }

        let engine_cfg = ProfileEngineConfig {
            auto_switch_enabled: config.settings.auto_switch_game_profiles,
            ..ProfileEngineConfig::default()
        };
        let profile_engine =
            ProfileEngine::new(engine_cfg).with_initial_rgb(Some(config.rgb.clone()));

        Self {
            backend,
            config_store,
            config: RwLock::new(config),
            capabilities: RwLock::new(capabilities),
            profile_engine: Mutex::new(profile_engine),
            active_profile_id: RwLock::new(None),
            detected_game: RwLock::new(None),
            alerts: Mutex::new(initial_alerts),
            window_visible: AtomicBool::new(false),
            shutting_down: AtomicBool::new(false),
            dirty_shutdown_recovered,
        }
    }

    /// Read a unified telemetry snapshot enriched with active profile and detected game.
    pub fn read_telemetry_snapshot(&self) -> CoreResult<TelemetrySnapshot> {
        let active_profile_id = self.active_profile_id.read().ok().and_then(|g| g.clone());
        let detected_game = self.detected_game.read().ok().and_then(|g| g.clone());
        self.backend.read_snapshot(active_profile_id, detected_game)
    }

    /// Push a safety alert into the bounded alert ring buffer.
    pub fn push_alert(&self, alert: SafetyAlert) {
        if let Ok(mut alerts) = self.alerts.lock() {
            alerts.push(alert);
            if alerts.len() > MAX_STORED_ALERTS {
                let overflow = alerts.len() - MAX_STORED_ALERTS;
                alerts.drain(0..overflow);
            }
        }
    }

    /// Clone current active alerts.
    pub fn current_alerts(&self) -> Vec<SafetyAlert> {
        self.alerts.lock().map(|a| a.clone()).unwrap_or_default()
    }

    /// Read a clone of the current `AppSettings`.
    pub fn current_settings(&self) -> AppSettings {
        self.config
            .read()
            .map(|c| c.settings.clone())
            .unwrap_or_default()
    }

    /// Persist the current in-memory `AppConfig` atomically to disk.
    pub fn save_current_config(&self) -> CoreResult<()> {
        let cfg = self
            .config
            .read()
            .map_err(|_| CoreError::Internal("config lock poisoned".into()))?
            .clone();
        self.config_store.save(&cfg)
    }

    /// Notify the profile engine that the user manually changed hardware controls.
    pub fn notify_manual_override(&self) {
        if let Ok(mut engine) = self.profile_engine.lock() {
            engine.notify_manual_override();
        }
    }

    /// Perform clean shutdown safety reset: reverts GPU OC to stock `0 / 0`,
    /// disables G-Mode, and restores Balanced thermal mode.
    pub fn safe_shutdown(&self) {
        self.shutting_down.store(true, Ordering::SeqCst);
        let _ = self.backend.reset_gpu_oc_safe();
        let _ = self.backend.emergency_safe_reset();
    }
}
