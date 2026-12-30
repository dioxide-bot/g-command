//! Pure-Rust Dell AWCC ACPI-WMI protocol encoders, decoders, thermal table
//! detection, and G-Mode state machine transition planner.
//!
//! Verified against `docs/HARDWARE_SPEC.md` §1 (`root\WMI:AWCCWmiMethodFunction`).
//! Compiled and unit-tested identically on Linux and Windows.

use gcommand_core::error::{CoreError, CoreResult};
use gcommand_core::safety::{
    clamp_fan_boost, clamp_tcc_offset, sanitize_wmi_temp_c, WMI_ARGR_ERROR_MINUS_ONE,
    WMI_ARGR_ERROR_MINUS_TWO,
};
use gcommand_core::types::{FanRole, ThermalMode, ThermalTableKind};

// --- Known Dell AWCC Resource IDs (HARDWARE_SPEC.md §1.4) ---

/// CPU internal thermistor sensor ID (`0x01`).
pub const SENSOR_ID_CPU: u8 = 0x01;
/// Front / motherboard thermistor sensor ID (`0x03`).
pub const SENSOR_ID_CHASSIS: u8 = 0x03;
/// GPU internal thermistor sensor ID (`0x06`, often returns `0` or bogus values on Dell G15).
pub const SENSOR_ID_GPU: u8 = 0x06;

/// Lowest valid Dell AWCC fan ID (`0x31`).
pub const FAN_ID_MIN: u8 = 0x31;
/// Highest valid Dell AWCC fan ID (`0x63`).
pub const FAN_ID_MAX: u8 = 0x63;

/// Primary CPU fan ID on Dell G15/G16 (`0x32`).
pub const FAN_ID_CPU_1: u8 = 0x32;
/// Primary GPU fan ID on Dell G15/G16 (`0x33`).
pub const FAN_ID_GPU_1: u8 = 0x33;
/// Secondary CPU fan ID on quad-fan models (`0x3B`).
pub const FAN_ID_CPU_2: u8 = 0x3B;
/// Secondary GPU fan ID on quad-fan models (`0x3C`).
pub const FAN_ID_GPU_2: u8 = 0x3C;

/// Bit 8 (`0x100`) set on raw sensor resource IDs returned by `Thermal_Information(0x03)`.
pub const RESOURCE_SENSOR_FLAG_BIT: u32 = 0x0100;

/// Verified `AWCCWmiMethodFunction` WMI methods supported by G-Command.
///
/// Dangerous OEM/firmware GPIO methods (`FWUpdateGPIOtoggle`, `ReadGPIOpPinStatus`,
/// undocumented BIOS OC write methods) are intentionally omitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum AwccMethod {
    /// `WmiMethodId = 19` (`0x13`) — Maps fan IDs to associated temperature sensor IDs.
    GetFanSensors = 0x13,
    /// `WmiMethodId = 20` (`0x14`) — System description, resource enumeration, telemetry, profile query.
    ThermalInformation = 0x14,
    /// `WmiMethodId = 21` (`0x15`) — Activate thermal profile (`0x01`) or set manual fan boost (`0x02`).
    ThermalControl = 0x15,
    /// `WmiMethodId = 23` (`0x17`) — Memory XMP profile read (`0x02`) / set (`0x03`).
    MemoryOcControl = 0x17,
    /// `WmiMethodId = 30` (`0x1E`) — CPU TCC Activation Offset (`maxTCC`, `maxOffset`, get/set offset).
    TccControl = 0x1E,
    /// `WmiMethodId = 37` (`0x25`) — G-Mode / Game Shift toggle (`0x01`) and status read (`0x02`).
    GameShiftStatus = 0x25,
}

impl AwccMethod {
    /// Exact WMI method name on `root\WMI:AWCCWmiMethodFunction`.
    pub const fn wmi_name(self) -> &'static str {
        match self {
            Self::GetFanSensors => "GetFanSensors",
            Self::ThermalInformation => "Thermal_Information",
            Self::ThermalControl => "Thermal_Control",
            Self::MemoryOcControl => "MemoryOCControl",
            Self::TccControl => "TccControl",
            Self::GameShiftStatus => "GameShiftStatus",
        }
    }

    /// Numeric `WmiMethodId` from the Dell ACPI-WMI MOF definition.
    pub const fn method_id(self) -> u8 {
        self as u8
    }
}

