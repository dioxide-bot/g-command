//! Versioned JSON configuration persistence (atomic writes), DMI model zone heuristics,
//! and curated default profiles (Valorant Competitive, CS2 Max FPS, Balanced, Quiet, Max Cooling).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::error::{CoreError, CoreResult};
use crate::safety::{
    clamp_gpu_oc, clamp_rgb_brightness, clamp_rgb_speed, clamp_tcc_offset, THERMAL_GUARD_CPU_MAX_C,
    THERMAL_GUARD_CPU_MIN_C, THERMAL_GUARD_GPU_MAX_C, THERMAL_GUARD_GPU_MIN_C,
};
use crate::types::{
    AppConfig, AppSettings, GameProfile, GpuOcConfig, PowerBoostMode, PowerPlanPreset, RgbColor,
    RgbEffect, RgbState, RgbZoneConfig, ThermalMode,
};

/// Current configuration JSON schema version.
pub const CURRENT_CONFIG_SCHEMA_VERSION: u32 = 1;

/// Default configuration directory (`%APPDATA%\G-Command` on Windows, `$XDG_CONFIG_HOME/g-command` on Linux).
pub fn default_config_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(app_data) = std::env::var("APPDATA") {
            return PathBuf::from(app_data).join("G-Command");
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join("g-command");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config").join("g-command");
    }
    PathBuf::from(".g-command")
}

/// Default configuration file path (`<config_dir>/config.json`).
pub fn default_config_path() -> PathBuf {
    default_config_dir().join("config.json")
}

/// Select the default 4-zone AlienFX V4 light IDs based on Dell DMI `Win32_ComputerSystem.Model`.
///
/// Verified from `HARDWARE_SPEC.md` §2.1:
/// - Dell G5 5500, G7 7590/7790, G3 3590 -> `[0, 1, 2, 3]`
/// - Dell G15 (5510/5511/5515/5520/5525/5530/5535), G16 (7620/7630), G3 3500, G5 5505 -> `[8, 9, 10, 11]`
pub fn default_zone_config_for_model(dmi_model: &str) -> RgbZoneConfig {
    let lower = dmi_model.to_ascii_lowercase();
    let is_legacy_0_to_3 = lower.contains("g5 5500")
        || lower.contains("g5 5590")
        || lower.contains("g7 7590")
        || lower.contains("g7 7790")
        || lower.contains("g7 7500")
        || lower.contains("g7 7700")
        || lower.contains("g3 3590");

    if is_legacy_0_to_3 {
        RgbZoneConfig::legacy_g5_g7_default()
    } else {
        RgbZoneConfig::g15_default()
    }
}

