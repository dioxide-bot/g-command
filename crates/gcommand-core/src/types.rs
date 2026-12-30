//! Shared domain, hardware protocol, telemetry, and IPC types for G-Command.
//!
//! All types use `#[serde(rename_all = "camelCase")]` so Rust crates, the Tauri v2 IPC
//! layer, the React/TypeScript frontend, and the headless CLI share an exact 1:1 JSON schema.

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};

/// Dell AWCC ACPI-WMI thermal profile table family supported by a laptop's BIOS.
///
/// Per `HARDWARE_SPEC.md` §1.4, a Dell G-Series system exposes either USTT (`0xA0..=0xA5`)
/// on modern G15/G16 systems or Legacy (`0x96..=0x99`) on older G3/G5/G7 systems — never both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThermalTableKind {
    /// Modern User Selectable Thermal Tables (`0xA0..=0xA5`, Dell G15/G16).
    Ustt,
    /// Legacy AWCC thermal tables (`0x96..=0x99`, older Dell G3/G5/G7).
    Legacy,
    /// Could not be determined (unsupported or mock-disabled system).
    #[default]
    Unknown,
}

/// Thermal & cooling mode mapped to Dell AWCC `Thermal_Control` (`0x15`) profile IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThermalMode {
    /// Default everyday profile (`0xA0` USTT / `0x97` Legacy).
    #[default]
    Balanced,
    /// Elevated performance curve (`0xA1` USTT / `0x98` Legacy).
    #[serde(alias = "performance")]
    BalancedPerformance,
    /// Lower skin temperatures / higher fan floor (`0xA2` USTT only).
    Cool,
    /// Low fan noise / reduced power envelope (`0xA3` USTT / `0x96` Legacy).
    Quiet,
    /// 100% fan speed without G-Mode power boost (`0xA4` USTT / `0x99` Legacy).
    FullSpeed,
    /// Minimum power draw on battery (`0xA5` USTT only).
    BatterySaver,
    /// Dell G-Series Game Shift / G-Mode (`0xAB` + `GameShiftStatus 0x25`).
    GMode,
    /// Custom manual fan boost mode (`0x00` — required to unlock `SetFanBoost`).
    #[serde(alias = "manual")]
    Custom,
}

impl ThermalMode {
    /// Raw WMI profile byte for `Custom (0x00)`.
    pub const WMI_CUSTOM: u8 = 0x00;
    /// Raw WMI profile byte for `G-Mode (0xAB)`.
    pub const WMI_GMODE: u8 = 0xAB;

    /// Raw WMI profile bytes for the Legacy table (`0x96..=0x99`).
    pub const WMI_LEGACY_QUIET: u8 = 0x96;
    pub const WMI_LEGACY_BALANCED: u8 = 0x97;
    pub const WMI_LEGACY_BALANCED_PERFORMANCE: u8 = 0x98;
    pub const WMI_LEGACY_FULL_SPEED: u8 = 0x99;

    /// Raw WMI profile bytes for the USTT table (`0xA0..=0xA5`).
    pub const WMI_USTT_BALANCED: u8 = 0xA0;
    pub const WMI_USTT_BALANCED_PERFORMANCE: u8 = 0xA1;
    pub const WMI_USTT_COOL: u8 = 0xA2;
    pub const WMI_USTT_QUIET: u8 = 0xA3;
    pub const WMI_USTT_FULL_SPEED: u8 = 0xA4;
    pub const WMI_USTT_BATTERY_SAVER: u8 = 0xA5;

