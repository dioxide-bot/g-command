//! High-level Dell AWCC ACPI-WMI thermal controller (`WmiThermalController`).
//!
//! Implements [`gcommand_core::traits::ThermalController`] over a pluggable [`WmiTransport`]
//! (backed by the dedicated COM MTA worker thread on Windows, or mockable on Linux for full
//! end-to-end protocol & state-machine unit testing).

use std::sync::{Arc, RwLock};

use gcommand_core::error::{CoreError, CoreResult};
use gcommand_core::safety::clamp_tcc_offset;
use gcommand_core::traits::ThermalController;
use gcommand_core::types::{
    default_bios_unlock_instructions, AwccConflictReport, BiosOcReport, BiosOcStatus, FanInfo,
    FanRole, MemoryOcStatus, TccConfig, ThermalCapabilities, ThermalMode, ThermalSensorInfo,
    ThermalTableKind, ThermalTelemetry,
};

use crate::conflict;
use crate::protocol::{
    check_argr, check_command_ack, cmd_current_thermal_profile, cmd_default_thermal_profile,
    cmd_fan_boost, cmd_fan_max_rpm, cmd_fan_min_rpm, cmd_fan_percent, cmd_fan_rpm,
    cmd_fan_sensor_count, cmd_fan_sensor_id, cmd_get_game_shift_status, cmd_memory_oc_get_xmp,
    cmd_memory_oc_set_xmp, cmd_resource_id, cmd_sensor_temperature, cmd_system_description,
    cmd_tcc_current_offset, cmd_tcc_max_offset, cmd_tcc_max_temp, cmd_tcc_set_offset,
    compute_fan_percent, decode_resource_id, detect_thermal_table, extract_supported_modes,
    fan_display_name, has_native_full_speed_profile, infer_fan_role, is_error_sentinel,
    parse_fan_boost_percent, parse_game_shift_status, parse_sensor_temp_c, plan_disable_g_mode,
    plan_enable_g_mode, plan_set_fan_boost, plan_set_full_speed, plan_set_thermal_mode,
    sensor_display_name, AwccMethod, GModeState, SystemDescription, WmiCommand, FAN_ID_MAX,
    FAN_ID_MIN, SENSOR_ID_CHASSIS, SENSOR_ID_CPU, SENSOR_ID_GPU,
};

/// Upper bound on sensors per fan during `GetFanSensors` enumeration to guard against corrupt BIOS data.
const MAX_SENSORS_PER_FAN: u32 = 16;

/// Read-only DMI system identification queried from `root\CIMV2`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SystemDmiInfo {
    pub model: String,
    pub vendor: String,
    pub bios_version: String,
}

/// Optional read-only BIOS overclocking attribute probe from `root\dcim\sysman`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DcimOcProbe {
    pub namespace_available: bool,
    pub overclocking_enabled: Option<bool>,
    pub attribute_name: Option<String>,
    pub current_value: Option<String>,
}

/// Pluggable transport executing Dell WMI queries and methods.
pub trait WmiTransport: Send + Sync {
    /// Invoke a method on `root\WMI:AWCCWmiMethodFunction` with `[in] uint32 arg2`,
    /// returning `[out] uint32 argr`.
    fn exec_awcc(&self, cmd: WmiCommand) -> CoreResult<u32>;

    /// Check whether `method` is present on `AWCCWmiMethodFunction`.
    fn has_method(&self, method: AwccMethod) -> CoreResult<bool>;

    /// Read DMI model and BIOS version from `root\CIMV2` (read-only).
    fn read_dmi_info(&self) -> CoreResult<SystemDmiInfo>;

    /// Opportunistically probe `root\dcim\sysman` (`DCIM_BIOSEnumeration`) for Dell BIOS
    /// Overclocking status (read-only). Returns `namespace_available: false` if absent.
    fn probe_dcim_oc(&self) -> DcimOcProbe;
}