/// Built-in default profiles shipping with G-Command.
pub fn default_profiles() -> Vec<GameProfile> {
    vec![
        GameProfile {
            id: "valorant-competitive".to_string(),
            name: "Valorant Competitive".to_string(),
            description:
                "G-Mode cooling, Aggressive CPU boost, 90°C TCC cap to prevent clock drops, optional +75 MHz GPU core"
                    .to_string(),
            builtin: true,
            enabled: true,
            executables: vec!["VALORANT-Win64-Shipping.exe".to_string()],
            thermal_mode: ThermalMode::GMode,
            g_mode: true,
            full_speed_fans: false,
            tcc_offset_c: Some(10),
            power_plan: PowerPlanPreset::UltimatePerformance,
            cpu_boost_mode: PowerBoostMode::Aggressive,
            gpu_oc: GpuOcConfig {
                core_offset_mhz: 75,
                mem_offset_mhz: 0,
            },
            apply_gpu_oc: false,
            rgb_override: Some(RgbState {
                enabled: true,
                brightness: 90,
                effect: RgbEffect::Static {
                    zones: vec![
                        RgbColor::RED,
                        RgbColor::RED,
                        RgbColor::CYAN,
                        RgbColor::CYAN,
                    ],
                },
                zone_config: RgbZoneConfig::g15_default(),
            }),
        },
        GameProfile {
            id: "cs2-max-fps".to_string(),
            name: "CS2 Max FPS".to_string(),
            description:
                "G-Mode cooling, Aggressive CPU boost, 95°C TCC cap, optional +100/+250 MHz Source 2 GPU OC"
                    .to_string(),
            builtin: true,
            enabled: true,
            executables: vec!["cs2.exe".to_string()],
            thermal_mode: ThermalMode::GMode,
            g_mode: true,
            full_speed_fans: false,
            tcc_offset_c: Some(5),
            power_plan: PowerPlanPreset::UltimatePerformance,
            cpu_boost_mode: PowerBoostMode::Aggressive,
            gpu_oc: GpuOcConfig {
                core_offset_mhz: 100,
                mem_offset_mhz: 250,
            },
            apply_gpu_oc: false,
            rgb_override: Some(RgbState {
                enabled: true,
                brightness: 90,
                effect: RgbEffect::Static {
                    zones: vec![
                        RgbColor::AMBER,
                        RgbColor::AMBER,
                        RgbColor::CYAN,
                        RgbColor::CYAN,
                    ],
                },
                zone_config: RgbZoneConfig::g15_default(),
            }),
        },
        GameProfile {
            id: "balanced-daily".to_string(),
            name: "Balanced Daily".to_string(),
            description: "Default everyday Dell USTT Balanced cooling, stock GPU clocks, Efficient Aggressive CPU boost"
                .to_string(),
            builtin: true,
            enabled: true,
            executables: Vec::new(),
            thermal_mode: ThermalMode::Balanced,
            g_mode: false,
            full_speed_fans: false,
            tcc_offset_c: Some(0),
            power_plan: PowerPlanPreset::Balanced,
            cpu_boost_mode: PowerBoostMode::EfficientAggressive,
            gpu_oc: GpuOcConfig::stock(),
            apply_gpu_oc: false,
            rgb_override: None,
        },
        GameProfile {
            id: "quiet-battery".to_string(),
            name: "Quiet / Battery".to_string(),
            description: "Low-noise Quiet thermal mode, 85°C TCC cap, CPU boost disabled, dimmed lighting"
                .to_string(),
            builtin: true,
            enabled: true,
            executables: Vec::new(),
            thermal_mode: ThermalMode::Quiet,
            g_mode: false,
            full_speed_fans: false,
            tcc_offset_c: Some(15),
            power_plan: PowerPlanPreset::PowerSaver,
            cpu_boost_mode: PowerBoostMode::Disabled,
            gpu_oc: GpuOcConfig::stock(),
            apply_gpu_oc: false,
            rgb_override: Some(RgbState {
                enabled: false,
                brightness: 0,
                effect: RgbEffect::Off,
                zone_config: RgbZoneConfig::g15_default(),
            }),
        },
        GameProfile {
            id: "max-cooling".to_string(),
            name: "Max Cooling".to_string(),
            description: "Full-Speed 100% fans without G-Mode power boost, stock GPU clocks"
                .to_string(),
            builtin: true,
            enabled: true,
            executables: Vec::new(),
            thermal_mode: ThermalMode::FullSpeed,
            g_mode: false,
            full_speed_fans: true,
            tcc_offset_c: Some(10),
            power_plan: PowerPlanPreset::HighPerformance,
            cpu_boost_mode: PowerBoostMode::EfficientAggressive,
            gpu_oc: GpuOcConfig::stock(),
            apply_gpu_oc: false,
            rgb_override: None,
        },
    ]
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_CONFIG_SCHEMA_VERSION,
            settings: AppSettings::default(),
            rgb: RgbState::default(),
            default_thermal_mode: ThermalMode::Balanced,
            default_tcc_offset_c: 0,
            default_power_plan: PowerPlanPreset::Balanced,
            default_cpu_boost: PowerBoostMode::EfficientAggressive,
            saved_gpu_oc: GpuOcConfig::stock(),
            oc_stability_verified: false,
            profiles: default_profiles(),
        }
    }
}

/// Sanitize a loaded or edited [`AppConfig`] so all safety bounds hold even if manually edited on disk.
pub fn sanitize_config(config: &mut AppConfig) {
    config.schema_version = CURRENT_CONFIG_SCHEMA_VERSION;
    config.settings.thermal_guard_gpu_c = config
        .settings
        .thermal_guard_gpu_c
        .clamp(THERMAL_GUARD_GPU_MIN_C, THERMAL_GUARD_GPU_MAX_C);
    config.settings.thermal_guard_cpu_c = config
        .settings
        .thermal_guard_cpu_c
        .clamp(THERMAL_GUARD_CPU_MIN_C, THERMAL_GUARD_CPU_MAX_C);
    config.settings.thermal_guard_duration_secs =
        config.settings.thermal_guard_duration_secs.clamp(3, 60);
    config.settings.poll_interval_active_ms =
        config.settings.poll_interval_active_ms.clamp(250, 10_000);
    config.settings.poll_interval_tray_ms =
        config.settings.poll_interval_tray_ms.clamp(1_000, 30_000);

    sanitize_rgb_state(&mut config.rgb);

    config.default_tcc_offset_c = clamp_tcc_offset(config.default_tcc_offset_c, None);
    config.saved_gpu_oc = clamp_gpu_oc(config.saved_gpu_oc, None);

    // Never allow apply_oc_on_startup unless stability was explicitly verified.
    if !config.oc_stability_verified {
        config.settings.apply_oc_on_startup = false;
    }

    for profile in &mut config.profiles {
        profile.gpu_oc = clamp_gpu_oc(profile.gpu_oc, None);
        if let Some(tcc) = profile.tcc_offset_c {
            profile.tcc_offset_c = Some(clamp_tcc_offset(tcc, None));
        }
        if let Some(rgb) = &mut profile.rgb_override {
            sanitize_rgb_state(rgb);
        }
    }
}