    /// Convert this `ThermalMode` to the Dell AWCC WMI profile code for the given table.
    ///
    /// Returns `None` if the mode is not defined in the selected table (e.g., `Cool` or
    /// `BatterySaver` on a Legacy BIOS table).
    pub const fn to_wmi_code(self, table: ThermalTableKind) -> Option<u8> {
        match self {
            Self::Custom => Some(Self::WMI_CUSTOM),
            Self::GMode => Some(Self::WMI_GMODE),
            Self::Balanced => match table {
                ThermalTableKind::Ustt => Some(Self::WMI_USTT_BALANCED),
                ThermalTableKind::Legacy => Some(Self::WMI_LEGACY_BALANCED),
                ThermalTableKind::Unknown => None,
            },
            Self::BalancedPerformance => match table {
                ThermalTableKind::Ustt => Some(Self::WMI_USTT_BALANCED_PERFORMANCE),
                ThermalTableKind::Legacy => Some(Self::WMI_LEGACY_BALANCED_PERFORMANCE),
                ThermalTableKind::Unknown => None,
            },
            Self::Cool => match table {
                ThermalTableKind::Ustt => Some(Self::WMI_USTT_COOL),
                ThermalTableKind::Legacy | ThermalTableKind::Unknown => None,
            },
            Self::Quiet => match table {
                ThermalTableKind::Ustt => Some(Self::WMI_USTT_QUIET),
                ThermalTableKind::Legacy => Some(Self::WMI_LEGACY_QUIET),
                ThermalTableKind::Unknown => None,
            },
            Self::FullSpeed => match table {
                ThermalTableKind::Ustt => Some(Self::WMI_USTT_FULL_SPEED),
                ThermalTableKind::Legacy => Some(Self::WMI_LEGACY_FULL_SPEED),
                ThermalTableKind::Unknown => None,
            },
            Self::BatterySaver => match table {
                ThermalTableKind::Ustt => Some(Self::WMI_USTT_BATTERY_SAVER),
                ThermalTableKind::Legacy | ThermalTableKind::Unknown => None,
            },
        }
    }

    /// Decode a raw Dell AWCC WMI profile byte into `(ThermalMode, Option<ThermalTableKind>)`.
    ///
    /// Table-independent codes (`0x00` Custom, `0xAB` G-Mode) return `None` for the table kind.
    pub const fn from_wmi_code(code: u8) -> Option<(Self, Option<ThermalTableKind>)> {
        match code {
            Self::WMI_CUSTOM => Some((Self::Custom, None)),
            Self::WMI_GMODE => Some((Self::GMode, None)),
            Self::WMI_LEGACY_QUIET => Some((Self::Quiet, Some(ThermalTableKind::Legacy))),
            Self::WMI_LEGACY_BALANCED => Some((Self::Balanced, Some(ThermalTableKind::Legacy))),
            Self::WMI_LEGACY_BALANCED_PERFORMANCE => {
                Some((Self::BalancedPerformance, Some(ThermalTableKind::Legacy)))
            }
            Self::WMI_LEGACY_FULL_SPEED => Some((Self::FullSpeed, Some(ThermalTableKind::Legacy))),
            Self::WMI_USTT_BALANCED => Some((Self::Balanced, Some(ThermalTableKind::Ustt))),
            Self::WMI_USTT_BALANCED_PERFORMANCE => {
                Some((Self::BalancedPerformance, Some(ThermalTableKind::Ustt)))
            }
            Self::WMI_USTT_COOL => Some((Self::Cool, Some(ThermalTableKind::Ustt))),
            Self::WMI_USTT_QUIET => Some((Self::Quiet, Some(ThermalTableKind::Ustt))),
            Self::WMI_USTT_FULL_SPEED => Some((Self::FullSpeed, Some(ThermalTableKind::Ustt))),
            Self::WMI_USTT_BATTERY_SAVER => {
                Some((Self::BatterySaver, Some(ThermalTableKind::Ustt)))
            }
            _ => None,
        }
    }

    /// Human-readable display label.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Balanced => "Balanced",
            Self::BalancedPerformance => "Performance",
            Self::Cool => "Cool",
            Self::Quiet => "Quiet",
            Self::FullSpeed => "Full Speed",
            Self::BatterySaver => "Battery Saver",
            Self::GMode => "G-Mode",
            Self::Custom => "Custom",
        }
    }
}

/// Functional role of a discovered laptop fan (derived via `GetFanSensors` `0x13`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FanRole {
    /// Associated with CPU sensor (`0x01`), e.g. fan `0x32` / `0x3B`.
    Cpu,
    /// Associated with GPU sensor (`0x06`), e.g. fan `0x33` / `0x3C`.
    Gpu,
    /// Associated with chassis/motherboard thermistor (`0x03`).
    Chassis,
    #[default]
    Unknown,
}

/// Real-time state and bounds of an individual system fan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FanInfo {
    /// Raw Dell AWCC fan ID (`0x31..=0x63`, e.g., `0x32` CPU Fan 1, `0x33` GPU Fan 1).
    pub id: u8,
    /// Human-readable label (e.g., `"CPU Fan"`, `"GPU Fan"`).
    pub name: String,
    /// Mapped cooling target.
    pub role: FanRole,
    /// Current fan speed in RPM (`Thermal_Information` op `0x05`).
    pub rpm: u32,
    /// Fan speed percentage `0..=100` (op `0x06` or fallback `(rpm * 100) / max_rpm`).
    pub percent: u8,
    /// Reported minimum RPM (op `0x08`).
    pub min_rpm: u32,
    /// Reported (or dynamically observed peak) maximum RPM (op `0x09`).
    pub max_rpm: u32,
    /// Current fan boost percentage `0..=100` (op `0x0C`).
    pub boost_percent: u8,
    /// Temperature sensor IDs associated with this fan (`GetFanSensors`).
    pub sensor_ids: Vec<u8>,
}