/// Concrete `AWCCWmiMethodFunction` invocation `(method, arg2)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WmiCommand {
    pub method: AwccMethod,
    pub arg2: u32,
}

impl WmiCommand {
    pub const fn new(method: AwccMethod, arg2: u32) -> Self {
        Self { method, arg2 }
    }

    /// Operation byte (`Byte 0` of `arg2`).
    pub const fn op(self) -> u8 {
        (self.arg2 & 0xFF) as u8
    }

    /// Returns `true` when this command mutates EC/BIOS state and should honor write cooldown.
    pub const fn is_write(self) -> bool {
        match self.method {
            AwccMethod::ThermalControl => true,
            AwccMethod::GameShiftStatus => self.op() == 0x01,
            AwccMethod::TccControl => self.op() == 0x04,
            AwccMethod::MemoryOcControl => self.op() == 0x03,
            AwccMethod::GetFanSensors | AwccMethod::ThermalInformation => false,
        }
    }
}

/// Pack up to 4 bytes into the little-endian 32-bit `arg2` parameter.
///
/// Layout: `Byte 0 = op`, `Byte 1 = arg1`, `Byte 2 = arg2`, `Byte 3 = arg3`.
pub const fn pack_arg2(op: u8, arg1: u8, arg2: u8, arg3: u8) -> u32 {
    ((arg3 as u32) << 24) | ((arg2 as u32) << 16) | ((arg1 as u32) << 8) | (op as u32)
}

/// Unpack a 32-bit `arg2` command word into `(op, arg1, arg2, arg3)`.
pub const fn unpack_arg2(word: u32) -> (u8, u8, u8, u8) {
    (
        (word & 0xFF) as u8,
        ((word >> 8) & 0xFF) as u8,
        ((word >> 16) & 0xFF) as u8,
        ((word >> 24) & 0xFF) as u8,
    )
}

// --- Command Builders: Thermal_Information (0x14) ---

/// `Thermal_Information(0x00000002)`: query system resource counts bitfield.
pub const fn cmd_system_description() -> WmiCommand {
    WmiCommand::new(AwccMethod::ThermalInformation, pack_arg2(0x02, 0, 0, 0))
}

/// `Thermal_Information((index << 8) | 0x03)`: query resource ID at `index`.
pub const fn cmd_resource_id(index: u8) -> WmiCommand {
    WmiCommand::new(AwccMethod::ThermalInformation, pack_arg2(0x03, index, 0, 0))
}

/// `Thermal_Information((sensor_id << 8) | 0x04)`: query sensor temperature in °C.
pub const fn cmd_sensor_temperature(sensor_id: u8) -> WmiCommand {
    WmiCommand::new(
        AwccMethod::ThermalInformation,
        pack_arg2(0x04, sensor_id, 0, 0),
    )
}

/// `Thermal_Information((fan_id << 8) | 0x05)`: query current fan speed in RPM.
pub const fn cmd_fan_rpm(fan_id: u8) -> WmiCommand {
    WmiCommand::new(
        AwccMethod::ThermalInformation,
        pack_arg2(0x05, fan_id, 0, 0),
    )
}

/// `Thermal_Information((fan_id << 8) | 0x06)`: query fan speed percentage (`0..=100`).
pub const fn cmd_fan_percent(fan_id: u8) -> WmiCommand {
    WmiCommand::new(
        AwccMethod::ThermalInformation,
        pack_arg2(0x06, fan_id, 0, 0),
    )
}

/// `Thermal_Information((fan_id << 8) | 0x08)`: query fan minimum RPM.
pub const fn cmd_fan_min_rpm(fan_id: u8) -> WmiCommand {
    WmiCommand::new(
        AwccMethod::ThermalInformation,
        pack_arg2(0x08, fan_id, 0, 0),
    )
}