/// Non-Windows stub transport that reports platform unsupported for hardware WMI operations.
#[derive(Debug, Default)]
pub struct UnsupportedWmiTransport;

impl UnsupportedWmiTransport {
    fn unsupported_err() -> CoreError {
        CoreError::UnsupportedFeature(
            "Dell AWCC ACPI-WMI (root\\WMI) is only supported on Windows".to_string(),
        )
    }
}

impl WmiTransport for UnsupportedWmiTransport {
    fn exec_awcc(&self, _cmd: WmiCommand) -> CoreResult<u32> {
        Err(Self::unsupported_err())
    }

    fn has_method(&self, _method: AwccMethod) -> CoreResult<bool> {
        Err(Self::unsupported_err())
    }

    fn read_dmi_info(&self) -> CoreResult<SystemDmiInfo> {
        Err(Self::unsupported_err())
    }

    fn probe_dcim_oc(&self) -> DcimOcProbe {
        DcimOcProbe::default()
    }
}

#[derive(Debug, Clone)]
struct DiscoveredFan {
    id: u8,
    name: String,
    role: FanRole,
    min_rpm: u32,
    observed_max_rpm: u32,
    sensor_ids: Vec<u8>,
}

#[derive(Debug, Clone)]
struct DiscoveredSensor {
    id: u8,
    name: String,
}

#[derive(Debug, Clone, Default)]
struct ControllerCache {
    probed: bool,
    capabilities: ThermalCapabilities,
    fans: Vec<DiscoveredFan>,
    sensors: Vec<DiscoveredSensor>,
    has_native_full_speed: bool,
    full_speed_via_custom: bool,
    dmi_info: Option<SystemDmiInfo>,
}

/// Dell AWCC ACPI-WMI controller implementing [`ThermalController`].
pub struct WmiThermalController {
    transport: Arc<dyn WmiTransport>,
    cache: RwLock<ControllerCache>,
}

impl WmiThermalController {
    /// Connect to Dell `root\WMI:AWCCWmiMethodFunction` via the dedicated COM MTA worker thread.
    ///
    /// On non-Windows targets, returns `Err(CoreError::UnsupportedFeature(...))`.
    pub fn new() -> CoreResult<Self> {
        #[cfg(windows)]
        {
            let transport = crate::com_thread::ComWmiTransport::connect()?;
            Ok(Self::with_transport(Arc::new(transport)))
        }

        #[cfg(not(windows))]
        {
            Err(UnsupportedWmiTransport::unsupported_err())
        }
    }

    /// Construct a non-Windows stub controller whose WMI operations return
    /// `CoreError::UnsupportedFeature` while `detect_awcc_conflicts()` returns no conflicts.
    pub fn new_stub() -> Self {
        Self::with_transport(Arc::new(UnsupportedWmiTransport))
    }

    /// Construct a controller backed by a custom [`WmiTransport`] (used on Windows with
    /// `ComWmiTransport` and on Linux/Windows unit tests with a mock transport).
    pub fn with_transport(transport: Arc<dyn WmiTransport>) -> Self {
        Self {
            transport,
            cache: RwLock::new(ControllerCache::default()),
        }
    }

    /// Read DMI model, vendor, and BIOS version (cached after first successful query).
    pub fn dmi_info(&self) -> CoreResult<SystemDmiInfo> {
        {
            let guard = self
                .cache
                .read()
                .map_err(|_| CoreError::Internal("WMI cache lock poisoned".to_string()))?;
            if let Some(info) = &guard.dmi_info {
                return Ok(info.clone());
            }
        }

        let info = self.transport.read_dmi_info()?;
        let mut guard = self
            .cache
            .write()
            .map_err(|_| CoreError::Internal("WMI cache lock poisoned".to_string()))?;
        guard.dmi_info = Some(info.clone());
        Ok(info)
    }

