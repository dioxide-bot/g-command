//! Headless CLI library and command dispatcher for **G-Command**.
//!
//! Provides a `clap` v4 derive CLI supporting both live Windows hardware backends
//! (`WmiThermalController` + `HidRgbController` + `SystemOverclockController` +
//! `ToolhelpGameWatcher`) and `--mock` mode (`MockHardwareSuite`) with human-readable
//! and `--json` output formats.

pub mod backend;
pub mod diagnostics;

use std::path::PathBuf;
use std::time::Duration;

use clap::{Args, Parser, Subcommand, ValueEnum};
use gcommand_core::{
    clamp_fan_boost, clamp_gpu_oc, clamp_rgb_brightness, clamp_rgb_speed, clamp_tcc_offset,
    current_timestamp_ms, default_zone_config_for_model, AwccConflictReport, BiosOcReport,
    ConfigStore, CoreError, CoreResult, FanRole, GameProfile, GpuCapabilities, GpuMetrics,
    GpuOcConfig, GpuOcLimits, HardwareBackend, HardwareCapabilities, PowerBoostMode,
    PowerPlanPreset, RgbColor, RgbEffect, RgbState, TccConfig, TelemetrySnapshot, ThermalMode,
};
use gcommand_profiles::{apply_profile_to_backend, builtin_profiles, ProfileApplyReport};
use gcommand_rgb::IDENTIFY_ZONE_COLORS;
use gcommand_wmi::{FAN_ID_CPU_1, FAN_ID_GPU_1};
use serde::Serialize;

pub use backend::LiveHardwareBackend;
pub use diagnostics::{
    build_diagnostic_report, sanitize_diagnostic_report, sanitize_text, write_diagnostic_report,
    REDACTED_TOKEN,
};

/// G-Command — Lightweight, Riot Vanguard–safe Dell G-Series control CLI.
#[derive(Debug, Parser)]
#[command(
    name = "gcommand-cli",
    version,
    about = "Headless CLI & sanitized diagnostics exporter for Dell G-Series laptops"
)]
pub struct Cli {
    /// Use MockHardwareSuite (simulated Dell G15 5530 + RTX 4060) instead of live hardware.
    #[arg(long, global = true)]
    pub mock: bool,

    /// Emit machine-readable JSON output.
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Display hardware summary, thermal telemetry, fan RPMs, GPU OC, TCC, BIOS OC & AWCC conflicts.
    Status,

    /// Toggle Dell G-Mode (Game Shift / Full Speed Fans).
    Gmode {
        #[arg(value_enum)]
        action: GModeAction,
    },