/// Individual WMI temperature sensor reading.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThermalSensorInfo {
    /// Raw sensor ID (`0x01` CPU, `0x03` Front/MB, `0x06` GPU).
    pub id: u8,
    pub name: String,
    /// Sanitized temperature in °C (`None` when raw value is `0`, `> 150`, or error sentinel).
    pub temp_c: Option<f32>,
}

/// Probed thermal and WMI capabilities of the laptop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThermalCapabilities {
    pub supported: bool,
    pub table_kind: ThermalTableKind,
    pub supported_modes: Vec<ThermalMode>,
    pub supports_g_mode: bool,
    pub supports_full_speed: bool,
    pub supports_manual_fan_boost: bool,
    pub supports_tcc_offset: bool,
    pub tcc_max_temp_c: Option<u8>,
    pub tcc_max_offset_c: Option<u8>,
    pub supports_memory_oc: bool,
    pub fan_count: u8,
    pub sensor_count: u8,
}

impl Default for ThermalCapabilities {
    fn default() -> Self {
        Self {
            supported: false,
            table_kind: ThermalTableKind::Unknown,
            supported_modes: Vec::new(),
            supports_g_mode: false,
            supports_full_speed: false,
            supports_manual_fan_boost: false,
            supports_tcc_offset: false,
            tcc_max_temp_c: None,
            tcc_max_offset_c: None,
            supports_memory_oc: false,
            fan_count: 0,
            sensor_count: 0,
        }
    }
}

/// Raw thermal snapshot returned by [`crate::traits::ThermalController::read_telemetry`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThermalTelemetry {
    pub cpu_temp_c: Option<f32>,
    /// WMI GPU sensor (`0x06`). Often `None` on Dell G15; prefer NVAPI temperature when available.
    pub gpu_temp_c_wmi: Option<f32>,
    pub ambient_temp_c: Option<f32>,
    pub sensors: Vec<ThermalSensorInfo>,
    pub fans: Vec<FanInfo>,
    pub active_mode: ThermalMode,
    pub g_mode_active: bool,
    pub full_speed_active: bool,
    pub tcc_offset_c: Option<u8>,
}

/// RGB lighting controller family detected over USB HID (or absent on single-color EC keyboards).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RgbHardwareKind {
    /// Alienware AW-ELC STM32 MCU (`VID 0x187C`, `PID 0x0550`/`0x0551`, 34-byte Output Report).
    AlienFxV4,
    /// Darfon Per-Key RGB (`VID 0x0D62`, `Usage 0x00CC`, `PID 0xCCBC` etc., 64-byte Feature Report).
    DarfonV5,
    /// Legacy AlienFX V2/V3 (`VID 0x187C`, 9/12-byte Output Report).
    AlienFxLegacy,
    /// Base single-color EC backlight (`Fn+F5`, no USB HID RGB interface).
    SingleColorEc,
    /// No keyboard lighting hardware detected.
    #[default]
    None,
}

/// 24-bit sRGB color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    pub const OFF: Self = Self { r: 0, g: 0, b: 0 };
    pub const WHITE: Self = Self {
        r: 255,
        g: 255,
        b: 255,
    };
    pub const CYAN: Self = Self {
        r: 0,
        g: 229,
        b: 255,
    };
    pub const RED: Self = Self {
        r: 255,
        g: 42,
        b: 75,
    };
    pub const AMBER: Self = Self {
        r: 255,
        g: 176,
        b: 0,
    };
    pub const GREEN: Self = Self {
        r: 0,
        g: 230,
        b: 118,
    };

    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Parse `#RRGGBB` or `RRGGBB` hex color strings.
    pub fn from_hex(hex: &str) -> CoreResult<Self> {
        let stripped = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
        if stripped.len() != 6 || !stripped.is_ascii() {
            return Err(CoreError::InvalidInput(format!(
                "invalid hex RGB color '{hex}': expected #RRGGBB"
            )));
        }
        let r = u8::from_str_radix(&stripped[0..2], 16)
            .map_err(|_| CoreError::InvalidInput(format!("invalid red channel in '{hex}'")))?;
        let g = u8::from_str_radix(&stripped[2..4], 16)
            .map_err(|_| CoreError::InvalidInput(format!("invalid green channel in '{hex}'")))?;
        let b = u8::from_str_radix(&stripped[4..6], 16)
            .map_err(|_| CoreError::InvalidInput(format!("invalid blue channel in '{hex}'")))?;
        Ok(Self { r, g, b })
    }

    /// Format as uppercase `#RRGGBB`.
    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    /// Linearly interpolate between `self` (`t = 0.0`) and `other` (`t = 1.0`).
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let mix = |a: u8, b: u8| -> u8 {
            ((a as f32) + ((b as f32) - (a as f32)) * t)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        Self {
            r: mix(self.r, other.r),
            g: mix(self.g, other.g),
            b: mix(self.b, other.b),
        }
    }
}