/// `Thermal_Information((fan_id << 8) | 0x09)`: query fan maximum RPM.
pub const fn cmd_fan_max_rpm(fan_id: u8) -> WmiCommand {
    WmiCommand::new(
        AwccMethod::ThermalInformation,
        pack_arg2(0x09, fan_id, 0, 0),
    )
}

/// `Thermal_Information(0x0000000A)`: query default Balanced thermal profile ID (`0xA0` or `0x97`).
pub const fn cmd_default_thermal_profile() -> WmiCommand {
    WmiCommand::new(AwccMethod::ThermalInformation, pack_arg2(0x0A, 0, 0, 0))
}

/// `Thermal_Information(0x0000000B)`: query current active thermal profile ID.
pub const fn cmd_current_thermal_profile() -> WmiCommand {
    WmiCommand::new(AwccMethod::ThermalInformation, pack_arg2(0x0B, 0, 0, 0))
}

/// `Thermal_Information((fan_id << 8) | 0x0C)`: query current fan boost value.
pub const fn cmd_fan_boost(fan_id: u8) -> WmiCommand {
    WmiCommand::new(
        AwccMethod::ThermalInformation,
        pack_arg2(0x0C, fan_id, 0, 0),
    )
}

// --- Command Builders: GetFanSensors (0x13) ---

/// `GetFanSensors((fan_id << 8) | 0x01)`: query number of temperature sensors associated with `fan_id`.
pub const fn cmd_fan_sensor_count(fan_id: u8) -> WmiCommand {
    WmiCommand::new(AwccMethod::GetFanSensors, pack_arg2(0x01, fan_id, 0, 0))
}

/// `GetFanSensors((sensor_idx << 16) | (fan_id << 8) | 0x02)`: query associated sensor ID.
pub const fn cmd_fan_sensor_id(fan_id: u8, sensor_idx: u8) -> WmiCommand {
    WmiCommand::new(
        AwccMethod::GetFanSensors,
        pack_arg2(0x02, fan_id, sensor_idx, 0),
    )
}

// --- Command Builders: Thermal_Control (0x15) ---

/// `Thermal_Control((profile_id << 8) | 0x01)`: activate thermal profile (`0x00`, `0x96..=0x99`, `0xA0..=0xA5`, `0xAB`).
pub const fn cmd_set_thermal_profile(profile_id: u8) -> WmiCommand {
    WmiCommand::new(
        AwccMethod::ThermalControl,
        pack_arg2(0x01, profile_id, 0, 0),
    )
}

/// `Thermal_Control((boost << 16) | (fan_id << 8) | 0x02)`: set manual fan boost (`0..=100`).
pub const fn cmd_set_fan_boost(fan_id: u8, boost: u8) -> WmiCommand {
    WmiCommand::new(
        AwccMethod::ThermalControl,
        pack_arg2(0x02, fan_id, clamp_fan_boost(boost), 0),
    )
}

// --- Command Builders: GameShiftStatus (0x25) ---

/// `GameShiftStatus((desired << 8) | 0x01)`: toggle/set Game Shift power state.
///
/// **CRITICAL:** Callers MUST read `cmd_get_game_shift_status()` (`0x02`) first and only emit
/// this command when `current_status != desired`, because some Dell BIOSes treat `0x01` as a toggle.
pub const fn cmd_set_game_shift(enabled: bool) -> WmiCommand {
    WmiCommand::new(
        AwccMethod::GameShiftStatus,
        pack_arg2(0x01, enabled as u8, 0, 0),
    )
}

/// `GameShiftStatus(0x00000002)`: read current Game Shift status (`0` = Off, non-zero = On).
pub const fn cmd_get_game_shift_status() -> WmiCommand {
    WmiCommand::new(AwccMethod::GameShiftStatus, pack_arg2(0x02, 0, 0, 0))
}

// --- Command Builders: TccControl (0x1E) ---