    /// Set Dell AWCC thermal profile or manual fan boost percentages.
    Thermal {
        #[arg(value_enum)]
        mode: ThermalModeArg,

        /// Manual CPU fan boost percentage (0..=100; activates Custom mode).
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=100))]
        cpu_boost: Option<u8>,

        /// Manual GPU fan boost percentage (0..=100; activates Custom mode).
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=100))]
        gpu_boost: Option<u8>,
    },

    /// Control AlienFX V4 (4-zone) or Darfon V5 (per-key) keyboard RGB lighting.
    Rgb {
        #[command(subcommand)]
        command: RgbCommand,
    },

    /// Inspect, safely configure, or emergency-reset NVIDIA GPU overclock offsets.
    Oc {
        #[command(subcommand)]
        command: OcCommand,
    },

    /// Set Dell BIOS TCC Activation Offset (0..=15°C below TjMax).
    Tcc {
        #[arg(value_name = "OFFSET_C", value_parser = clap::value_parser!(u8).range(0..=15))]
        offset: u8,
    },

    /// Set Windows Processor Performance Boost Mode (PERFBOOSTMODE).
    Boost {
        #[arg(value_enum)]
        mode: BoostModeArg,
    },

    /// List or manually activate G-Command performance & game profiles.
    Profiles {
        #[command(subcommand)]
        command: ProfilesCommand,
    },

    /// Export a sanitized DiagnosticReport JSON (zero serial numbers, service tags, or PII).
    Diagnostics {
        /// Write pretty-printed JSON report to this file path instead of stdout.
        #[arg(long, value_name = "PATH")]
        out: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum GModeAction {
    On,
    Off,
    Toggle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ThermalModeArg {
    Balanced,
    Performance,
    FullSpeed,
    Cool,
    Quiet,
    Custom,
}

impl From<ThermalModeArg> for ThermalMode {
    fn from(value: ThermalModeArg) -> Self {
        match value {
            ThermalModeArg::Balanced => ThermalMode::Balanced,
            ThermalModeArg::Performance => ThermalMode::BalancedPerformance,
            ThermalModeArg::FullSpeed => ThermalMode::FullSpeed,
            ThermalModeArg::Cool => ThermalMode::Cool,
            ThermalModeArg::Quiet => ThermalMode::Quiet,
            ThermalModeArg::Custom => ThermalMode::Custom,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum RgbCommand {
    /// Set a static hex color (#RRGGBB) on one zone or all zones.
    Static {
        /// Hex RGB color (e.g. #00E5FF or 00E5FF).
        hex: String,

        /// Target keyboard zone (1, 2, 3, 4, or all).
        #[arg(long, value_enum, default_value_t = RgbZoneArg::All)]
        zone: RgbZoneArg,

        /// Logical brightness percentage (0..=100).
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u8).range(0..=100))]
        brightness: u8,
    },

    /// Apply a lighting effect (breathing, spectrum, wave, cycle, or off).
    Effect {
        #[arg(value_enum)]
        kind: RgbEffectArg,

        /// Base hex RGB color (used by breathing, wave, and cycle; defaults to #00E5FF).
        #[arg(long)]
        color: Option<String>,

        /// Logical brightness percentage (0..=100).
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u8).range(0..=100))]
        brightness: u8,

        /// Animation speed (1..=10).
        #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u8).range(1..=10))]
        speed: u8,
    },

    /// Flash Zones 1-4 (Red/Green/Blue/Amber) to verify [8,9,10,11] vs [0,1,2,3] mapping.
    Identify,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum RgbZoneArg {
    #[value(name = "1")]
    Zone1,
    #[value(name = "2")]
    Zone2,
    #[value(name = "3")]
    Zone3,
    #[value(name = "4")]
    Zone4,
    #[value(name = "all")]
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum RgbEffectArg {
    Breathing,
    Spectrum,
    Wave,
    Cycle,
    Off,
}

#[derive(Debug, Subcommand)]
pub enum OcCommand {
    /// Show NVIDIA GPU OC capabilities, live clocks/offsets, safe clamps & BIOS OC status.
    Status,

    /// Apply clamped NVIDIA GPU Core & Memory P0 clock offsets (requires --confirm to apply).
    Set(OcSetArgs),

    /// Emergency reset GPU clocks to stock 0 / 0 MHz immediately.
    Reset,
}

#[derive(Debug, Args)]
pub struct OcSetArgs {
    /// Core clock offset in MHz (strictly clamped to [-300, +200] ∩ driver range).
    #[arg(long, allow_hyphen_values = true)]
    pub core: i32,

    /// Memory clock offset in MHz (strictly clamped to [-500, +600] ∩ driver range).
    #[arg(long, allow_hyphen_values = true)]
    pub mem: i32,

    /// Acknowledge overclock safety limits and apply immediately.
    #[arg(long)]
    pub confirm: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum BoostModeArg {
    Disabled,
    Enabled,
    Aggressive,
    EfficientEnabled,
    EfficientAggressive,
}

impl From<BoostModeArg> for PowerBoostMode {
    fn from(value: BoostModeArg) -> Self {
        match value {
            BoostModeArg::Disabled => PowerBoostMode::Disabled,
            BoostModeArg::Enabled => PowerBoostMode::Enabled,
            BoostModeArg::Aggressive => PowerBoostMode::Aggressive,
            BoostModeArg::EfficientEnabled => PowerBoostMode::EfficientEnabled,
            BoostModeArg::EfficientAggressive => PowerBoostMode::EfficientAggressive,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum ProfilesCommand {
    /// List all available built-in and custom profiles.
    List,

    /// Activate a profile by its ID (e.g. valorant-competitive, cs2-max-fps, balanced-daily).
    Activate { id: String },
}

// --- Structured JSON Response Payloads ---

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusOutput {
    capabilities: HardwareCapabilities,
    telemetry: TelemetrySnapshot,
    active_power_plan: PowerPlanPreset,
    active_cpu_boost: PowerBoostMode,
    bios_oc: BiosOcReport,
    awcc_conflicts: AwccConflictReport,
    warnings: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct GModeOutput {
    action: &'static str,
    g_mode_active: bool,
    active_mode: ThermalMode,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ThermalOutput {
    active_mode: ThermalMode,
    g_mode_active: bool,
    full_speed_active: bool,
    cpu_boost_applied: Option<u8>,
    gpu_boost_applied: Option<u8>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RgbOutput {
    action: &'static str,
    zone: String,
    brightness: u8,
    colors: Vec<String>,
    zone_ids: [u8; 4],
    effect: RgbEffect,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RgbIdentifyZoneEntry {
    zone_number: u8,
    label: String,
    hardware_zone_id: u8,
    color_hex: String,
    color_name: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RgbIdentifyOutput {
    device_model: String,
    protocol: String,
    zone_ids: [u8; 4],
    zones: Vec<RgbIdentifyZoneEntry>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OcStatusOutput {
    gpu: GpuCapabilities,
    metrics: GpuMetrics,
    bios_oc: BiosOcReport,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OcSetOutput {
    applied: bool,
    confirmation_required: bool,
    was_clamped: bool,
    requested: GpuOcConfig,
    clamped: GpuOcConfig,
    limits: GpuOcLimits,
    message: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OcResetOutput {
    reset: bool,
    offsets: GpuOcConfig,
    message: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TccOutput {
    requested_offset_c: u8,
    applied_offset_c: u8,
    effective_limit_c: u8,
    config: TccConfig,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BoostOutput {
    cpu_boost_mode: PowerBoostMode,
    setting_guid: &'static str,
    index: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProfilesListOutput {
    profiles: Vec<GameProfile>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DiagnosticsWriteOutput {
    path: String,
    sanitized: bool,
    device_model: String,
    bios_version: String,
}

/// Execute a parsed [`Cli`] command against `backend`, returning the formatted output string.
pub fn run_cli(
    cli: &Cli,
    backend: &dyn HardwareBackend,
    extra_notes: &[String],
) -> CoreResult<String> {
    match &cli.command {
        Commands::Status => cmd_status(backend, cli.json, extra_notes),
        Commands::Gmode { action } => cmd_gmode(backend, *action, cli.json),
        Commands::Thermal {
            mode,
            cpu_boost,
            gpu_boost,
        } => cmd_thermal(backend, *mode, *cpu_boost, *gpu_boost, cli.json),
        Commands::Rgb { command } => cmd_rgb(backend, command, cli.json),
        Commands::Oc { command } => cmd_oc(backend, command, cli.json),
        Commands::Tcc { offset } => cmd_tcc(backend, *offset, cli.json),
        Commands::Boost { mode } => cmd_boost(backend, *mode, cli.json),
        Commands::Profiles { command } => cmd_profiles(backend, command, cli.json),
        Commands::Diagnostics { out } => cmd_diagnostics(backend, out.as_deref(), extra_notes),
    }
}

fn to_pretty_json<T: Serialize>(value: &T) -> CoreResult<String> {
    serde_json::to_string_pretty(value)
        .map_err(|e| CoreError::Internal(format!("failed to serialize CLI JSON output: {e}")))
}

fn cmd_status(
    backend: &dyn HardwareBackend,
    json_mode: bool,
    extra_notes: &[String],
) -> CoreResult<String> {
    let caps = backend.probe_hardware()?;
    let mut warnings = extra_notes.to_vec();

    let telemetry = match backend.read_snapshot(None, None) {
        Ok(snap) => snap,
        Err(err) => {
            warnings.push(format!("Thermal telemetry unavailable: {err}"));
            TelemetrySnapshot {
                timestamp_ms: current_timestamp_ms(),
                cpu_temp_c: None,
                gpu_temp_c: None,
                ambient_temp_c: None,
                cpu_fan_rpm: None,
                gpu_fan_rpm: None,
                cpu_fan_percent: None,
                gpu_fan_percent: None,
                fans: Vec::new(),
                active_mode: ThermalMode::Balanced,
                g_mode_active: false,
                full_speed_active: false,
                tcc_offset_c: None,
                gpu_core_clock_mhz: None,
                gpu_mem_clock_mhz: None,
                gpu_utilization_percent: None,
                gpu_power_watts: None,
                gpu_core_offset_mhz: 0,
                gpu_mem_offset_mhz: 0,
                dgpu_sleeping: false,
                on_ac_power: backend.is_on_ac_power(),
                active_profile_id: None,
                detected_game: None,
            }
        }
    };

    let active_power_plan = backend.overclock().get_power_plan().unwrap_or_default();
    let active_cpu_boost = backend.overclock().get_cpu_boost_mode().unwrap_or_default();

    let out = StatusOutput {
        bios_oc: caps.bios_oc.clone(),
        awcc_conflicts: caps.awcc_conflicts.clone(),
        capabilities: caps,
        telemetry,
        active_power_plan,
        active_cpu_boost,
        warnings,
    };

    if json_mode {
        return to_pretty_json(&out);
    }

    let mut lines = Vec::new();
    let mode_tag = if out.capabilities.is_mock {
        " [MOCK]"
    } else {
        ""
    };
    lines.push(format!(
        "G-Command Status{mode_tag} — {} (BIOS {})",
        out.capabilities.device_model, out.capabilities.bios_version
    ));
    lines.push(format!(
        "Thermal Mode : {} | G-Mode: {} | Full Speed: {}",
        out.telemetry.active_mode.display_name(),
        if out.telemetry.g_mode_active {
            "ON"
        } else {
            "OFF"
        },
        if out.telemetry.full_speed_active {
            "ON"
        } else {
            "OFF"
        }
    ));
    lines.push(format!(
        "Temperatures : CPU {} | GPU {}",
        format_opt_temp(out.telemetry.cpu_temp_c),
        format_opt_temp(out.telemetry.gpu_temp_c)
    ));
    lines.push(format!(
        "Fan RPMs     : CPU {} | GPU {}",
        format_opt_fan(out.telemetry.cpu_fan_rpm, out.telemetry.cpu_fan_percent),
        format_opt_fan(out.telemetry.gpu_fan_rpm, out.telemetry.gpu_fan_percent)
    ));
    lines.push(format!(
        "GPU          : {} | Offsets: {:+} MHz Core / {:+} MHz Mem",
        out.capabilities
            .gpu
            .gpu_name
            .as_deref()
            .unwrap_or("Unavailable"),
        out.telemetry.gpu_core_offset_mhz,
        out.telemetry.gpu_mem_offset_mhz
    ));
    lines.push(format!(
        "TCC Offset   : {} (effective limit: {}°C)",
        out.telemetry
            .tcc_offset_c
            .map(|v| format!("{v}°C"))
            .unwrap_or_else(|| "Unsupported".to_string()),
        out.bios_oc.tcc.effective_limit_c()
    ));
    lines.push(format!(
        "BIOS OC      : {:?} | Power Plan: {:?} | CPU Boost: {:?}",
        out.bios_oc.status, out.active_power_plan, out.active_cpu_boost
    ));
    lines.push(format!(
        "RGB Keyboard : {} (zones: {})",
        out.capabilities.rgb.protocol_name, out.capabilities.rgb.zone_count
    ));
    lines.push(format!(
        "AWCC Check   : {} ({})",
        if out.awcc_conflicts.has_conflict {
            "CONFLICT DETECTED"
        } else {
            "Clean"
        },
        out.awcc_conflicts.summary
    ));
    for w in &out.warnings {
        lines.push(format!("Warning      : {w}"));
    }

    Ok(lines.join("\n"))
}

fn cmd_gmode(
    backend: &dyn HardwareBackend,
    action: GModeAction,
    json_mode: bool,
) -> CoreResult<String> {
    let target = match action {
        GModeAction::On => true,
        GModeAction::Off => false,
        GModeAction::Toggle => !backend.thermal().read_telemetry()?.g_mode_active,
    };

    backend.thermal().set_g_mode(target)?;
    let tel = backend.thermal().read_telemetry()?;

    let out = GModeOutput {
        action: match action {
            GModeAction::On => "on",
            GModeAction::Off => "off",
            GModeAction::Toggle => "toggle",
        },
        g_mode_active: tel.g_mode_active,
        active_mode: tel.active_mode,
    };

    if json_mode {
        return to_pretty_json(&out);
    }

    Ok(format!(
        "G-Mode is now {} (active thermal mode: {})",
        if out.g_mode_active { "ON" } else { "OFF" },
        out.active_mode.display_name()
    ))
}

fn cmd_thermal(
    backend: &dyn HardwareBackend,
    mode_arg: ThermalModeArg,
    cpu_boost: Option<u8>,
    gpu_boost: Option<u8>,
    json_mode: bool,
) -> CoreResult<String> {
    let requested_mode: ThermalMode = mode_arg.into();
    let has_manual_boost = cpu_boost.is_some() || gpu_boost.is_some();

    if has_manual_boost {
        backend.thermal().set_thermal_mode(ThermalMode::Custom)?;
    } else if requested_mode == ThermalMode::FullSpeed {
        backend.thermal().set_full_speed(true)?;
    } else {
        backend.thermal().set_thermal_mode(requested_mode)?;
    }

    let mut applied_cpu = None;
    let mut applied_gpu = None;

    if has_manual_boost {
        let telemetry = backend.thermal().read_telemetry().ok();
        let cpu_fan_id = telemetry
            .as_ref()
            .and_then(|t| t.fans.iter().find(|f| f.role == FanRole::Cpu).map(|f| f.id))
            .unwrap_or(FAN_ID_CPU_1);
        let gpu_fan_id = telemetry
            .as_ref()
            .and_then(|t| t.fans.iter().find(|f| f.role == FanRole::Gpu).map(|f| f.id))
            .unwrap_or(FAN_ID_GPU_1);

        if let Some(boost) = cpu_boost {
            let clamped = clamp_fan_boost(boost);
            backend.thermal().set_fan_boost(cpu_fan_id, clamped)?;
            applied_cpu = Some(clamped);
        }
        if let Some(boost) = gpu_boost {
            let clamped = clamp_fan_boost(boost);
            backend.thermal().set_fan_boost(gpu_fan_id, clamped)?;
            applied_gpu = Some(clamped);
        }
    }

    let tel = backend.thermal().read_telemetry()?;
    let out = ThermalOutput {
        active_mode: tel.active_mode,
        g_mode_active: tel.g_mode_active,
        full_speed_active: tel.full_speed_active,
        cpu_boost_applied: applied_cpu,
        gpu_boost_applied: applied_gpu,
    };

    if json_mode {
        return to_pretty_json(&out);
    }

    let mut msg = format!(
        "Thermal mode set to {} (G-Mode: {}, Full Speed: {})",
        out.active_mode.display_name(),
        if out.g_mode_active { "ON" } else { "OFF" },
        if out.full_speed_active { "ON" } else { "OFF" }
    );
    if let Some(cpu) = out.cpu_boost_applied {
        msg.push_str(&format!(" | CPU fan boost: {cpu}%"));
    }
    if let Some(gpu) = out.gpu_boost_applied {
        msg.push_str(&format!(" | GPU fan boost: {gpu}%"));
    }
    Ok(msg)
}

fn cmd_rgb(
    backend: &dyn HardwareBackend,
    command: &RgbCommand,
    json_mode: bool,
) -> CoreResult<String> {
    let device_model = backend.device_model();
    let zone_config = default_zone_config_for_model(&device_model);

    match command {
        RgbCommand::Static {
            hex,
            zone,
            brightness,
        } => {
            let color = RgbColor::from_hex(hex)?;
            let brightness = clamp_rgb_brightness(*brightness);

            let (zone_label, colors) = match zone {
                RgbZoneArg::All => ("all".to_string(), vec![color; 4]),
                RgbZoneArg::Zone1 => (
                    "1".to_string(),
                    vec![color, RgbColor::OFF, RgbColor::OFF, RgbColor::OFF],
                ),
                RgbZoneArg::Zone2 => (
                    "2".to_string(),
                    vec![RgbColor::OFF, color, RgbColor::OFF, RgbColor::OFF],
                ),
                RgbZoneArg::Zone3 => (
                    "3".to_string(),
                    vec![RgbColor::OFF, RgbColor::OFF, color, RgbColor::OFF],
                ),
                RgbZoneArg::Zone4 => (
                    "4".to_string(),
                    vec![RgbColor::OFF, RgbColor::OFF, RgbColor::OFF, color],
                ),
            };

            backend
                .rgb()
                .apply_frame(&colors, brightness, &zone_config)?;

            let out = RgbOutput {
                action: "static",
                zone: zone_label.clone(),
                brightness,
                colors: colors.iter().map(|c| c.to_hex()).collect(),
                zone_ids: zone_config.zone_ids,
                effect: RgbEffect::Static { zones: colors },
            };

            if json_mode {
                return to_pretty_json(&out);
            }

            Ok(format!(
                "RGB static color {} applied to zone {} (brightness: {}%, zone IDs: {:?})",
                color.to_hex(),
                zone_label,
                brightness,
                zone_config.zone_ids
            ))
        }
        RgbCommand::Effect {
            kind,
            color,
            brightness,
            speed,
        } => {
            let brightness = clamp_rgb_brightness(*brightness);
            let speed = clamp_rgb_speed(*speed);
            let base_color = match color {
                Some(hex) => RgbColor::from_hex(hex)?,
                None => RgbColor::CYAN,
            };

            let effect = match kind {
                RgbEffectArg::Off => RgbEffect::Off,
                RgbEffectArg::Breathing => RgbEffect::Breathing {
                    color: base_color,
                    speed,
                },
                RgbEffectArg::Spectrum => RgbEffect::Spectrum { speed },
                RgbEffectArg::Wave => RgbEffect::Wave {
                    colors: vec![base_color, RgbColor::RED, RgbColor::AMBER, RgbColor::GREEN],
                    speed,
                },
                RgbEffectArg::Cycle => RgbEffect::Morph {
                    colors: vec![base_color, RgbColor::CYAN, RgbColor::RED, RgbColor::GREEN],
                    speed,
                },
            };

            if matches!(effect, RgbEffect::Off) {
                backend.rgb().turn_off(&zone_config)?;
            } else {
                let state = RgbState {
                    enabled: true,
                    brightness,
                    effect: effect.clone(),
                    zone_config: zone_config.clone(),
                };
                backend.rgb().apply_state(&state)?;
            }

            let out = RgbOutput {
                action: "effect",
                zone: "all".to_string(),
                brightness: if matches!(effect, RgbEffect::Off) {
                    0
                } else {
                    brightness
                },
                colors: vec![base_color.to_hex()],
                zone_ids: zone_config.zone_ids,
                effect,
            };

            if json_mode {
                return to_pretty_json(&out);
            }

            Ok(format!(
                "RGB effect {:?} applied (brightness: {}%, speed: {}, color: {})",
                kind,
                out.brightness,
                speed,
                base_color.to_hex()
            ))
        }
        RgbCommand::Identify => {
            let caps = backend.rgb().probe_device()?;
            let mut active_zones = zone_config.clone();
            active_zones.zone_ids = caps.default_zone_ids;

            let color_names = ["Red", "Green", "Blue", "Amber"];
            let mut entries = Vec::with_capacity(4);

            for idx in 0..4 {
                let hw_id = active_zones.zone_ids[idx];
                let color = IDENTIFY_ZONE_COLORS[idx];
                backend.rgb().probe_zone(hw_id, color)?;
                if !backend.is_mock() {
                    std::thread::sleep(Duration::from_millis(450));
                }
                entries.push(RgbIdentifyZoneEntry {
                    zone_number: (idx + 1) as u8,
                    label: active_zones.labels[idx].clone(),
                    hardware_zone_id: hw_id,
                    color_hex: color.to_hex(),
                    color_name: color_names[idx],
                });
            }

            // Finish by displaying all 4 signature colors simultaneously.
            backend
                .rgb()
                .apply_frame(&IDENTIFY_ZONE_COLORS, 100, &active_zones)?;

            let out = RgbIdentifyOutput {
                device_model,
                protocol: caps.protocol_name,
                zone_ids: active_zones.zone_ids,
                zones: entries,
            };

            if json_mode {
                return to_pretty_json(&out);
            }

            let mut lines = vec![format!(
                "RGB Zone Identify — {} ({}, zone IDs: {:?})",
                out.device_model, out.protocol, out.zone_ids
            )];
            for entry in &out.zones {
                lines.push(format!(
                    "  Zone {} ({:<12}) -> HW ID {:>2} -> {} ({})",
                    entry.zone_number,
                    entry.label,
                    entry.hardware_zone_id,
                    entry.color_name,
                    entry.color_hex
                ));
            }
            lines.push(
                "Verify left-to-right keyboard zones match Red/Green/Blue/Amber ([8,9,10,11] for G15/G16 vs [0,1,2,3] for G5/G7)."
                    .to_string(),
            );
            Ok(lines.join("\n"))
        }
    }
}

fn cmd_oc(
    backend: &dyn HardwareBackend,
    command: &OcCommand,
    json_mode: bool,
) -> CoreResult<String> {
    match command {
        OcCommand::Status => {
            let gpu = backend.overclock().probe_gpu().unwrap_or_default();
            let metrics = backend
                .overclock()
                .read_gpu_metrics(backend.is_on_ac_power(), true)
                .unwrap_or_default();
            let mut bios_oc = backend.overclock().get_bios_oc_report().unwrap_or_default();
            if let Ok(tcc) = backend.thermal().get_tcc_config() {
                bios_oc.tcc = tcc;
            }
            if let Ok(mem_oc) = backend.thermal().get_memory_oc_status() {
                bios_oc.memory_oc = mem_oc;
            }

            let out = OcStatusOutput {
                gpu,
                metrics,
                bios_oc,
            };

            if json_mode {
                return to_pretty_json(&out);
            }

            let lines = [
                format!(
                    "GPU Model     : {}",
                    out.gpu.gpu_name.as_deref().unwrap_or("Unavailable")
                ),
                format!(
                    "NVAPI Status  : available={} | oc_supported={} | voltage_locked={}",
                    out.gpu.nvapi_available, out.gpu.supports_oc, out.gpu.limits.voltage_locked
                ),
                format!(
                    "Safe Limits   : Core [{:+}, {:+}] MHz | Memory [{:+}, {:+}] MHz",
                    out.gpu.limits.core_min_mhz,
                    out.gpu.limits.core_max_mhz,
                    out.gpu.limits.mem_min_mhz,
                    out.gpu.limits.mem_max_mhz
                ),
                format!(
                    "Active Offset : {:+} MHz Core / {:+} MHz Mem",
                    out.metrics.core_offset_mhz, out.metrics.mem_offset_mhz
                ),
                format!(
                    "Live Clocks   : Core {} | Mem {} | Temp {}",
                    out.metrics
                        .core_clock_mhz
                        .map(|v| format!("{v} MHz"))
                        .unwrap_or_else(|| "N/A".to_string()),
                    out.metrics
                        .mem_clock_mhz
                        .map(|v| format!("{v} MHz"))
                        .unwrap_or_else(|| "N/A".to_string()),
                    format_opt_temp(out.metrics.gpu_temp_c)
                ),
                format!(
                    "BIOS OC       : {:?} | TCC Offset: {}°C (limit {}°C) | XMP Profile: {}",
                    out.bios_oc.status,
                    out.bios_oc.tcc.current_offset_c,
                    out.bios_oc.tcc.effective_limit_c(),
                    out.bios_oc.memory_oc.current_xmp_profile
                ),
            ];
            Ok(lines.join("\n"))
        }
        OcCommand::Set(args) => {
            let requested = GpuOcConfig {
                core_offset_mhz: args.core,
                mem_offset_mhz: args.mem,
            };
            let limits = backend
                .overclock()
                .probe_gpu()
                .map(|caps| caps.limits)
                .unwrap_or_else(|_| GpuOcLimits::default());
            let clamped = clamp_gpu_oc(requested, Some(&limits));
            let was_clamped = clamped != requested;

            if !args.confirm {
                let message = format!(
                    "WARNING: GPU overclock NOT applied (missing --confirm). Requested {:+}/{:+} MHz -> safe clamped {:+}/{:+} MHz (limits: core [{:+},{:+}], mem [{:+},{:+}], voltage locked). Re-run with --confirm to apply.",
                    requested.core_offset_mhz,
                    requested.mem_offset_mhz,
                    clamped.core_offset_mhz,
                    clamped.mem_offset_mhz,
                    limits.core_min_mhz,
                    limits.core_max_mhz,
                    limits.mem_min_mhz,
                    limits.mem_max_mhz
                );
                let out = OcSetOutput {
                    applied: false,
                    confirmation_required: true,
                    was_clamped,
                    requested,
                    clamped,
                    limits,
                    message: message.clone(),
                };
                if json_mode {
                    return to_pretty_json(&out);
                }
                return Ok(message);
            }

            let applied = backend.overclock().apply_gpu_oc(clamped)?;
            let was_clamped = applied != requested;
            let message = if was_clamped {
                format!(
                    "GPU OC applied & confirmed (clamped from {:+}/{:+} MHz to safe {:+}/{:+} MHz; voltage locked).",
                    requested.core_offset_mhz,
                    requested.mem_offset_mhz,
                    applied.core_offset_mhz,
                    applied.mem_offset_mhz
                )
            } else {
                format!(
                    "GPU OC applied & confirmed: {:+} MHz Core / {:+} MHz Mem (voltage locked).",
                    applied.core_offset_mhz, applied.mem_offset_mhz
                )
            };

            let out = OcSetOutput {
                applied: true,
                confirmation_required: false,
                was_clamped,
                requested,
                clamped: applied,
                limits,
                message: message.clone(),
            };

            if json_mode {
                return to_pretty_json(&out);
            }
            Ok(message)
        }
        OcCommand::Reset => {
            backend.overclock().reset_gpu_oc()?;
            let out = OcResetOutput {
                reset: true,
                offsets: GpuOcConfig::stock(),
                message: "Emergency GPU OC reset complete: clocks restored to 0 / 0 MHz stock."
                    .to_string(),
            };
            if json_mode {
                return to_pretty_json(&out);
            }
            Ok(out.message)
        }
    }
}

fn cmd_tcc(backend: &dyn HardwareBackend, offset: u8, json_mode: bool) -> CoreResult<String> {
    let bios_max = backend
        .thermal()
        .get_tcc_config()
        .ok()
        .map(|cfg| cfg.max_offset_c);
    let clamped = clamp_tcc_offset(offset, bios_max);
    backend.thermal().set_tcc_offset(clamped)?;
    let config = backend.thermal().get_tcc_config()?;

    let out = TccOutput {
        requested_offset_c: offset,
        applied_offset_c: config.current_offset_c,
        effective_limit_c: config.effective_limit_c(),
        config,
    };

    if json_mode {
        return to_pretty_json(&out);
    }

    Ok(format!(
        "TCC Activation Offset set to {}°C (effective CPU thermal cap: {}°C, TjMax: {}°C)",
        out.applied_offset_c, out.effective_limit_c, out.config.max_tcc_c
    ))
}

fn cmd_boost(
    backend: &dyn HardwareBackend,
    mode_arg: BoostModeArg,
    json_mode: bool,
) -> CoreResult<String> {
    let mode: PowerBoostMode = mode_arg.into();
    backend.overclock().set_cpu_boost_mode(mode)?;
    let confirmed = backend.overclock().get_cpu_boost_mode().unwrap_or(mode);

    let out = BoostOutput {
        cpu_boost_mode: confirmed,
        setting_guid: PowerBoostMode::SETTING_GUID,
        index: confirmed.to_index(),
    };

    if json_mode {
        return to_pretty_json(&out);
    }

    Ok(format!(
        "Windows PERFBOOSTMODE set to {:?} (index {}, GUID {{{}}})",
        out.cpu_boost_mode, out.index, out.setting_guid
    ))
}

fn load_profiles(backend: &dyn HardwareBackend) -> Vec<GameProfile> {
    if backend.is_mock() {
        return builtin_profiles();
    }
    ConfigStore::default_store()
        .load()
        .map(|cfg| cfg.profiles)
        .unwrap_or_else(|_| builtin_profiles())
}

fn cmd_profiles(
    backend: &dyn HardwareBackend,
    command: &ProfilesCommand,
    json_mode: bool,
) -> CoreResult<String> {
    let profiles = load_profiles(backend);

    match command {
        ProfilesCommand::List => {
            if json_mode {
                return to_pretty_json(&ProfilesListOutput { profiles });
            }

            let mut lines = vec!["Available G-Command Profiles:".to_string()];
            for p in &profiles {
                let exes = if p.executables.is_empty() {
                    "manual".to_string()
                } else {
                    p.executables.join(", ")
                };
                lines.push(format!(
                    "  {:<22} | {:<20} | mode={:<12} | gmode={} | exes=[{}]",
                    p.id,
                    p.name,
                    p.thermal_mode.display_name(),
                    if p.g_mode { "on" } else { "off" },
                    exes
                ));
            }
            Ok(lines.join("\n"))
        }
        ProfilesCommand::Activate { id } => {
            let profile = profiles
                .iter()
                .find(|p| p.id.eq_ignore_ascii_case(id))
                .ok_or_else(|| {
                    CoreError::ProfileNotFound(format!(
                        "profile '{id}' not found (run `profiles list` to see available IDs)"
                    ))
                })?;

            let report: ProfileApplyReport = apply_profile_to_backend(profile, backend);

            if json_mode {
                return to_pretty_json(&report);
            }

            let mut lines = vec![format!(
                "Activated profile '{}' ({}): thermal={}, tcc={}, powerPlan={}, cpuBoost={}, gpuOc={}, rgb={}",
                profile.id,
                profile.name,
                report.thermal_applied,
                report.tcc_applied,
                report.power_plan_applied,
                report.cpu_boost_applied,
                report.gpu_oc_applied,
                report.rgb_applied
            )];
            for w in &report.warnings {
                lines.push(format!("  Warning: {w}"));
            }
            Ok(lines.join("\n"))
        }
    }
}

fn cmd_diagnostics(
    backend: &dyn HardwareBackend,
    out_path: Option<&std::path::Path>,
    extra_notes: &[String],
) -> CoreResult<String> {
    let report = build_diagnostic_report(backend, extra_notes.to_vec())?;

    if let Some(path) = out_path {
        write_diagnostic_report(&report, path)?;
        let summary = DiagnosticsWriteOutput {
            path: path.display().to_string(),
            sanitized: report.sanitized,
            device_model: report.capabilities.device_model,
            bios_version: report.capabilities.bios_version,
        };
        return to_pretty_json(&summary);
    }

    to_pretty_json(&report)
}

fn format_opt_temp(temp: Option<f32>) -> String {
    temp.map(|t| format!("{t:.1}°C"))
        .unwrap_or_else(|| "N/A".to_string())
}

fn format_opt_fan(rpm: Option<u32>, pct: Option<u8>) -> String {
    match (rpm, pct) {
        (Some(r), Some(p)) => format!("{r} RPM ({p}%)"),
        (Some(r), None) => format!("{r} RPM"),
        _ => "N/A".to_string(),
    }
}