    /// Convenience helper returning the DMI device model string (or `"Unknown Dell G-Series"`).
    pub fn device_model(&self) -> String {
        self.dmi_info()
            .ok()
            .map(|d| d.model)
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "Unknown Dell G-Series".to_string())
    }

    /// Convenience helper returning the SMBIOS BIOS version string (or `"Unknown"`).
    pub fn bios_version(&self) -> String {
        self.dmi_info()
            .ok()
            .map(|d| d.bios_version)
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "Unknown".to_string())
    }

    /// Assemble a combined [`BiosOcReport`] from optional `root\dcim\sysman`, `TccControl`,
    /// `MemoryOCControl`, and standard Dell F2 BIOS unlock instructions.
    pub fn get_bios_oc_report(&self) -> CoreResult<BiosOcReport> {
        let tcc = self.get_tcc_config().unwrap_or_default();
        let memory_oc = self.get_memory_oc_status().unwrap_or_default();
        let dcim = self.transport.probe_dcim_oc();

        let status = match dcim.overclocking_enabled {
            Some(true) => BiosOcStatus::Enabled,
            Some(false) => BiosOcStatus::LockedInBios,
            None => BiosOcStatus::Unknown,
        };

        Ok(BiosOcReport {
            status,
            tcc,
            memory_oc,
            dcim_sysman_available: dcim.namespace_available,
            unlock_instructions: default_bios_unlock_instructions(),
        })
    }

    /// Set BIOS memory XMP profile via `MemoryOCControl(0x03)` (often requires reboot).
    pub fn set_memory_xmp_profile(&self, profile: u8) -> CoreResult<()> {
        let caps = self.ensure_probed()?;
        if !caps.supports_memory_oc {
            return Err(CoreError::UnsupportedFeature(
                "MemoryOCControl (0x17) is not supported by this BIOS".to_string(),
            ));
        }
        let cmd = cmd_memory_oc_set_xmp(profile);
        let argr = self.transport.exec_awcc(cmd)?;
        check_command_ack(cmd, argr)
    }

    /// Convenience wrapper matching [`ThermalController::detect_awcc_conflicts`].
    pub fn awcc_conflict_report(&self) -> AwccConflictReport {
        conflict::detect_awcc_conflicts()
    }

    /// Safety cleanup routine per `HARDWARE_SPEC.md` §1.5.3: exit G-Mode if active,
    /// reset custom fan boosts to `0`, and restore `Balanced` so fans never remain stranded.
    pub fn emergency_restore_balanced(&self) -> CoreResult<()> {
        self.set_thermal_mode(ThermalMode::Balanced)
    }

    // --- Internal Discovery & Execution Helpers ---

    fn ensure_probed(&self) -> CoreResult<ThermalCapabilities> {
        {
            let guard = self
                .cache
                .read()
                .map_err(|_| CoreError::Internal("WMI cache lock poisoned".to_string()))?;
            if guard.probed {
                return Ok(guard.capabilities.clone());
            }
        }
        self.probe_capabilities()
    }

    fn read_live_g_mode_state(&self, supports_g_mode: bool) -> CoreResult<GModeState> {
        let active_profile_raw = self.transport.exec_awcc(cmd_current_thermal_profile())?;
        let active_profile_code = decode_resource_id(active_profile_raw).unwrap_or(0);

        let game_shift_status = if supports_g_mode {
            match self.transport.exec_awcc(cmd_get_game_shift_status()) {
                Ok(argr) => parse_game_shift_status(argr).unwrap_or(false),
                Err(_) => false,
            }
        } else {
            false
        };

        Ok(GModeState {
            active_profile_code,
            game_shift_status,
        })
    }

    fn execute_plan(&self, plan: &[WmiCommand]) -> CoreResult<()> {
        for &cmd in plan {
            let argr = self.transport.exec_awcc(cmd)?;
            check_command_ack(cmd, argr)?;
        }
        Ok(())
    }

    fn cached_fan_ids(&self) -> CoreResult<Vec<u8>> {
        let guard = self
            .cache
            .read()
            .map_err(|_| CoreError::Internal("WMI cache lock poisoned".to_string()))?;
        Ok(guard.fans.iter().map(|f| f.id).collect())
    }

    fn discover_hardware(&self) -> CoreResult<ControllerCache> {
        // Step 1: Query System Description (`Thermal_Information(0x02)`).
        let mut fan_ids: Vec<u8> = Vec::new();
        let mut sensor_ids: Vec<u8> = Vec::new();
        let mut raw_profile_ids: Vec<u8> = Vec::new();

        match self
            .transport
            .exec_awcc(cmd_system_description())
            .and_then(SystemDescription::parse)
        {
            Ok(desc) => {
                let mut idx: usize = 0;

                // Fans: [0 .. fan_count)
                for _ in 0..desc.fan_count {
                    if let Ok(raw) = self.transport.exec_awcc(cmd_resource_id(idx as u8)) {
                        if let Some(id) = decode_resource_id(raw) {
                            if !fan_ids.contains(&id) {
                                fan_ids.push(id);
                            }
                        } else {
                            break;
                        }
                    }
                    idx += 1;
                }

                // Sensors: [fan_count .. fan_count + sensor_count)
                idx = desc.fan_count as usize;
                for _ in 0..desc.sensor_count {
                    if let Ok(raw) = self.transport.exec_awcc(cmd_resource_id(idx as u8)) {
                        if let Some(id) = decode_resource_id(raw) {
                            if !sensor_ids.contains(&id) {
                                sensor_ids.push(id);
                            }
                        } else {
                            break;
                        }
                    }
                    idx += 1;
                }

                // Profiles: [fan_count + sensor_count + unknown_count .. total)
                idx = (desc.fan_count as usize)
                    + (desc.sensor_count as usize)
                    + (desc.unknown_count as usize);
                for _ in 0..desc.profile_count {
                    if idx > u8::MAX as usize {
                        break;
                    }
                    match self.transport.exec_awcc(cmd_resource_id(idx as u8)) {
                        Ok(raw) => {
                            if let Some(code) = decode_resource_id(raw) {
                                if !raw_profile_ids.contains(&code) {
                                    raw_profile_ids.push(code);
                                }
                            } else {
                                // Stop early on sentinel (some BIOSes over-report profile_count).
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                    idx += 1;
                }
            }
            Err(CoreError::UnsupportedFeature(msg)) => {
                return Err(CoreError::UnsupportedFeature(msg));
            }
            Err(CoreError::PermissionDenied(msg)) => {
                return Err(CoreError::PermissionDenied(msg));
            }
            Err(CoreError::HardwareUnavailable(msg)) => {
                return Err(CoreError::HardwareUnavailable(msg));
            }
            Err(_) => {
                // Fall through to GetFanSensors range scan per HARDWARE_SPEC.md §1.4.
            }
        }

        // Step 2: Fallback fan scan `0x31..=0x63` if `0x02` failed or reported 0 fans.
        if fan_ids.is_empty() {
            for candidate_fan in FAN_ID_MIN..=FAN_ID_MAX {
                if let Ok(raw_cnt) = self
                    .transport
                    .exec_awcc(cmd_fan_sensor_count(candidate_fan))
                {
                    if !is_error_sentinel(raw_cnt) && raw_cnt > 0 && raw_cnt <= MAX_SENSORS_PER_FAN
                    {
                        fan_ids.push(candidate_fan);
                    }
                }
            }
        }

        // Step 3: Map each fan to its associated sensors and read min/max RPM bounds.
        let mut fans: Vec<DiscoveredFan> = Vec::with_capacity(fan_ids.len());
        let mut cpu_count = 0usize;
        let mut gpu_count = 0usize;
        let mut chassis_count = 0usize;

        for &fan_id in &fan_ids {
            let mut associated = Vec::new();
            if let Ok(raw_cnt) = self.transport.exec_awcc(cmd_fan_sensor_count(fan_id)) {
                if !is_error_sentinel(raw_cnt) {
                    let count = raw_cnt.min(MAX_SENSORS_PER_FAN);
                    for j in 0..count {
                        if let Ok(raw_sid) =
                            self.transport.exec_awcc(cmd_fan_sensor_id(fan_id, j as u8))
                        {
                            if let Some(sid) = decode_resource_id(raw_sid) {
                                if !associated.contains(&sid) {
                                    associated.push(sid);
                                }
                                if !sensor_ids.contains(&sid) {
                                    sensor_ids.push(sid);
                                }
                            }
                        }
                    }
                }
            }

            let role = infer_fan_role(fan_id, &associated);
            let ordinal = match role {
                FanRole::Cpu => {
                    let o = cpu_count;
                    cpu_count += 1;
                    o
                }
                FanRole::Gpu => {
                    let o = gpu_count;
                    gpu_count += 1;
                    o
                }
                FanRole::Chassis => {
                    let o = chassis_count;
                    chassis_count += 1;
                    o
                }
                FanRole::Unknown => 0,
            };

            let min_rpm = self
                .transport
                .exec_awcc(cmd_fan_min_rpm(fan_id))
                .ok()
                .filter(|&v| !is_error_sentinel(v))
                .unwrap_or(0);
            let max_rpm = self
                .transport
                .exec_awcc(cmd_fan_max_rpm(fan_id))
                .ok()
                .filter(|&v| !is_error_sentinel(v))
                .unwrap_or(0);

            fans.push(DiscoveredFan {
                id: fan_id,
                name: fan_display_name(fan_id, role, ordinal),
                role,
                min_rpm,
                observed_max_rpm: max_rpm,
                sensor_ids: associated,
            });
        }

        let sensors: Vec<DiscoveredSensor> = sensor_ids
            .iter()
            .map(|&id| DiscoveredSensor {
                id,
                name: sensor_display_name(id),
            })
            .collect();

        // Step 4: Probe default & current thermal profile to detect USTT vs Legacy table.
        let default_profile_argr = self.transport.exec_awcc(cmd_default_thermal_profile()).ok();
        let current_profile_argr = self.transport.exec_awcc(cmd_current_thermal_profile()).ok();
        let table_kind =
            detect_thermal_table(&raw_profile_ids, default_profile_argr, current_profile_argr);
        let has_native_full_speed = has_native_full_speed_profile(&raw_profile_ids, table_kind);

        // Step 5: Probe optional G-Mode (`GameShiftStatus 0x25`), TCC (`0x1E`), MemoryOC (`0x17`).
        let supports_g_mode = match self.transport.has_method(AwccMethod::GameShiftStatus) {
            Ok(true) => self
                .transport
                .exec_awcc(cmd_get_game_shift_status())
                .map(|argr| !is_error_sentinel(argr))
                .unwrap_or(false),
            _ => raw_profile_ids.contains(&ThermalMode::WMI_GMODE),
        };

        let (supports_tcc_offset, tcc_max_temp_c, tcc_max_offset_c) =
            match self.transport.has_method(AwccMethod::TccControl) {
                Ok(true) => {
                    let max_t = self
                        .transport
                        .exec_awcc(cmd_tcc_max_temp())
                        .ok()
                        .filter(|&v| !is_error_sentinel(v) && v > 0 && v <= 125)
                        .map(|v| v as u8);
                    let max_o = self
                        .transport
                        .exec_awcc(cmd_tcc_max_offset())
                        .ok()
                        .filter(|&v| !is_error_sentinel(v) && v <= 50)
                        .map(|v| v as u8);
                    match (max_t, max_o) {
                        (Some(mt), Some(mo)) => (true, Some(mt), Some(mo)),
                        _ => (false, None, None),
                    }
                }
                _ => (false, None, None),
            };

        let supports_memory_oc = match self.transport.has_method(AwccMethod::MemoryOcControl) {
            Ok(true) => self
                .transport
                .exec_awcc(cmd_memory_oc_get_xmp())
                .map(|argr| !is_error_sentinel(argr))
                .unwrap_or(false),
            _ => false,
        };

        let supported_modes =
            extract_supported_modes(&raw_profile_ids, table_kind, supports_g_mode);
        let supported = !fans.is_empty() || table_kind != ThermalTableKind::Unknown;

        let capabilities = ThermalCapabilities {
            supported,
            table_kind,
            supported_modes,
            supports_g_mode,
            supports_full_speed: has_native_full_speed || !fans.is_empty(),
            supports_manual_fan_boost: !fans.is_empty(),
            supports_tcc_offset,
            tcc_max_temp_c,
            tcc_max_offset_c,
            supports_memory_oc,
            fan_count: fans.len().min(u8::MAX as usize) as u8,
            sensor_count: sensors.len().min(u8::MAX as usize) as u8,
        };

        Ok(ControllerCache {
            probed: true,
            capabilities,
            fans,
            sensors,
            has_native_full_speed,
            full_speed_via_custom: false,
            dmi_info: None,
        })
    }
}

impl ThermalController for WmiThermalController {
    fn probe_capabilities(&self) -> CoreResult<ThermalCapabilities> {
        let mut discovered = self.discover_hardware()?;
        let caps = discovered.capabilities.clone();

        let mut guard = self
            .cache
            .write()
            .map_err(|_| CoreError::Internal("WMI cache lock poisoned".to_string()))?;
        // Preserve already-cached DMI info and custom full-speed state across re-probes.
        discovered.dmi_info = guard.dmi_info.clone();
        discovered.full_speed_via_custom = guard.full_speed_via_custom;
        *guard = discovered;

        Ok(caps)
    }

    fn read_telemetry(&self) -> CoreResult<ThermalTelemetry> {
        let caps = self.ensure_probed()?;

        let (sensors_meta, fans_meta, full_speed_via_custom) = {
            let guard = self
                .cache
                .read()
                .map_err(|_| CoreError::Internal("WMI cache lock poisoned".to_string()))?;
            (
                guard.sensors.clone(),
                guard.fans.clone(),
                guard.full_speed_via_custom,
            )
        };

        // Read all discovered temperature sensors (filtering bogus 0 / >150°C readings).
        let mut cpu_temp_c = None;
        let mut gpu_temp_c_wmi = None;
        let mut ambient_temp_c = None;
        let mut sensor_readings = Vec::with_capacity(sensors_meta.len());

        for sensor in &sensors_meta {
            let temp_c = self
                .transport
                .exec_awcc(cmd_sensor_temperature(sensor.id))
                .ok()
                .and_then(parse_sensor_temp_c);

            match sensor.id {
                SENSOR_ID_CPU => cpu_temp_c = temp_c,
                SENSOR_ID_GPU => gpu_temp_c_wmi = temp_c,
                SENSOR_ID_CHASSIS => ambient_temp_c = temp_c,
                _ => {}
            }

            sensor_readings.push(ThermalSensorInfo {
                id: sensor.id,
                name: sensor.name.clone(),
                temp_c,
            });
        }

        // Read all discovered fans and dynamically update observed peak max RPM.
        let mut fan_readings = Vec::with_capacity(fans_meta.len());
        let mut peak_updates: Vec<(u8, u32)> = Vec::new();

        for fan in &fans_meta {
            let rpm = self
                .transport
                .exec_awcc(cmd_fan_rpm(fan.id))
                .ok()
                .filter(|&v| !is_error_sentinel(v))
                .unwrap_or(0);

            let max_rpm = fan.observed_max_rpm.max(rpm);
            if max_rpm > fan.observed_max_rpm {
                peak_updates.push((fan.id, max_rpm));
            }

            let reported_pct = self.transport.exec_awcc(cmd_fan_percent(fan.id)).ok();
            let percent = compute_fan_percent(reported_pct, rpm, max_rpm);

            let boost_percent = self
                .transport
                .exec_awcc(cmd_fan_boost(fan.id))
                .ok()
                .and_then(parse_fan_boost_percent)
                .unwrap_or(0);

            fan_readings.push(FanInfo {
                id: fan.id,
                name: fan.name.clone(),
                role: fan.role,
                rpm,
                percent,
                min_rpm: fan.min_rpm,
                max_rpm,
                boost_percent,
                sensor_ids: fan.sensor_ids.clone(),
            });
        }

        if !peak_updates.is_empty() {
            if let Ok(mut guard) = self.cache.write() {
                for (fan_id, peak) in peak_updates {
                    if let Some(entry) = guard.fans.iter_mut().find(|f| f.id == fan_id) {
                        entry.observed_max_rpm = entry.observed_max_rpm.max(peak);
                    }
                }
            }
        }

        let state = self.read_live_g_mode_state(caps.supports_g_mode)?;
        let g_mode_active = state.is_g_mode_active();
        let active_mode = state.active_mode();

        let full_speed_active = active_mode == ThermalMode::FullSpeed
            || (active_mode == ThermalMode::Custom
                && full_speed_via_custom
                && !fan_readings.is_empty()
                && fan_readings.iter().all(|f| f.boost_percent >= 100));

        let tcc_offset_c = if caps.supports_tcc_offset {
            self.transport
                .exec_awcc(cmd_tcc_current_offset())
                .ok()
                .filter(|&v| !is_error_sentinel(v))
                .map(|v| clamp_tcc_offset(v as u8, caps.tcc_max_offset_c))
        } else {
            None
        };

        Ok(ThermalTelemetry {
            cpu_temp_c,
            gpu_temp_c_wmi,
            ambient_temp_c,
            sensors: sensor_readings,
            fans: fan_readings,
            active_mode,
            g_mode_active,
            full_speed_active,
            tcc_offset_c,
        })
    }

    fn set_thermal_mode(&self, mode: ThermalMode) -> CoreResult<()> {
        let caps = self.ensure_probed()?;
        if mode == ThermalMode::GMode && !caps.supports_g_mode {
            return Err(CoreError::UnsupportedFeature(
                "G-Mode (GameShiftStatus 0x25) is not supported by this BIOS".to_string(),
            ));
        }

        let current = self.read_live_g_mode_state(caps.supports_g_mode)?;
        let fan_ids = self.cached_fan_ids()?;
        let plan = plan_set_thermal_mode(current, mode, caps.table_kind, &fan_ids)?;
        self.execute_plan(&plan)?;

        if let Ok(mut guard) = self.cache.write() {
            guard.full_speed_via_custom = false;
        }
        Ok(())
    }

    fn set_g_mode(&self, enabled: bool) -> CoreResult<()> {
        let caps = self.ensure_probed()?;
        if enabled && !caps.supports_g_mode {
            return Err(CoreError::UnsupportedFeature(
                "G-Mode (GameShiftStatus 0x25) is not supported by this BIOS".to_string(),
            ));
        }

        // ALWAYS read GameShiftStatus(0x02) + Thermal_Information(0x0B) before toggling 0x01!
        let current = self.read_live_g_mode_state(caps.supports_g_mode)?;
        let fan_ids = self.cached_fan_ids()?;

        let plan = if enabled {
            plan_enable_g_mode(current)
        } else {
            plan_disable_g_mode(current, ThermalMode::Balanced, caps.table_kind, &fan_ids)?
        };

        self.execute_plan(&plan)?;

        if let Ok(mut guard) = self.cache.write() {
            guard.full_speed_via_custom = false;
        }
        Ok(())
    }

    fn set_full_speed(&self, enabled: bool) -> CoreResult<()> {
        let caps = self.ensure_probed()?;
        let (has_native_full_speed, fan_ids) = {
            let guard = self
                .cache
                .read()
                .map_err(|_| CoreError::Internal("WMI cache lock poisoned".to_string()))?;
            (
                guard.has_native_full_speed,
                guard.fans.iter().map(|f| f.id).collect::<Vec<u8>>(),
            )
        };

        if enabled && !has_native_full_speed && fan_ids.is_empty() {
            return Err(CoreError::UnsupportedFeature(
                "Full Speed fans unavailable: no native Full Speed profile or controllable fans detected".to_string(),
            ));
        }

        let current = self.read_live_g_mode_state(caps.supports_g_mode)?;
        let plan = plan_set_full_speed(
            current,
            enabled,
            caps.table_kind,
            has_native_full_speed,
            &fan_ids,
        )?;
        self.execute_plan(&plan)?;

        if let Ok(mut guard) = self.cache.write() {
            guard.full_speed_via_custom = enabled && !has_native_full_speed;
        }
        Ok(())
    }

    fn set_fan_boost(&self, fan_id: u8, boost_percent: u8) -> CoreResult<()> {
        let caps = self.ensure_probed()?;
        let fan_ids = self.cached_fan_ids()?;
        if !fan_ids.is_empty() && !fan_ids.contains(&fan_id) {
            return Err(CoreError::InvalidInput(format!(
                "fan ID 0x{fan_id:02X} not found in discovered fans ({fan_ids:02X?})"
            )));
        }

        let current = self.read_live_g_mode_state(caps.supports_g_mode)?;
        let plan = plan_set_fan_boost(current, fan_id, boost_percent, caps.table_kind)?;
        self.execute_plan(&plan)?;

        if let Ok(mut guard) = self.cache.write() {
            guard.full_speed_via_custom = false;
        }
        Ok(())
    }

    fn get_tcc_config(&self) -> CoreResult<TccConfig> {
        let caps = self.ensure_probed()?;
        if !caps.supports_tcc_offset {
            return Ok(TccConfig {
                supported: false,
                ..TccConfig::default()
            });
        }

        let max_tcc_raw = self.transport.exec_awcc(cmd_tcc_max_temp())?;
        let max_offset_raw = self.transport.exec_awcc(cmd_tcc_max_offset())?;
        let current_offset_raw = self.transport.exec_awcc(cmd_tcc_current_offset())?;

        let max_tcc_c = check_argr(max_tcc_raw, "TccControl(0x01)")? as u8;
        let max_offset_c = check_argr(max_offset_raw, "TccControl(0x02)")? as u8;
        let current_offset_c = check_argr(current_offset_raw, "TccControl(0x03)")? as u8;

        Ok(TccConfig {
            supported: true,
            max_tcc_c,
            max_offset_c,
            current_offset_c: clamp_tcc_offset(current_offset_c, Some(max_offset_c)),
        })
    }

    fn set_tcc_offset(&self, offset_c: u8) -> CoreResult<()> {
        let caps = self.ensure_probed()?;
        if !caps.supports_tcc_offset {
            return Err(CoreError::UnsupportedFeature(
                "TccControl (0x1E) is not supported by this BIOS".to_string(),
            ));
        }

        let cmd = cmd_tcc_set_offset(offset_c, caps.tcc_max_offset_c);
        let argr = self.transport.exec_awcc(cmd)?;
        check_command_ack(cmd, argr)
    }

    fn get_memory_oc_status(&self) -> CoreResult<MemoryOcStatus> {
        let caps = self.ensure_probed()?;
        if !caps.supports_memory_oc {
            return Ok(MemoryOcStatus {
                supported: false,
                current_xmp_profile: 0,
            });
        }

        let raw = self.transport.exec_awcc(cmd_memory_oc_get_xmp())?;
        let profile = check_argr(raw, "MemoryOCControl(0x02)")? as u8;

        Ok(MemoryOcStatus {
            supported: true,
            current_xmp_profile: profile,
        })
    }

    fn detect_awcc_conflicts(&self) -> AwccConflictReport {
        conflict::detect_awcc_conflicts()
    }
}