/// `TccControl(0x00000001)`: query CPU TjMax (`maxTCC`, typically `100`°C).
pub const fn cmd_tcc_max_temp() -> WmiCommand {
    WmiCommand::new(AwccMethod::TccControl, pack_arg2(0x01, 0, 0, 0))
}

/// `TccControl(0x00000002)`: query maximum BIOS-allowed TCC offset (`maxOffset`, typically `15`°C).
pub const fn cmd_tcc_max_offset() -> WmiCommand {
    WmiCommand::new(AwccMethod::TccControl, pack_arg2(0x02, 0, 0, 0))
}

/// `TccControl(0x00000003)`: query active TCC Activation Offset in °C.
pub const fn cmd_tcc_current_offset() -> WmiCommand {
    WmiCommand::new(AwccMethod::TccControl, pack_arg2(0x03, 0, 0, 0))
}

/// `TccControl((clamped_offset << 8) | 0x04)`: set TCC Activation Offset (`0..=15`°C).
pub fn cmd_tcc_set_offset(offset_c: u8, bios_max_offset_c: Option<u8>) -> WmiCommand {
    let clamped = clamp_tcc_offset(offset_c, bios_max_offset_c);
    WmiCommand::new(AwccMethod::TccControl, pack_arg2(0x04, clamped, 0, 0))
}

// --- Command Builders: MemoryOCControl (0x17) ---

/// `MemoryOCControl(0x00000002)`: query current memory XMP profile index (`0`, `1`, `2`).
pub const fn cmd_memory_oc_get_xmp() -> WmiCommand {
    WmiCommand::new(AwccMethod::MemoryOcControl, pack_arg2(0x02, 0, 0, 0))
}

/// `MemoryOCControl((profile << 8) | 0x03)`: set memory XMP profile index.
pub const fn cmd_memory_oc_set_xmp(profile: u8) -> WmiCommand {
    WmiCommand::new(AwccMethod::MemoryOcControl, pack_arg2(0x03, profile, 0, 0))
}

// --- Return Value (`argr`) Sentinel Checking & Decoding ---

/// Returns `true` if `argr` is one of the Dell ACPI-WMI firmware error sentinels
/// (`0xFFFFFFFF` / `-1` or `0xFFFFFFFE` / `-2`).
pub const fn is_error_sentinel(argr: u32) -> bool {
    argr == WMI_ARGR_ERROR_MINUS_ONE || argr == WMI_ARGR_ERROR_MINUS_TWO
}

/// Validate that a WMI `argr` return value is not an error sentinel.
pub fn check_argr(argr: u32, context: &str) -> CoreResult<u32> {
    if is_error_sentinel(argr) {
        Err(CoreError::WmiError(format!(
            "{context} failed with firmware sentinel 0x{argr:08X}"
        )))
    } else {
        Ok(argr)
    }
}