/// 4-zone light ID mapping for Dell G-Series AlienFX V4 keyboards (and virtualized 4-zone Darfon).
///
/// Per `HARDWARE_SPEC.md` §2.1:
/// - Dell G15 (5510/5511/5515/5520/5525/5530/5535) uses `[8, 9, 10, 11]`.
/// - Dell G5 5500 / G7 7590 uses `[0, 1, 2, 3]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RgbZoneConfig {
    /// Physical zone light IDs for `[Left, Center-Left, Center-Right, Numpad]`.
    pub zone_ids: [u8; 4],
    /// Display labels for the 4 zones.
    pub labels: [String; 4],
    /// Whether the user manually customized the zone IDs via the Zone Probe tool.
    pub custom_remapped: bool,
}

impl RgbZoneConfig {
    /// Default zone IDs for Dell G15 / G16 (`[8, 9, 10, 11]`).
    pub fn g15_default() -> Self {
        Self {
            zone_ids: [8, 9, 10, 11],
            labels: [
                "Left".to_string(),
                "Center-Left".to_string(),
                "Center-Right".to_string(),
                "Numpad".to_string(),
            ],
            custom_remapped: false,
        }
    }

    /// Default zone IDs for Dell G5 5500 & G7 7590 (`[0, 1, 2, 3]`).
    pub fn legacy_g5_g7_default() -> Self {
        Self {
            zone_ids: [0, 1, 2, 3],
            labels: [
                "Left".to_string(),
                "Center-Left".to_string(),
                "Center-Right".to_string(),
                "Numpad".to_string(),
            ],
            custom_remapped: false,
        }
    }
}

impl Default for RgbZoneConfig {
    fn default() -> Self {
        Self::g15_default()
    }
}

/// Keyboard RGB effect definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum RgbEffect {
    Off,
    /// 1 color (applied to all zones), 4 colors (zones 1–4), or per-key palette.
    Static {
        zones: Vec<RgbColor>,
    },
    /// Smooth breathing fade (`speed`: `1..=10`).
    Breathing {
        color: RgbColor,
        speed: u8,
    },
    /// Sharp pulse (`speed`: `1..=10`).
    Pulse {
        color: RgbColor,
        speed: u8,
    },
    /// Morph between two or more colors (`speed`: `1..=10`).
    Morph {
        colors: Vec<RgbColor>,
        speed: u8,
    },
    /// Full-spectrum rainbow cycle (`speed`: `1..=10`).
    Spectrum {
        speed: u8,
    },
    /// Rolling multi-zone wave (`speed`: `1..=10`).
    Wave {
        colors: Vec<RgbColor>,
        speed: u8,
    },
    /// Live temperature-reactive color interpolation across CPU/GPU heat.
    TempReactive {
        low: RgbColor,
        mid: RgbColor,
        high: RgbColor,
    },
}

impl Default for RgbEffect {
    fn default() -> Self {
        Self::Static {
            zones: vec![RgbColor::CYAN; 4],
        }
    }
}

/// Full keyboard RGB configuration state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RgbState {
    pub enabled: bool,
    /// Brightness `0..=100` (non-inverted logical scale; V4 protocol inverts to `100 - brightness`).
    pub brightness: u8,
    pub effect: RgbEffect,
    #[serde(default)]
    pub zone_config: RgbZoneConfig,
}

impl Default for RgbState {
    fn default() -> Self {
        Self {
            enabled: true,
            brightness: 80,
            effect: RgbEffect::default(),
            zone_config: RgbZoneConfig::g15_default(),
        }
    }
}