fn sanitize_rgb_state(state: &mut RgbState) {
    state.brightness = clamp_rgb_brightness(state.brightness);
    match &mut state.effect {
        RgbEffect::Breathing { speed, .. }
        | RgbEffect::Pulse { speed, .. }
        | RgbEffect::Morph { speed, .. }
        | RgbEffect::Spectrum { speed }
        | RgbEffect::Wave { speed, .. } => {
            *speed = clamp_rgb_speed(*speed);
        }
        RgbEffect::Off | RgbEffect::Static { .. } | RgbEffect::TempReactive { .. } => {}
    }
}

/// Atomic file-backed configuration manager.
#[derive(Debug, Clone)]
pub struct ConfigStore {
    path: PathBuf,
}

impl ConfigStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn default_store() -> Self {
        Self::new(default_config_path())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Load configuration from disk, returning sanitized defaults if the file does not yet exist.
    pub fn load(&self) -> CoreResult<AppConfig> {
        Self::load_from_path(&self.path)
    }

    /// Save configuration atomically (`write temp -> sync_all -> rename`).
    pub fn save(&self, config: &AppConfig) -> CoreResult<()> {
        Self::save_to_path(&self.path, config)
    }

    pub fn load_from_path(path: &Path) -> CoreResult<AppConfig> {
        if !path.exists() {
            return Ok(AppConfig::default());
        }

        let raw = fs::read_to_string(path)?;
        let mut config: AppConfig = serde_json::from_str(&raw)?;
        if config.schema_version > CURRENT_CONFIG_SCHEMA_VERSION {
            return Err(CoreError::ConfigError(format!(
                "unsupported config schema version {} (max supported {})",
                config.schema_version, CURRENT_CONFIG_SCHEMA_VERSION
            )));
        }
        sanitize_config(&mut config);
        Ok(config)
    }

    pub fn save_to_path(path: &Path, config: &AppConfig) -> CoreResult<()> {
        let mut sanitized = config.clone();
        sanitize_config(&mut sanitized);

        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }

        let bytes = serde_json::to_vec_pretty(&sanitized)?;
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config.json");
        let tmp_path = path.with_file_name(format!("{file_name}.tmp.{}", std::process::id()));

        {
            let mut file = fs::File::create(&tmp_path)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }

        // On Windows `fs::rename` fails if destination exists; handle cross-platform cleanly.
        #[cfg(windows)]
        {
            if path.exists() {
                let _ = fs::remove_file(path);
            }
        }
        fs::rename(&tmp_path, path)?;
        Ok(())
    }

    /// Insert or update a profile in `config`, clamping all safety-sensitive fields.
    pub fn upsert_profile(config: &mut AppConfig, mut profile: GameProfile) -> CoreResult<()> {
        if profile.id.trim().is_empty() {
            return Err(CoreError::InvalidInput(
                "profile id must not be empty".to_string(),
            ));
        }
        profile.gpu_oc = clamp_gpu_oc(profile.gpu_oc, None);
        if let Some(tcc) = profile.tcc_offset_c {
            profile.tcc_offset_c = Some(clamp_tcc_offset(tcc, None));
        }
        if let Some(rgb) = &mut profile.rgb_override {
            sanitize_rgb_state(rgb);
        }

        if let Some(existing) = config.profiles.iter_mut().find(|p| p.id == profile.id) {
            // Preserve builtin flag when editing built-in profiles.
            profile.builtin = existing.builtin;
            *existing = profile;
        } else {
            profile.builtin = false;
            config.profiles.push(profile);
        }
        Ok(())
    }

    /// Delete a custom profile by ID. Built-in profiles cannot be deleted.
    pub fn delete_profile(config: &mut AppConfig, id: &str) -> CoreResult<()> {
        let Some(pos) = config.profiles.iter().position(|p| p.id == id) else {
            return Err(CoreError::ProfileNotFound(id.to_string()));
        };
        if config.profiles[pos].builtin {
            return Err(CoreError::ProfileConflict(format!(
                "built-in profile '{id}' cannot be deleted"
            )));
        }
        config.profiles.remove(pos);
        Ok(())
    }
}