/// Validate the `argr` acknowledgement for a write command.
///
/// - `Thermal_Control` (`0x15`) and `MemoryOCControl` (`0x17`, op `0x03`) expect `0` on success.
/// - `GameShiftStatus` (`0x25`, op `0x01`) and `TccControl` (`0x1E`, op `0x04`) return `0` or
///   the updated state on various Dell BIOS revisions, so any non-sentinel value is accepted.
pub fn check_command_ack(cmd: WmiCommand, argr: u32) -> CoreResult<()> {
    let context = format!("{}(0x{:08X})", cmd.method.wmi_name(), cmd.arg2);
    let val = check_argr(argr, &context)?;
    match cmd.method {
        AwccMethod::ThermalControl => {
            if val != 0 {
                return Err(CoreError::WmiError(format!(
                    "{context} returned unexpected non-zero status 0x{val:08X}"
                )));
            }
            Ok(())
        }
        AwccMethod::MemoryOcControl if cmd.op() == 0x03 => {
            if val != 0 {
                return Err(CoreError::WmiError(format!(
                    "{context} returned unexpected non-zero status 0x{val:08X}"
                )));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Decoded `Thermal_Information(0x02)` System Description bitfield.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemDescription {
    pub fan_count: u8,
    pub sensor_count: u8,
    pub unknown_count: u8,
    pub profile_count: u8,
}

impl SystemDescription {
    /// Parse the 32-bit `argr` bitfield returned by `Thermal_Information(0x02)`.
    pub fn parse(argr: u32) -> CoreResult<Self> {
        let raw = check_argr(argr, "Thermal_Information(0x02)")?;
        let (fan_count, sensor_count, unknown_count, profile_count) = unpack_arg2(raw);
        Ok(Self {
            fan_count,
            sensor_count,
            unknown_count,
            profile_count,
        })
    }

    /// Total resource slots across `[Fans][Sensors][Unknown][Profiles]`.
    pub const fn total_resources(self) -> usize {
        (self.fan_count as usize)
            + (self.sensor_count as usize)
            + (self.unknown_count as usize)
            + (self.profile_count as usize)
    }
}

/// Decode a raw resource ID returned by `Thermal_Information((index << 8) | 0x03)`.
///
/// Returns `None` on firmware error sentinel (`0xFFFFFFFF` / `0xFFFFFFFE`); otherwise
/// extracts the low byte (`argr & 0xFF`), stripping the `0x100` sensor flag bit.
pub const fn decode_resource_id(argr: u32) -> Option<u8> {
    if is_error_sentinel(argr) {
        None
    } else {
        Some((argr & 0xFF) as u8)
    }
}

/// Returns `true` if a raw `Thermal_Information(0x03)` resource value has bit 8 (`0x100`) set.
pub const fn is_sensor_resource_raw(argr: u32) -> bool {
    !is_error_sentinel(argr) && (argr & RESOURCE_SENSOR_FLAG_BIT) != 0
}

/// Sanitize a raw temperature reading from `Thermal_Information((sensor_id << 8) | 0x04)`.
///
/// Rejects `0` (bogus GPU sensor `0x06` / Optimus D3cold), `> 150°C` (bogus 5000°C readings),
/// and firmware error sentinels (`0xFFFFFFFF` / `0xFFFFFFFE`).
pub fn parse_sensor_temp_c(argr: u32) -> Option<f32> {
    sanitize_wmi_temp_c(argr)
}

/// Compute fan speed percentage (`0..=100`), preferring WMI op `0x06` when implemented
/// and falling back to `(rpm * 100) / max_rpm` when op `0x06` returns a sentinel or `> 100`.
pub const fn compute_fan_percent(reported_pct_argr: Option<u32>, rpm: u32, max_rpm: u32) -> u8 {
    if let Some(raw) = reported_pct_argr {
        if !is_error_sentinel(raw) && raw <= 100 {
            return raw as u8;
        }
    }
    if max_rpm == 0 {
        return 0;
    }
    let scaled = (rpm as u64).saturating_mul(100) / (max_rpm as u64);
    if scaled > 100 {
        100
    } else {
        scaled as u8
    }
}

/// Parse a `GameShiftStatus(0x02)` return value into a boolean (`0` = false, positive = true).
pub fn parse_game_shift_status(argr: u32) -> CoreResult<bool> {
    let val = check_argr(argr, "GameShiftStatus(0x02)")?;
    Ok(val != 0)
}

/// Parse a `Thermal_Information(0x0C)` fan boost reading into logical `0..=100%`.
pub const fn parse_fan_boost_percent(argr: u32) -> Option<u8> {
    if is_error_sentinel(argr) {
        None
    } else if argr > 100 {
        Some(100)
    } else {
        Some(argr as u8)
    }
}

/// Human-readable sensor label for known Dell AWCC temperature sensor IDs.
pub fn sensor_display_name(sensor_id: u8) -> String {
    match sensor_id {
        SENSOR_ID_CPU => "CPU".to_string(),
        SENSOR_ID_CHASSIS => "Chassis / Motherboard".to_string(),
        SENSOR_ID_GPU => "GPU".to_string(),
        other => format!("Sensor 0x{other:02X}"),
    }
}

/// Infer a fan's cooling role from its associated `GetFanSensors` sensor IDs, with a
/// fallback to well-known Dell G-Series fan IDs (`0x32`/`0x3B` CPU, `0x33`/`0x3C` GPU).
pub fn infer_fan_role(fan_id: u8, associated_sensors: &[u8]) -> FanRole {
    if associated_sensors.contains(&SENSOR_ID_CPU) {
        FanRole::Cpu
    } else if associated_sensors.contains(&SENSOR_ID_GPU) {
        FanRole::Gpu
    } else if associated_sensors.contains(&SENSOR_ID_CHASSIS) {
        FanRole::Chassis
    } else {
        match fan_id {
            FAN_ID_CPU_1 | FAN_ID_CPU_2 => FanRole::Cpu,
            FAN_ID_GPU_1 | FAN_ID_GPU_2 => FanRole::Gpu,
            _ => FanRole::Unknown,
        }
    }
}

/// Generate a human-readable fan display label given its ID, role, and 0-based index among
/// fans sharing the same role.
pub fn fan_display_name(fan_id: u8, role: FanRole, role_ordinal: usize) -> String {
    let base = match role {
        FanRole::Cpu => "CPU Fan",
        FanRole::Gpu => "GPU Fan",
        FanRole::Chassis => "Chassis Fan",
        FanRole::Unknown => return format!("Fan 0x{fan_id:02X}"),
    };
    if role_ordinal == 0 {
        base.to_string()
    } else {
        format!("{base} {}", role_ordinal + 1)
    }
}

// --- Thermal Table Detection (USTT vs Legacy) ---

/// Detect whether the BIOS uses the USTT (`0xA0..=0xA5`) or Legacy (`0x96..=0x99`) thermal table.
///
/// Checks enumerated profile IDs from `Thermal_Information(0x03)` first, then falls back to
/// `Thermal_Information(0x0A)` (default Balanced ID) and `Thermal_Information(0x0B)` (active ID).
pub fn detect_thermal_table(
    raw_profile_ids: &[u8],
    default_profile_argr: Option<u32>,
    current_profile_argr: Option<u32>,
) -> ThermalTableKind {
    for &code in raw_profile_ids {
        if let Some((_, Some(table))) = ThermalMode::from_wmi_code(code) {
            return table;
        }
    }

    for candidate in [default_profile_argr, current_profile_argr]
        .into_iter()
        .flatten()
    {
        if let Some(code) = decode_resource_id(candidate) {
            if let Some((_, Some(table))) = ThermalMode::from_wmi_code(code) {
                return table;
            }
        }
    }

    ThermalTableKind::Unknown
}

/// Check whether the BIOS explicitly enumerated a native Full Speed profile (`0xA4` USTT or `0x99` Legacy).
pub fn has_native_full_speed_profile(raw_profile_ids: &[u8], table: ThermalTableKind) -> bool {
    match ThermalMode::FullSpeed.to_wmi_code(table) {
        Some(code) => raw_profile_ids.contains(&code),
        None => false,
    }
}

/// Extract the deduplicated list of supported [`ThermalMode`]s from BIOS enumeration.
pub fn extract_supported_modes(
    raw_profile_ids: &[u8],
    table: ThermalTableKind,
    supports_g_mode: bool,
) -> Vec<ThermalMode> {
    let mut modes: Vec<ThermalMode> = Vec::new();
    let mut push_unique = |mode: ThermalMode| {
        if !modes.contains(&mode) {
            modes.push(mode);
        }
    };

    for &code in raw_profile_ids {
        if let Some((mode, _)) = ThermalMode::from_wmi_code(code) {
            push_unique(mode);
        }
    }

    if table != ThermalTableKind::Unknown {
        push_unique(ThermalMode::Balanced);
    }

    if supports_g_mode {
        push_unique(ThermalMode::GMode);
    }

    // Custom (0x00) is always supported on AWCC WMI systems.
    push_unique(ThermalMode::Custom);

    modes
}

// --- Pure-Rust G-Mode State Machine & Transition Planner ---

/// Live snapshot of Dell EC thermal profile and Game Shift state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GModeState {
    /// Raw profile code returned by `Thermal_Information(0x0B)`.
    pub active_profile_code: u8,
    /// Boolean status returned by `GameShiftStatus(0x02)` (`false` if method unsupported).
    pub game_shift_status: bool,
}

impl GModeState {
    /// Per `HARDWARE_SPEC.md` §1.5: treat G-Mode as active if EITHER the active profile is
    /// `0xAB` OR `GameShiftStatus(0x02)` is non-zero (handles Dell G15 5515/5525 lag quirk).
    pub const fn is_g_mode_active(self) -> bool {
        self.active_profile_code == ThermalMode::WMI_GMODE || self.game_shift_status
    }

    /// Resolve the logical [`ThermalMode`] from this EC state.
    pub const fn active_mode(self) -> ThermalMode {
        if self.is_g_mode_active() {
            return ThermalMode::GMode;
        }
        match ThermalMode::from_wmi_code(self.active_profile_code) {
            Some((mode, _)) => mode,
            None => ThermalMode::Balanced,
        }
    }
}

/// Plan the exact command sequence to **enable G-Mode** (`HARDWARE_SPEC.md` §1.5.1).
///
/// Caller MUST have populated `current.game_shift_status` by calling `GameShiftStatus(0x02)`
/// first. Only emits `GameShiftStatus(0x0101)` when `current.game_shift_status == false`,
/// avoiding the Dell toggle-on-write quirk that would accidentally turn G-Mode OFF.
pub fn plan_enable_g_mode(current: GModeState) -> Vec<WmiCommand> {
    let mut cmds = Vec::with_capacity(2);
    cmds.push(cmd_set_thermal_profile(ThermalMode::WMI_GMODE));
    if !current.game_shift_status {
        cmds.push(cmd_set_game_shift(true));
    }
    cmds
}

/// Plan the exact command sequence to **exit G-Mode** into `target_mode` (`HARDWARE_SPEC.md` §1.5.2).
///
/// Guarantees fans never get stuck at 100%:
/// 1. If `current.game_shift_status` is `true`, clears Game Shift via `GameShiftStatus(0x00000001)`.
/// 2. ALWAYS explicitly applies the table's Balanced profile (`0xA001` USTT or `0x9701` Legacy).
/// 3. If `target_mode != ThermalMode::Balanced`, explicitly applies `target_mode`.
/// 4. If `target_mode == ThermalMode::Custom`, resets all fan boosts to `0`.
pub fn plan_disable_g_mode(
    current: GModeState,
    target_mode: ThermalMode,
    table: ThermalTableKind,
    fan_ids: &[u8],
) -> CoreResult<Vec<WmiCommand>> {
    if target_mode == ThermalMode::GMode {
        return Err(CoreError::InvalidInput(
            "cannot exit G-Mode into G-Mode; use plan_enable_g_mode instead".to_string(),
        ));
    }

    let balanced_code = ThermalMode::Balanced.to_wmi_code(table).ok_or_else(|| {
        CoreError::UnsupportedFeature(
            "cannot exit G-Mode: BIOS thermal table (USTT vs Legacy) is unknown".to_string(),
        )
    })?;
    let target_code = target_mode.to_wmi_code(table).ok_or_else(|| {
        CoreError::UnsupportedFeature(format!(
            "thermal mode '{}' is not supported by {table:?} BIOS table",
            target_mode.display_name()
        ))
    })?;

    let mut cmds = Vec::with_capacity(3 + fan_ids.len());

    // Step 1: Clear Game Shift ONLY if currently set (respects read-before-toggle rule).
    if current.game_shift_status {
        cmds.push(cmd_set_game_shift(false));
    }

    // Step 2: Always explicitly apply Balanced (0xA001 or 0x9701) so EC releases 100% fan lock.
    cmds.push(cmd_set_thermal_profile(balanced_code));

    // Step 3: If caller requested another target profile, switch to it after Balanced.
    if target_code != balanced_code {
        cmds.push(cmd_set_thermal_profile(target_code));
    }

    // Step 4: When entering Custom, zero out fan boosts before applying a custom curve.
    if target_mode == ThermalMode::Custom {
        for &fan_id in fan_ids {
            cmds.push(cmd_set_fan_boost(fan_id, 0));
        }
    }

    Ok(cmds)
}

/// Plan the exact command sequence to switch to any [`ThermalMode`].
pub fn plan_set_thermal_mode(
    current: GModeState,
    target_mode: ThermalMode,
    table: ThermalTableKind,
    fan_ids: &[u8],
) -> CoreResult<Vec<WmiCommand>> {
    if target_mode == ThermalMode::GMode {
        return Ok(plan_enable_g_mode(current));
    }

    if current.is_g_mode_active() {
        return plan_disable_g_mode(current, target_mode, table, fan_ids);
    }

    let target_code = target_mode.to_wmi_code(table).ok_or_else(|| {
        CoreError::UnsupportedFeature(format!(
            "thermal mode '{}' is not supported by {table:?} BIOS table",
            target_mode.display_name()
        ))
    })?;

    let mut cmds = Vec::with_capacity(1 + fan_ids.len());

    // If leaving Custom mode into an EC-managed profile, reset manual boosts cleanly first.
    if current.active_profile_code == ThermalMode::WMI_CUSTOM && target_mode != ThermalMode::Custom
    {
        for &fan_id in fan_ids {
            cmds.push(cmd_set_fan_boost(fan_id, 0));
        }
    }

    cmds.push(cmd_set_thermal_profile(target_code));

    if target_mode == ThermalMode::Custom {
        for &fan_id in fan_ids {
            cmds.push(cmd_set_fan_boost(fan_id, 0));
        }
    }

    Ok(cmds)
}

/// Plan the exact command sequence to enable or disable Full Speed fans without G-Mode
/// (`HARDWARE_SPEC.md` §1.5.3).
///
/// Uses native `0xA4` (USTT) / `0x99` (Legacy) when enumerated by the BIOS, and falls back
/// to `Custom (0x00)` + `100%` boost on all discovered fans otherwise.
pub fn plan_set_full_speed(
    current: GModeState,
    enabled: bool,
    table: ThermalTableKind,
    has_native_full_speed: bool,
    fan_ids: &[u8],
) -> CoreResult<Vec<WmiCommand>> {
    if !enabled {
        return plan_set_thermal_mode(current, ThermalMode::Balanced, table, fan_ids);
    }

    if has_native_full_speed {
        return plan_set_thermal_mode(current, ThermalMode::FullSpeed, table, fan_ids);
    }

    // Fallback: exit G-Mode if active, enter Custom (0x00), and apply 100% boost to every fan.
    let mut cmds = if current.is_g_mode_active() {
        plan_disable_g_mode(current, ThermalMode::Custom, table, &[])?
    } else if current.active_profile_code != ThermalMode::WMI_CUSTOM {
        vec![cmd_set_thermal_profile(ThermalMode::WMI_CUSTOM)]
    } else {
        Vec::new()
    };

    for &fan_id in fan_ids {
        cmds.push(cmd_set_fan_boost(fan_id, 100));
    }

    Ok(cmds)
}

/// Plan the exact command sequence to set manual fan boost (`0..=100%`) on `fan_id`.
///
/// Automatically ensures `Custom (0x00)` is active (and safely exits G-Mode first if active)
/// so the BIOS EC does not overwrite the manual boost value.
pub fn plan_set_fan_boost(
    current: GModeState,
    fan_id: u8,
    boost_percent: u8,
    table: ThermalTableKind,
) -> CoreResult<Vec<WmiCommand>> {
    let clamped = clamp_fan_boost(boost_percent);
    let mut cmds = if current.is_g_mode_active() {
        plan_disable_g_mode(current, ThermalMode::Custom, table, &[])?
    } else if current.active_profile_code != ThermalMode::WMI_CUSTOM {
        vec![cmd_set_thermal_profile(ThermalMode::WMI_CUSTOM)]
    } else {
        Vec::new()
    };

    cmds.push(cmd_set_fan_boost(fan_id, clamped));
    Ok(cmds)
}