/// Probed USB HID RGB device metadata and hardware quirks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RgbDeviceCapabilities {
    pub hardware_kind: RgbHardwareKind,
    pub protocol_name: String,
    pub vid: Option<u16>,
    pub pid: Option<u16>,
    /// `0` = none/single-color, `4` = 4-zone, `100+` = per-key.
    pub zone_count: u8,
    pub supports_per_key: bool,
    pub supports_hardware_effects: bool,
    pub supports_flash_save: bool,
    /// `true` for AlienFX V4 `PID 0x0551` (Dell G15 5530/5535), which does not reliably assert BUSY.
    pub skip_wait_for_busy: bool,
    pub default_zone_ids: [u8; 4],
}

impl Default for RgbDeviceCapabilities {
    fn default() -> Self {
        Self {
            hardware_kind: RgbHardwareKind::None,
            protocol_name: "None".to_string(),
            vid: None,
            pid: None,
            zone_count: 0,
            supports_per_key: false,
            supports_hardware_effects: false,
            supports_flash_save: false,
            skip_wait_for_busy: false,
            default_zone_ids: [8, 9, 10, 11],
        }
    }
}

/// Target NVIDIA GPU P-States 2.0 clock offsets (in MHz).
///
/// Voltage offsets are intentionally omitted — laptop GPU voltage modification is forbidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuOcConfig {
    /// Core clock offset in MHz (hard-clamped to `[-300, +200]`).
    pub core_offset_mhz: i32,
    /// Memory clock offset in MHz (hard-clamped to `[-500, +600]`).
    pub mem_offset_mhz: i32,
}

/// Alias matching `ARCHITECTURE.md` §5.1 naming (`GpuOcTarget`).
pub type GpuOcTarget = GpuOcConfig;

impl GpuOcConfig {
    pub const fn stock() -> Self {
        Self {
            core_offset_mhz: 0,
            mem_offset_mhz: 0,
        }
    }

    pub const fn is_stock(self) -> bool {
        self.core_offset_mhz == 0 && self.mem_offset_mhz == 0
    }

    /// Convert core MHz offset to NVAPI kHz units.
    pub const fn core_offset_khz(self) -> i32 {
        self.core_offset_mhz.saturating_mul(1000)
    }

    /// Convert memory MHz offset to NVAPI kHz units.
    pub const fn mem_offset_khz(self) -> i32 {
        self.mem_offset_mhz.saturating_mul(1000)
    }
}

/// Effective safe GPU clock offset bounds (intersection of app hard clamps and driver ranges).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuOcLimits {
    pub core_min_mhz: i32,
    pub core_max_mhz: i32,
    pub mem_min_mhz: i32,
    pub mem_max_mhz: i32,
    pub driver_core_min_mhz: Option<i32>,
    pub driver_core_max_mhz: Option<i32>,
    pub driver_mem_min_mhz: Option<i32>,
    pub driver_mem_max_mhz: Option<i32>,
    /// Always `true` — G-Command never touches laptop GPU voltage (`numBaseVoltages = 0`).
    pub voltage_locked: bool,
}

impl Default for GpuOcLimits {
    fn default() -> Self {
        Self {
            core_min_mhz: crate::safety::GPU_CORE_OFFSET_MIN_MHZ,
            core_max_mhz: crate::safety::GPU_CORE_OFFSET_MAX_MHZ,
            mem_min_mhz: crate::safety::GPU_MEM_OFFSET_MIN_MHZ,
            mem_max_mhz: crate::safety::GPU_MEM_OFFSET_MAX_MHZ,
            driver_core_min_mhz: None,
            driver_core_max_mhz: None,
            driver_mem_min_mhz: None,
            driver_mem_max_mhz: None,
            voltage_locked: true,
        }
    }
}

/// Probed NVIDIA GPU capabilities via `nvapi64.dll`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuCapabilities {
    pub gpu_name: Option<String>,
    pub nvapi_available: bool,
    pub supports_oc: bool,
    pub limits: GpuOcLimits,
}

/// Live NVIDIA GPU telemetry read via NVAPI (with Optimus D3cold battery guard awareness).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuMetrics {
    pub gpu_temp_c: Option<f32>,
    pub core_clock_mhz: Option<u32>,
    pub mem_clock_mhz: Option<u32>,
    pub core_utilization_percent: Option<u8>,
    pub mem_utilization_percent: Option<u8>,
    pub power_draw_watts: Option<f32>,
    pub core_offset_mhz: i32,
    pub mem_offset_mhz: i32,
    /// `true` when NVAPI polling is paused on DC battery so the dGPU stays in `D3cold` (`0W`).
    pub sleeping_d3cold: bool,
}

/// Dell BIOS `Overclocking Feature` availability status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BiosOcStatus {
    Enabled,
    LockedInBios,
    Unsupported,
    #[default]
    Unknown,
}

/// Dell AWCC `TccControl` (`0x1E`) CPU thermal throttle cap configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TccConfig {
    pub supported: bool,
    /// CPU TjMax in °C (typically `100`).
    pub max_tcc_c: u8,
    /// Maximum BIOS-permitted offset in °C (typically `15`, allowing `85..=100°C`).
    pub max_offset_c: u8,
    /// Active TCC Activation Offset (`0..=max_offset_c`). `0` = stock TjMax.
    pub current_offset_c: u8,
}

impl TccConfig {
    /// Effective CPU temperature cap (`max_tcc_c - current_offset_c`).
    pub const fn effective_limit_c(self) -> u8 {
        self.max_tcc_c.saturating_sub(self.current_offset_c)
    }
}

impl Default for TccConfig {
    fn default() -> Self {
        Self {
            supported: false,
            max_tcc_c: 100,
            max_offset_c: 15,
            current_offset_c: 0,
        }
    }
}

/// Dell AWCC `MemoryOCControl` (`0x17`) XMP status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryOcStatus {
    pub supported: bool,
    /// `0` = disabled/default JEDEC, `1` = XMP1, `2` = XMP2.
    pub current_xmp_profile: u8,
}

/// Combined BIOS OC, TCC Offset, and Memory OC status report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BiosOcReport {
    pub status: BiosOcStatus,
    pub tcc: TccConfig,
    pub memory_oc: MemoryOcStatus,
    /// Whether optional `root\\dcim\\sysman` (Dell Command | Monitor) WMI namespace was found.
    pub dcim_sysman_available: bool,
    /// Actionable Dell F2 BIOS unlock instructions when CPU OC / TCC is locked.
    pub unlock_instructions: Vec<String>,
}

impl Default for BiosOcReport {
    fn default() -> Self {
        Self {
            status: BiosOcStatus::Unknown,
            tcc: TccConfig::default(),
            memory_oc: MemoryOcStatus::default(),
            dcim_sysman_available: false,
            unlock_instructions: default_bios_unlock_instructions(),
        }
    }
}

/// Standard Dell F2 BIOS unlock instructions per `HARDWARE_SPEC.md` §3.2.
pub fn default_bios_unlock_instructions() -> Vec<String> {
    vec![
        "Restart your laptop and press F2 repeatedly at the Dell logo to enter BIOS Setup."
            .to_string(),
        "Navigate to Performance (or Advanced -> Performance Options on older G5/G15 BIOSes)."
            .to_string(),
        "Enable 'Overclocking Feature' (supported on HX CPUs with BIOS v1.2.1+)."
            .to_string(),
        "Optional: Configure 'TCC Activation Offset' (0-15°C; 10°C = 90°C cooler gaming cap)."
            .to_string(),
        "Keep 'Intel SpeedStep' and 'Intel Speed Shift Technology' Enabled for fast 1ms boost ramp in Valorant/CS2."
            .to_string(),
        "Press F10 to Save & Exit.".to_string(),
    ]
}

/// Windows Processor Performance Boost Mode (`PERFBOOSTMODE`, GUID `{be337238-0d82-4146-a960-4f3749d470c7}`).
///
/// Works universally across both legacy S3 and Modern Standby (`S0ix`) Dell G15/G16 laptops.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PowerBoostMode {
    /// `0` — Disabled (coolest / quietest on battery).
    Disabled,
    /// `1` — Enabled.
    Enabled,
    /// `2` — Aggressive (maximum single-core burst for Valorant / CS2).
    Aggressive,
    /// `3` — Efficient Enabled.
    EfficientEnabled,
    /// `4` — Efficient Aggressive (best thermal/FPS balance for everyday use).
    #[default]
    EfficientAggressive,
}

impl PowerBoostMode {
    /// Windows PowerCfg `GUID_PROCESSOR_SETTINGS_SUBGROUP`.
    pub const SUBGROUP_GUID: &'static str = "54533251-82be-4824-96c1-47b60b740d00";
    /// Windows PowerCfg `PERFBOOSTMODE` setting GUID.
    pub const SETTING_GUID: &'static str = "be337238-0d82-4146-a960-4f3749d470c7";

    pub const fn to_index(self) -> u32 {
        match self {
            Self::Disabled => 0,
            Self::Enabled => 1,
            Self::Aggressive => 2,
            Self::EfficientEnabled => 3,
            Self::EfficientAggressive => 4,
        }
    }

    pub const fn from_index(index: u32) -> Option<Self> {
        match index {
            0 => Some(Self::Disabled),
            1 => Some(Self::Enabled),
            2 => Some(Self::Aggressive),
            3 => Some(Self::EfficientEnabled),
            4 => Some(Self::EfficientAggressive),
            _ => None,
        }
    }
}

/// Standard Windows Power Scheme presets (`PowrProf.dll`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PowerPlanPreset {
    PowerSaver,
    #[default]
    Balanced,
    HighPerformance,
    UltimatePerformance,
}

impl PowerPlanPreset {
    pub const GUID_POWER_SAVER: &'static str = "a1841308-3541-4fab-bc81-f71556f20b4a";
    pub const GUID_BALANCED: &'static str = "381b4222-f694-41f0-9685-ff5bb260df2e";
    pub const GUID_HIGH_PERFORMANCE: &'static str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
    pub const GUID_ULTIMATE_PERFORMANCE: &'static str = "e9a42b02-d5df-448d-aa00-03f14749eb61";

    pub const fn guid_str(self) -> &'static str {
        match self {
            Self::PowerSaver => Self::GUID_POWER_SAVER,
            Self::Balanced => Self::GUID_BALANCED,
            Self::HighPerformance => Self::GUID_HIGH_PERFORMANCE,
            Self::UltimatePerformance => Self::GUID_ULTIMATE_PERFORMANCE,
        }
    }
}

/// Pending 15-second GPU overclock confirmation state surfaced to UI/CLI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcPendingState {
    pub pending: bool,
    pub target: GpuOcConfig,
    pub previous: GpuOcConfig,
    pub remaining_secs: u64,
    pub timeout_secs: u64,
}

/// Unified telemetry snapshot emitted at 1 Hz while UI is open (0.25 Hz in tray).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetrySnapshot {
    pub timestamp_ms: u64,
    pub cpu_temp_c: Option<f32>,
    /// Prefer NVAPI GPU temperature over Dell WMI sensor `0x06`.
    pub gpu_temp_c: Option<f32>,
    pub ambient_temp_c: Option<f32>,
    pub cpu_fan_rpm: Option<u32>,
    pub gpu_fan_rpm: Option<u32>,
    pub cpu_fan_percent: Option<u8>,
    pub gpu_fan_percent: Option<u8>,
    pub fans: Vec<FanInfo>,
    pub active_mode: ThermalMode,
    pub g_mode_active: bool,
    pub full_speed_active: bool,
    pub tcc_offset_c: Option<u8>,
    pub gpu_core_clock_mhz: Option<u32>,
    pub gpu_mem_clock_mhz: Option<u32>,
    pub gpu_utilization_percent: Option<u8>,
    pub gpu_power_watts: Option<f32>,
    pub gpu_core_offset_mhz: i32,
    pub gpu_mem_offset_mhz: i32,
    pub dgpu_sleeping: bool,
    pub on_ac_power: bool,
    pub active_profile_id: Option<String>,
    pub detected_game: Option<String>,
}

/// Automated or manually selectable performance, cooling, and RGB profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameProfile {
    pub id: String,
    pub name: String,
    pub description: String,
    pub builtin: bool,
    pub enabled: bool,
    /// Case-insensitive process executable names (e.g., `["VALORANT-Win64-Shipping.exe"]`).
    pub executables: Vec<String>,
    pub thermal_mode: ThermalMode,
    pub g_mode: bool,
    pub full_speed_fans: bool,
    /// Optional CPU TCC offset (`0..=15`°C) applied while this profile is active.
    pub tcc_offset_c: Option<u8>,
    pub power_plan: PowerPlanPreset,
    pub cpu_boost_mode: PowerBoostMode,
    pub gpu_oc: GpuOcConfig,
    /// Explicit opt-in gate: GPU OC offsets are only applied when `true`.
    pub apply_gpu_oc: bool,
    pub rgb_override: Option<RgbState>,
}

/// Individual Dell AWCC Windows service detection record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AwccServiceStatus {
    pub name: String,
    pub installed: bool,
    pub running: bool,
}

/// Read-only conflict report for Dell AWCC 5.x/6.x services & background agents.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AwccConflictReport {
    pub has_conflict: bool,
    pub running_services: Vec<String>,
    pub installed_services: Vec<AwccServiceStatus>,
    pub running_processes: Vec<String>,
    pub summary: String,
}

/// Complete probed hardware capability summary.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareCapabilities {
    pub is_mock: bool,
    pub device_model: String,
    pub bios_version: String,
    pub thermal: ThermalCapabilities,
    pub rgb: RgbDeviceCapabilities,
    pub gpu: GpuCapabilities,
    pub bios_oc: BiosOcReport,
    pub awcc_conflicts: AwccConflictReport,
}

/// Category of safety alert pushed to the UI (`SafetyBanner`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SafetyAlertKind {
    DirtyShutdownReset,
    ThermalThrottleGuard,
    OcRevertedTimeout,
    AwccConflict,
    BatteryOcReset,
}

/// Structured safety alert notification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafetyAlert {
    pub kind: SafetyAlertKind,
    pub message: String,
    pub timestamp_ms: u64,
}

/// Sanitized hardware & software diagnostics report exported by CLI/UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticReport {
    pub schema_version: u32,
    pub app_version: String,
    pub generated_at_ms: u64,
    pub os_info: String,
    pub capabilities: HardwareCapabilities,
    pub telemetry: TelemetrySnapshot,
    pub rgb_state: RgbState,
    pub active_power_plan: PowerPlanPreset,
    pub active_cpu_boost: PowerBoostMode,
    pub notes: Vec<String>,
    /// Always `true` when exported by G-Command (usernames, hostnames, and Service Tags stripped).
    pub sanitized: bool,
}

/// User-configurable application behavior and thermal safety thresholds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub start_with_windows: bool,
    pub minimize_to_tray_on_close: bool,
    /// Destroy WebView2 window on close-to-tray so 0 `msedgewebview2.exe` processes run during gaming.
    pub destroy_webview_on_tray: bool,
    /// Never enabled by default; requires explicit opt-in + prior stability confirmation.
    pub apply_oc_on_startup: bool,
    pub auto_switch_game_profiles: bool,
    /// Pause NVAPI polling on DC battery when no game is active to keep dGPU in `D3cold`.
    pub pause_nvapi_on_battery: bool,
    /// Register global `VK_F17` G-Key hotkey when AWCC is stopped.
    pub register_g_key_hotkey: bool,
    pub thermal_guard_gpu_c: u8,
    pub thermal_guard_cpu_c: u8,
    pub thermal_guard_duration_secs: u64,
    pub poll_interval_active_ms: u64,
    pub poll_interval_tray_ms: u64,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            start_with_windows: false,
            minimize_to_tray_on_close: true,
            destroy_webview_on_tray: true,
            apply_oc_on_startup: false,
            auto_switch_game_profiles: true,
            pause_nvapi_on_battery: true,
            register_g_key_hotkey: true,
            thermal_guard_gpu_c: crate::safety::THERMAL_GUARD_DEFAULT_GPU_C,
            thermal_guard_cpu_c: crate::safety::THERMAL_GUARD_DEFAULT_CPU_C,
            thermal_guard_duration_secs: crate::safety::THERMAL_GUARD_DEFAULT_DURATION_SECS,
            poll_interval_active_ms: 1000,
            poll_interval_tray_ms: 4000,
        }
    }
}

/// Top-level persisted JSON configuration (`%APPDATA%\G-Command\config.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    pub schema_version: u32,
    pub settings: AppSettings,
    pub rgb: RgbState,
    pub default_thermal_mode: ThermalMode,
    pub default_tcc_offset_c: u8,
    pub default_power_plan: PowerPlanPreset,
    pub default_cpu_boost: PowerBoostMode,
    pub saved_gpu_oc: GpuOcConfig,
    pub oc_stability_verified: bool,
    pub profiles: Vec<GameProfile>,
}

/// Runtime application status returned to UI/CLI on boot and status queries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStatus {
    pub version: String,
    pub is_mock: bool,
    pub elevated_admin: bool,
    /// Always `true` — 100% ring-3 user-mode with zero custom kernel drivers or process injection.
    pub vanguard_safe: bool,
    pub dirty_shutdown_recovered: bool,
    pub active_profile_id: Option<String>,
    pub detected_game: Option<String>,
    pub pending_oc: Option<OcPendingState>,
    pub active_alerts: Vec<SafetyAlert>,
    pub capabilities: HardwareCapabilities,
}

/// Helper returning current UNIX epoch timestamp in milliseconds.
pub fn current_timestamp_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
