//! Exact `#[repr(C)]` NVIDIA NVAPI FFI bindings, interface IDs, and safe dynamic loader.
//!
//! All struct definitions and `nvapi_QueryInterface` function IDs match
//! `docs/HARDWARE_SPEC.md` §3.3 and are compiled and ABI-tested on every platform.
//! On Windows (`#[cfg(windows)]`), `nvapi64.dll` is loaded exclusively from `System32`
//! via `LoadLibraryExW(..., LOAD_LIBRARY_SEARCH_SYSTEM32)` to prevent DLL hijacking.
//!
//! 100% ring-3 user-mode using NVIDIA's official signed display driver interface.

use std::fmt;
use std::mem::size_of;

use gcommand_core::error::{CoreError, CoreResult};
use gcommand_core::types::GpuOcConfig;

// --- Verified `nvapi_QueryInterface` Function IDs (HARDWARE_SPEC.md §3.3) ---

/// `NvAPI_Initialize` — must be invoked before any other NVAPI call.
pub const NVAPI_ID_INITIALIZE: u32 = 0x0150_E828;
/// `NvAPI_Unload` — releases NVAPI resources on clean shutdown.
pub const NVAPI_ID_UNLOAD: u32 = 0xD22B_DD7E;
/// `NvAPI_EnumPhysicalGPUs` — enumerates up to 64 physical NVIDIA GPU handles.
pub const NVAPI_ID_ENUM_PHYSICAL_GPUS: u32 = 0xE5AC_921F;
/// `NvAPI_GPU_GetFullName` — retrieves the 64-byte ASCII GPU marketing name.
pub const NVAPI_ID_GPU_GET_FULL_NAME: u32 = 0xCEEE_8E9F;
/// `NvAPI_GPU_GetThermalSettings` — primary GPU die temperature source on Dell G-Series.
pub const NVAPI_ID_GPU_GET_THERMAL_SETTINGS: u32 = 0xE364_0A56;
/// `NvAPI_GPU_GetAllClockFrequencies` — live Graphics (`domain 0`) & Memory (`domain 4`) clocks in kHz.
pub const NVAPI_ID_GPU_GET_ALL_CLOCK_FREQUENCIES: u32 = 0xDCB6_16C3;
/// `NvAPI_GPU_GetDynamicPstatesInfoEx` — live GPU Core & FrameBuffer utilization percentages.
pub const NVAPI_ID_GPU_GET_DYNAMIC_PSTATES_INFO_EX: u32 = 0x60DE_D2ED;
/// `NvAPI_GPU_ClientPowerTopologyGetStatus` — live GPU power topology telemetry.
pub const NVAPI_ID_GPU_CLIENT_POWER_TOPOLOGY_GET_STATUS: u32 = 0xEDCF_624E;
/// `NvAPI_GPU_GetPstates20` — reads P-States 2.0 clock offsets & driver-enforced `[min, max]` bounds (kHz).
pub const NVAPI_ID_GPU_GET_PSTATES20: u32 = 0x6FF8_1213;
/// `NvAPI_GPU_SetPstates20` — applies P-States 2.0 Core (`domain 0`) & Memory (`domain 4`) clock offsets (kHz).
pub const NVAPI_ID_GPU_SET_PSTATES20: u32 = 0x0F4D_AE6B;

// --- NVAPI Status, Domain & Array Constants ---

/// Standard NVAPI success return code (`NVAPI_OK`).
pub const NVAPI_OK: i32 = 0;
/// NVAPI error indicating an Optimus dGPU is currently powered down (`NVAPI_GPU_NOT_POWERED`).
pub const NVAPI_GPU_NOT_POWERED: i32 = -160;

pub const NVAPI_MAX_PHYSICAL_GPUS: usize = 64;
pub const NVAPI_SHORT_STRING_MAX: usize = 64;
pub const NVAPI_MAX_THERMAL_SENSORS_PER_GPU: usize = 3;
pub const NVAPI_MAX_GPU_PUBLIC_CLOCKS: usize = 32;
pub const NVAPI_MAX_GPU_UTILIZATIONS: usize = 8;
pub const NVAPI_MAX_GPU_PERF_PSTATES: usize = 16;
pub const NVAPI_MAX_GPU_PSTATE20_CLOCKS: usize = 8;
pub const NVAPI_MAX_GPU_PSTATE20_BASE_VOLTAGES: usize = 4;

/// NVAPI clock domain ID for Graphics / Core clock (`0`).
pub const NVAPI_CLOCK_DOMAIN_GRAPHICS: u32 = 0;
/// NVAPI clock domain ID for Memory clock (`4`).
pub const NVAPI_CLOCK_DOMAIN_MEMORY: u32 = 4;
/// NVAPI P-State ID for P0 (maximum 3D performance state).
pub const NVAPI_PSTATE_P0: u32 = 0;

/// NVAPI thermal sensor target: GPU Core die (`1`).
pub const NVAPI_THERMAL_TARGET_GPU: u32 = 1;
/// NVAPI thermal sensor target: query all sensors (`15`).
pub const NVAPI_THERMAL_TARGET_ALL: u32 = 15;

/// NVAPI clock frequency type: current clock (`0`).
pub const NVAPI_CLOCK_TYPE_CURRENT: u32 = 0;
/// NVAPI clock frequency type: base clock (`1`).
pub const NVAPI_CLOCK_TYPE_BASE: u32 = 1;
/// NVAPI clock frequency type: boost clock (`2`).
pub const NVAPI_CLOCK_TYPE_BOOST: u32 = 2;

/// Inclusive `(min_mhz, max_mhz)` clock offset range reported by the NVIDIA driver.
pub type ClockRangeMhz = (i32, i32);

/// Compute the NVAPI version header word (`sizeof(T) | (ver << 16)`).
#[inline]
pub const fn make_nvapi_version<T>(ver: u32) -> u32 {
    (size_of::<T>() as u32) | (ver << 16)
}

// --- Exact `#[repr(C)]` NVAPI P-States 2.0 v2 Structs ---

/// Driver-enforced `[min, max]` delta range in kHz (or µV for voltage entries).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(non_camel_case_types)]
pub struct NV_GPU_PERF_PSTATES20_PARAM_DELTA_RANGE {
    /// Minimum allowed delta (kHz).
    pub min: i32,
    /// Maximum allowed delta (kHz).
    pub max: i32,
}

/// Signed clock/voltage delta value paired with its driver-enforced `[min, max]` range.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(non_camel_case_types)]
pub struct NV_GPU_PERF_PSTATES20_PARAM_DELTA {
    /// Delta offset in kHz (e.g., `+100 MHz` = `+100_000` kHz).
    pub value: i32,
    /// Driver-reported safe `[min, max]` bounds in kHz.
    pub value_range: NV_GPU_PERF_PSTATES20_PARAM_DELTA_RANGE,
}

/// Base voltage entry inside `NV_GPU_PERF_PSTATES20_INFO`.
///
/// Always unused on laptops (`num_base_voltages = 0`, `over_voltage.num_voltages = 0`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(non_camel_case_types)]
pub struct NV_GPU_PSTATE20_BASE_VOLTAGE_ENTRY_V1 {
    /// `0` = Core voltage domain.
    pub domain_id: u32,
    /// Bit 0 = `editable`, bits 1..31 = `reserved`.
    pub flags: u32,
    pub voltage_uv: u32,
    pub voltage_delta_uv: NV_GPU_PERF_PSTATES20_PARAM_DELTA,
}

/// Single-frequency clock union arm.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(non_camel_case_types)]
pub struct NV_GPU_PSTATE20_CLOCK_SINGLE {
    pub frequency_khz: u32,
}

/// Range-frequency clock union arm.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(non_camel_case_types)]
pub struct NV_GPU_PSTATE20_CLOCK_RANGE {
    pub min_frequency_khz: u32,
    pub max_frequency_khz: u32,
    pub domain_id: u32,
    pub min_voltage_uv: u32,
    pub max_voltage_uv: u32,
}

/// C union arm inside `NV_GPU_PSTATE20_CLOCK_ENTRY_V1`.
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(non_camel_case_types)]
pub union NV_GPU_PSTATE20_CLOCK_DATA {
    pub single: NV_GPU_PSTATE20_CLOCK_SINGLE,
    pub range: NV_GPU_PSTATE20_CLOCK_RANGE,
}

impl Default for NV_GPU_PSTATE20_CLOCK_DATA {
    fn default() -> Self {
        Self {
            range: NV_GPU_PSTATE20_CLOCK_RANGE::default(),
        }
    }
}

/// Individual clock domain entry inside a P-State (`NV_GPU_PSTATE20_CLOCK_ENTRY_V1`).
#[repr(C)]
#[derive(Clone, Copy, Default)]
#[allow(non_camel_case_types)]
pub struct NV_GPU_PSTATE20_CLOCK_ENTRY_V1 {
    /// `0` = Graphics (Core), `4` = Memory.
    pub domain_id: u32,
    /// `0` = Single / Boost clock delta, `1` = Range.
    pub type_id: u32,
    /// Bit 0 = `editable`, bits 1..31 = `reserved`.
    pub flags: u32,
    /// Frequency offset in **kHz** (`mhz * 1000`) plus driver `[min, max]` kHz bounds.
    pub frequency_delta_khz: NV_GPU_PERF_PSTATES20_PARAM_DELTA,
    /// Frequency single/range payload union.
    pub data: NV_GPU_PSTATE20_CLOCK_DATA,
}

impl NV_GPU_PSTATE20_CLOCK_ENTRY_V1 {
    /// Returns `true` if the driver marks this clock domain as editable (bit 0).
    #[inline]
    pub const fn is_editable(&self) -> bool {
        (self.flags & 1) != 0
    }

    /// Sets or clears bit 0 (`editable`) while preserving reserved bits.
    #[inline]
    pub fn set_editable(&mut self, editable: bool) {
        if editable {
            self.flags |= 1;
        } else {
            self.flags &= !1;
        }
    }
}

impl fmt::Debug for NV_GPU_PSTATE20_CLOCK_ENTRY_V1 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NV_GPU_PSTATE20_CLOCK_ENTRY_V1")
            .field("domain_id", &self.domain_id)
            .field("type_id", &self.type_id)
            .field("editable", &self.is_editable())
            .field("frequency_delta_khz", &self.frequency_delta_khz)
            .finish()
    }
}

/// Per-P-State block inside `NV_GPU_PERF_PSTATES20_INFO`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
#[allow(non_camel_case_types)]
pub struct NV_GPU_PERF_PSTATES20_PSTATE_ENTRY {
    /// `0` = P0 (maximum 3D performance state).
    pub pstate_id: u32,
    /// Bit 0 = `editable`, bits 1..31 = `reserved`.
    pub flags: u32,
    pub clocks: [NV_GPU_PSTATE20_CLOCK_ENTRY_V1; NVAPI_MAX_GPU_PSTATE20_CLOCKS],
    pub base_voltages:
        [NV_GPU_PSTATE20_BASE_VOLTAGE_ENTRY_V1; NVAPI_MAX_GPU_PSTATE20_BASE_VOLTAGES],
}

impl NV_GPU_PERF_PSTATES20_PSTATE_ENTRY {
    #[inline]
    pub const fn is_editable(&self) -> bool {
        (self.flags & 1) != 0
    }
}

/// Over-voltage trailer of `NV_GPU_PERF_PSTATES20_INFO` v2 (always zeroed on laptops).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
#[allow(non_camel_case_types)]
pub struct NV_GPU_PERF_PSTATES20_OVERVOLTAGE {
    /// MUST ALWAYS be `0` on laptops.
    pub num_voltages: u32,
    pub voltages: [NV_GPU_PSTATE20_BASE_VOLTAGE_ENTRY_V1; NVAPI_MAX_GPU_PSTATE20_BASE_VOLTAGES],
}

/// Exact `NV_GPU_PERF_PSTATES20_INFO` v2 struct (`0x21CF8` version header, 7416 bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
#[allow(non_camel_case_types)]
pub struct NV_GPU_PERF_PSTATES20_INFO {
    /// `MAKE_NVAPI_VERSION(NV_GPU_PERF_PSTATES20_INFO, 2)` (`0x0002_1CF8`).
    pub version: u32,
    /// Bit 0 = `editable`, bits 1..31 = `reserved`.
    pub flags: u32,
    /// Number of valid entries in `p_states` (set to `1` when writing P0 offsets).
    pub num_pstates: u32,
    /// Number of valid entries per P-State in `clocks` (`2` for Core + Memory).
    pub num_clocks: u32,
    /// MUST ALWAYS be `0` on laptops (voltage locked!).
    pub num_base_voltages: u32,
    pub p_states: [NV_GPU_PERF_PSTATES20_PSTATE_ENTRY; NVAPI_MAX_GPU_PERF_PSTATES],
    pub over_voltage: NV_GPU_PERF_PSTATES20_OVERVOLTAGE,
}

/// Verified NVAPI v2 version word for `NV_GPU_PERF_PSTATES20_INFO` (`0x0002_1CF8`).
pub const NV_GPU_PERF_PSTATES20_INFO_VER2: u32 =
    make_nvapi_version::<NV_GPU_PERF_PSTATES20_INFO>(2);

impl Default for NV_GPU_PERF_PSTATES20_INFO {
    fn default() -> Self {
        Self::new_v2()
    }
}

impl NV_GPU_PERF_PSTATES20_INFO {
    /// Create a zero-initialized `NV_GPU_PERF_PSTATES20_INFO` v2 struct for `GetPstates20`.
    pub fn new_v2() -> Self {
        Self {
            version: NV_GPU_PERF_PSTATES20_INFO_VER2,
            flags: 0,
            num_pstates: 0,
            num_clocks: 0,
            num_base_voltages: 0,
            p_states: [NV_GPU_PERF_PSTATES20_PSTATE_ENTRY::default(); NVAPI_MAX_GPU_PERF_PSTATES],
            over_voltage: NV_GPU_PERF_PSTATES20_OVERVOLTAGE::default(),
        }
    }

    /// Build a `SetPstates20` payload targeting P0 Core (`domain 0`) and Memory (`domain 4`)
    /// clock offsets in kHz, strictly enforcing `numBaseVoltages == 0` and `overVoltage.numVoltages == 0`.
    pub fn for_p0_clock_offsets(config: GpuOcConfig) -> Self {
        let mut info = Self::new_v2();
        info.num_pstates = 1;
        info.num_clocks = 2;
        info.num_base_voltages = 0;
        info.over_voltage.num_voltages = 0;

        let p0 = &mut info.p_states[0];
        p0.pstate_id = NVAPI_PSTATE_P0;

        // Clock 0: Graphics / Core (domainId = 0)
        p0.clocks[0].domain_id = NVAPI_CLOCK_DOMAIN_GRAPHICS;
        p0.clocks[0].type_id = 0;
        p0.clocks[0].frequency_delta_khz.value = config.core_offset_khz();

        // Clock 1: Memory (domainId = 4)
        p0.clocks[1].domain_id = NVAPI_CLOCK_DOMAIN_MEMORY;
        p0.clocks[1].type_id = 0;
        p0.clocks[1].frequency_delta_khz.value = config.mem_offset_khz();

        info
    }

    /// Build a `SetPstates20` stock-reset payload (`0` kHz Core, `0` kHz Memory, `0` voltages).
    pub fn for_stock_reset() -> Self {
        Self::for_p0_clock_offsets(GpuOcConfig::stock())
    }

    /// Enforce the hard laptop safety invariant that no GPU voltage entries are modified.
    pub fn validate_voltage_safety(&self) -> CoreResult<()> {
        if self.num_base_voltages != 0 || self.over_voltage.num_voltages != 0 {
            return Err(CoreError::SafetyViolation(
                "laptop GPU voltage modification is strictly forbidden (numBaseVoltages must be 0)"
                    .to_string(),
            ));
        }
        Ok(())
    }

    /// Returns `true` if bit 0 (`editable`) is set on the top-level P-States info header.
    #[inline]
    pub const fn is_editable(&self) -> bool {
        (self.flags & 1) != 0
    }

    /// Extract driver-reported `(core_range_mhz, mem_range_mhz)` bounds for P0 (`pstate_id == 0`).
    pub fn extract_p0_limits_mhz(&self) -> (Option<ClockRangeMhz>, Option<ClockRangeMhz>) {
        let pstate_count = (self.num_pstates as usize).min(NVAPI_MAX_GPU_PERF_PSTATES);
        let clock_count = (self.num_clocks as usize).min(NVAPI_MAX_GPU_PSTATE20_CLOCKS);

        let Some(p0) = self.p_states[..pstate_count]
            .iter()
            .find(|ps| ps.pstate_id == NVAPI_PSTATE_P0)
        else {
            return (None, None);
        };

        let mut core_range = None;
        let mut mem_range = None;

        for clk in &p0.clocks[..clock_count] {
            let min_khz = clk.frequency_delta_khz.value_range.min;
            let max_khz = clk.frequency_delta_khz.value_range.max;
            if min_khz == 0 && max_khz == 0 && !clk.is_editable() {
                continue;
            }
            let range_mhz = (min_khz / 1000, max_khz / 1000);
            match clk.domain_id {
                NVAPI_CLOCK_DOMAIN_GRAPHICS => core_range = Some(range_mhz),
                NVAPI_CLOCK_DOMAIN_MEMORY => mem_range = Some(range_mhz),
                _ => {}
            }
        }

        (core_range, mem_range)
    }

    /// Extract active P0 Core (`domain 0`) and Memory (`domain 4`) clock offsets in MHz.
    pub fn extract_p0_current_offsets_mhz(&self) -> GpuOcConfig {
        let pstate_count = (self.num_pstates as usize).min(NVAPI_MAX_GPU_PERF_PSTATES);
        let clock_count = (self.num_clocks as usize).min(NVAPI_MAX_GPU_PSTATE20_CLOCKS);

        let Some(p0) = self.p_states[..pstate_count]
            .iter()
            .find(|ps| ps.pstate_id == NVAPI_PSTATE_P0)
        else {
            return GpuOcConfig::stock();
        };

        let mut core_mhz = 0;
        let mut mem_mhz = 0;
        for clk in &p0.clocks[..clock_count] {
            match clk.domain_id {
                NVAPI_CLOCK_DOMAIN_GRAPHICS => core_mhz = clk.frequency_delta_khz.value / 1000,
                NVAPI_CLOCK_DOMAIN_MEMORY => mem_mhz = clk.frequency_delta_khz.value / 1000,
                _ => {}
            }
        }

        GpuOcConfig {
            core_offset_mhz: core_mhz,
            mem_offset_mhz: mem_mhz,
        }
    }
}

// --- Exact `#[repr(C)]` NVAPI Telemetry Structs ---

/// Individual GPU thermal sensor entry inside `NV_GPU_THERMAL_SETTINGS`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(non_camel_case_types)]
pub struct NV_GPU_THERMAL_SENSOR {
    pub controller: u32,
    pub default_min_temp: i32,
    pub default_max_temp: i32,
    /// Current sensor temperature in °C.
    pub current_temp: i32,
    /// `1` = GPU Core, `15` = All sensors.
    pub target: u32,
}

/// GPU thermal settings v2 (`0x0002_0044`, 68 bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(non_camel_case_types)]
pub struct NV_GPU_THERMAL_SETTINGS {
    pub version: u32,
    pub count: u32,
    pub sensor: [NV_GPU_THERMAL_SENSOR; NVAPI_MAX_THERMAL_SENSORS_PER_GPU],
}

pub const NV_GPU_THERMAL_SETTINGS_VER2: u32 = make_nvapi_version::<NV_GPU_THERMAL_SETTINGS>(2);

impl Default for NV_GPU_THERMAL_SETTINGS {
    fn default() -> Self {
        Self::new_v2()
    }
}

impl NV_GPU_THERMAL_SETTINGS {
    pub fn new_v2() -> Self {
        Self {
            version: NV_GPU_THERMAL_SETTINGS_VER2,
            count: 0,
            sensor: [NV_GPU_THERMAL_SENSOR::default(); NVAPI_MAX_THERMAL_SENSORS_PER_GPU],
        }
    }

    /// Return the GPU core die temperature in °C (rejecting bogus `<= 0` or `> 150` readings).
    pub fn gpu_core_temp_c(&self) -> Option<f32> {
        let count = (self.count as usize).min(NVAPI_MAX_THERMAL_SENSORS_PER_GPU);
        let preferred = self.sensor[..count]
            .iter()
            .find(|s| s.target == NVAPI_THERMAL_TARGET_GPU)
            .or_else(|| self.sensor[..count].first())?;

        if (1..=150).contains(&preferred.current_temp) {
            Some(preferred.current_temp as f32)
        } else {
            None
        }
    }
}

/// Single clock domain entry inside `NV_GPU_CLOCK_FREQUENCIES`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(non_camel_case_types)]
pub struct NV_GPU_CLOCK_DOMAIN {
    /// Bit 0 = `bIsPresent`, bits 1..31 = `reserved`.
    pub flags: u32,
    /// Frequency in kHz.
    pub frequency: u32,
}

impl NV_GPU_CLOCK_DOMAIN {
    #[inline]
    pub const fn is_present(&self) -> bool {
        (self.flags & 1) != 0
    }
}

/// GPU clock frequencies v2 (`0x0002_0108`, 264 bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(non_camel_case_types)]
pub struct NV_GPU_CLOCK_FREQUENCIES {
    pub version: u32,
    /// Bits 0..2 = `ClockType` (`0` = Current, `1` = Base, `2` = Boost), bits 2..32 = `reserved`.
    pub clock_type: u32,
    /// Indexed by domain ID: `[0]` = Graphics (Core), `[4]` = Memory.
    pub domain: [NV_GPU_CLOCK_DOMAIN; NVAPI_MAX_GPU_PUBLIC_CLOCKS],
}

pub const NV_GPU_CLOCK_FREQUENCIES_VER2: u32 = make_nvapi_version::<NV_GPU_CLOCK_FREQUENCIES>(2);

impl Default for NV_GPU_CLOCK_FREQUENCIES {
    fn default() -> Self {
        Self::new_v2(NVAPI_CLOCK_TYPE_CURRENT)
    }
}

impl NV_GPU_CLOCK_FREQUENCIES {
    pub fn new_v2(clock_type: u32) -> Self {
        Self {
            version: NV_GPU_CLOCK_FREQUENCIES_VER2,
            clock_type: clock_type & 0x3,
            domain: [NV_GPU_CLOCK_DOMAIN::default(); NVAPI_MAX_GPU_PUBLIC_CLOCKS],
        }
    }

    /// Graphics / Core clock frequency in MHz (`domain[0] / 1000`).
    pub fn core_clock_mhz(&self) -> Option<u32> {
        let entry = &self.domain[NVAPI_CLOCK_DOMAIN_GRAPHICS as usize];
        if entry.is_present() && entry.frequency > 0 {
            Some(entry.frequency / 1000)
        } else {
            None
        }
    }

    /// Memory clock frequency in MHz (`domain[4] / 1000`).
    pub fn mem_clock_mhz(&self) -> Option<u32> {
        let entry = &self.domain[NVAPI_CLOCK_DOMAIN_MEMORY as usize];
        if entry.is_present() && entry.frequency > 0 {
            Some(entry.frequency / 1000)
        } else {
            None
        }
    }
}

/// Individual utilization counter inside `NV_GPU_DYNAMIC_PSTATES_INFO_EX`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(non_camel_case_types)]
pub struct NV_GPU_DYNAMIC_PSTATE_UTILIZATION {
    /// Bit 0 = `bIsPresent`, bits 1..31 = `reserved`.
    pub flags: u32,
    /// Utilization percentage (`0..=100`).
    pub percentage: u32,
}

impl NV_GPU_DYNAMIC_PSTATE_UTILIZATION {
    #[inline]
    pub const fn is_present(&self) -> bool {
        (self.flags & 1) != 0
    }
}

/// Dynamic P-States utilization info (`NV_GPU_DYNAMIC_PSTATES_INFO_EX`, v1, 72 bytes, `0x0001_0048`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(non_camel_case_types)]
pub struct NV_GPU_DYNAMIC_PSTATES_INFO_EX {
    pub version: u32,
    /// Bit 0 = `bIsDynamicPstatesEnabled`.
    pub flags: u32,
    /// `[0]` = GPU Core, `[1]` = FrameBuffer (Memory), `[2]` = Video, `[3]` = Bus.
    pub utilization: [NV_GPU_DYNAMIC_PSTATE_UTILIZATION; NVAPI_MAX_GPU_UTILIZATIONS],
}

pub const NV_GPU_DYNAMIC_PSTATES_INFO_EX_VER1: u32 =
    make_nvapi_version::<NV_GPU_DYNAMIC_PSTATES_INFO_EX>(1);

impl Default for NV_GPU_DYNAMIC_PSTATES_INFO_EX {
    fn default() -> Self {
        Self::new_v1()
    }
}

impl NV_GPU_DYNAMIC_PSTATES_INFO_EX {
    pub fn new_v1() -> Self {
        Self {
            version: NV_GPU_DYNAMIC_PSTATES_INFO_EX_VER1,
            flags: 0,
            utilization: [NV_GPU_DYNAMIC_PSTATE_UTILIZATION::default(); NVAPI_MAX_GPU_UTILIZATIONS],
        }
    }

    /// GPU core utilization percentage (`0..=100`).
    pub fn core_utilization_percent(&self) -> Option<u8> {
        let entry = &self.utilization[0];
        if entry.is_present() {
            Some(entry.percentage.min(100) as u8)
        } else {
            None
        }
    }

    /// FrameBuffer / Memory controller utilization percentage (`0..=100`).
    pub fn mem_utilization_percent(&self) -> Option<u8> {
        let entry = &self.utilization[1];
        if entry.is_present() {
            Some(entry.percentage.min(100) as u8)
        } else {
            None
        }
    }
}

// --- Unit-Testable `NvApiBackend` Trait ---

/// Probed NVIDIA GPU metadata and raw driver-reported P0 offset ranges (in MHz).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NvApiProbeInfo {
    pub gpu_name: String,
    pub driver_core_range_mhz: Option<(i32, i32)>,
    pub driver_mem_range_mhz: Option<(i32, i32)>,
    pub supports_oc: bool,
}

/// Raw GPU telemetry sample returned by [`NvApiBackend::read_telemetry`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NvApiTelemetrySample {
    pub gpu_temp_c: Option<f32>,
    pub core_clock_mhz: Option<u32>,
    pub mem_clock_mhz: Option<u32>,
    pub core_utilization_percent: Option<u8>,
    pub mem_utilization_percent: Option<u8>,
    pub power_draw_watts: Option<f32>,
    pub current_offsets: GpuOcConfig,
    /// Set if the driver reported `NVAPI_GPU_NOT_POWERED` (Optimus D3cold).
    pub gpu_not_powered: bool,
}

/// Mockable transport boundary over NVIDIA `nvapi64.dll`.
///
/// Allows full cross-platform unit testing of clamping, confirmation rollback,
/// dirty-shutdown recovery, thermal auto-revert, and Optimus D3cold battery guarding.
pub trait NvApiBackend: Send + Sync {
    /// Returns `true` when `nvapi64.dll` loaded and at least one physical NVIDIA GPU is present.
    fn is_available(&self) -> bool;

    /// Probe GPU model name and driver-reported P0 offset bounds.
    fn probe(&self) -> CoreResult<NvApiProbeInfo>;

    /// Query live GPU telemetry (temperature, clocks, utilization, active offsets).
    fn read_telemetry(&self) -> CoreResult<NvApiTelemetrySample>;

    /// Apply P0 Core (`domain 0`) and Memory (`domain 4`) offsets with `numBaseVoltages == 0`.
    fn set_p0_offsets(&self, config: GpuOcConfig) -> CoreResult<()>;

    /// Hint whether the NVIDIA dGPU is known to be sleeping in Optimus D3cold.
    fn is_dgpu_sleeping(&self) -> bool {
        false
    }
}

/// Graceful no-op backend used on non-Windows hosts or laptops without an NVIDIA dGPU.
#[derive(Debug, Default)]
pub struct UnavailableNvApiBackend;

impl NvApiBackend for UnavailableNvApiBackend {
    fn is_available(&self) -> bool {
        false
    }

    fn probe(&self) -> CoreResult<NvApiProbeInfo> {
        Err(CoreError::HardwareUnavailable(
            "NVIDIA NVAPI (nvapi64.dll) is not available on this system".to_string(),
        ))
    }

    fn read_telemetry(&self) -> CoreResult<NvApiTelemetrySample> {
        Err(CoreError::HardwareUnavailable(
            "NVIDIA NVAPI (nvapi64.dll) is not available on this system".to_string(),
        ))
    }

    fn set_p0_offsets(&self, _config: GpuOcConfig) -> CoreResult<()> {
        Err(CoreError::HardwareUnavailable(
            "NVIDIA NVAPI (nvapi64.dll) is not available on this system".to_string(),
        ))
    }
}

/// Query Windows AC/DC power state (`true` = AC plugged in, `false` = DC battery, `None` = unknown).
pub fn query_system_ac_power() -> Option<bool> {
    #[cfg(windows)]
    {
        use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        let mut status = SYSTEM_POWER_STATUS::default();
        // SAFETY: `status` is a valid, stack-allocated `SYSTEM_POWER_STATUS` out-parameter.
        if unsafe { GetSystemPowerStatus(&mut status) }.is_ok() {
            match status.ACLineStatus {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            }
        } else {
            None
        }
    }

    #[cfg(not(windows))]
    {
        None
    }
}

// --- Windows Dynamic `nvapi64.dll` Loader (`LOAD_LIBRARY_SEARCH_SYSTEM32`) ---

#[cfg(windows)]
mod win_nvapi {
    use std::ffi::{c_char, c_void};
    use std::mem::transmute;
    use std::sync::Mutex;

    use gcommand_core::error::{CoreError, CoreResult};
    use gcommand_core::types::GpuOcConfig;
    use windows::core::{s, w};
    use windows::Win32::Foundation::{FreeLibrary, HMODULE};
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };

    use super::{
        NvApiBackend, NvApiProbeInfo, NvApiTelemetrySample, NVAPI_CLOCK_TYPE_CURRENT,
        NVAPI_GPU_NOT_POWERED, NVAPI_ID_ENUM_PHYSICAL_GPUS, NVAPI_ID_GPU_GET_ALL_CLOCK_FREQUENCIES,
        NVAPI_ID_GPU_GET_DYNAMIC_PSTATES_INFO_EX, NVAPI_ID_GPU_GET_FULL_NAME,
        NVAPI_ID_GPU_GET_PSTATES20, NVAPI_ID_GPU_GET_THERMAL_SETTINGS, NVAPI_ID_GPU_SET_PSTATES20,
        NVAPI_ID_INITIALIZE, NVAPI_ID_UNLOAD, NVAPI_MAX_PHYSICAL_GPUS, NVAPI_OK,
        NVAPI_SHORT_STRING_MAX, NVAPI_THERMAL_TARGET_ALL, NV_GPU_CLOCK_FREQUENCIES,
        NV_GPU_DYNAMIC_PSTATES_INFO_EX, NV_GPU_PERF_PSTATES20_INFO, NV_GPU_THERMAL_SETTINGS,
    };

    type NvPhysicalGpuHandle = *mut c_void;

    type FnQueryInterface = unsafe extern "C" fn(u32) -> *const c_void;
    type FnInitialize = unsafe extern "C" fn() -> i32;
    type FnUnload = unsafe extern "C" fn() -> i32;
    type FnEnumPhysicalGpus = unsafe extern "C" fn(*mut NvPhysicalGpuHandle, *mut u32) -> i32;
    type FnGpuGetFullName = unsafe extern "C" fn(NvPhysicalGpuHandle, *mut c_char) -> i32;
    type FnGpuGetThermalSettings =
        unsafe extern "C" fn(NvPhysicalGpuHandle, u32, *mut NV_GPU_THERMAL_SETTINGS) -> i32;
    type FnGpuGetAllClockFrequencies =
        unsafe extern "C" fn(NvPhysicalGpuHandle, *mut NV_GPU_CLOCK_FREQUENCIES) -> i32;
    type FnGpuGetDynamicPstatesInfoEx =
        unsafe extern "C" fn(NvPhysicalGpuHandle, *mut NV_GPU_DYNAMIC_PSTATES_INFO_EX) -> i32;
    type FnGpuGetPstates20 =
        unsafe extern "C" fn(NvPhysicalGpuHandle, *mut NV_GPU_PERF_PSTATES20_INFO) -> i32;
    type FnGpuSetPstates20 =
        unsafe extern "C" fn(NvPhysicalGpuHandle, *mut NV_GPU_PERF_PSTATES20_INFO) -> i32;

    struct NvApiRawState {
        module: HMODULE,
        primary_gpu: NvPhysicalGpuHandle,
        fn_unload: Option<FnUnload>,
        fn_get_full_name: Option<FnGpuGetFullName>,
        fn_get_thermal_settings: Option<FnGpuGetThermalSettings>,
        fn_get_all_clock_frequencies: Option<FnGpuGetAllClockFrequencies>,
        fn_get_dynamic_pstates_info_ex: Option<FnGpuGetDynamicPstatesInfoEx>,
        fn_get_pstates20: Option<FnGpuGetPstates20>,
        fn_set_pstates20: Option<FnGpuSetPstates20>,
    }

    // SAFETY: All NVAPI handles and function pointers are synchronized behind a `Mutex`
    // inside `WindowsNvApiBackend`, and NVAPI's thread-safe DLL functions may be invoked
    // from any thread once serialized.
    unsafe impl Send for NvApiRawState {}

    impl Drop for NvApiRawState {
        fn drop(&mut self) {
            if let Some(unload) = self.fn_unload {
                // SAFETY: `NvAPI_Initialize` succeeded before constructing `NvApiRawState`.
                let _ = unsafe { unload() };
            }
            // SAFETY: `self.module` is a valid handle returned by `LoadLibraryExW`.
            let _ = unsafe { FreeLibrary(self.module) };
        }
    }

    unsafe fn resolve_fn<F: Copy>(query: FnQueryInterface, id: u32) -> Option<F> {
        let ptr = query(id);
        if ptr.is_null() {
            None
        } else {
            // SAFETY: `ptr` is non-null and verified against `HARDWARE_SPEC.md` §3.3 signatures.
            Some(std::mem::transmute_copy::<*const c_void, F>(&ptr))
        }
    }

    /// Production Windows NVAPI backend dynamically loaded from `System32\nvapi64.dll`.
    pub struct WindowsNvApiBackend {
        inner: Mutex<NvApiRawState>,
    }

    impl WindowsNvApiBackend {
        /// Dynamically load `nvapi64.dll` exclusively from `System32`, initialize NVAPI,
        /// and acquire the primary physical NVIDIA GPU handle.
        pub fn try_load() -> CoreResult<Self> {
            // SAFETY: Loads NVIDIA's signed `nvapi64.dll` strictly from `System32` to block DLL hijacking.
            let module =
                unsafe { LoadLibraryExW(w!("nvapi64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
                    .map_err(|e| {
                        CoreError::HardwareUnavailable(format!(
                            "failed to load System32\\nvapi64.dll: {e}"
                        ))
                    })?;

            let query_sym = unsafe { GetProcAddress(module, s!("nvapi_QueryInterface")) };
            let Some(query_raw) = query_sym else {
                unsafe {
                    let _ = FreeLibrary(module);
                }
                return Err(CoreError::NvapiError(
                    "nvapi64.dll missing export nvapi_QueryInterface".to_string(),
                ));
            };

            // SAFETY: `nvapi_QueryInterface` has signature `extern "C" fn(u32) -> *const c_void`.
            let query: FnQueryInterface = unsafe { transmute(query_raw) };

            let Some(fn_init): Option<FnInitialize> =
                (unsafe { resolve_fn(query, NVAPI_ID_INITIALIZE) })
            else {
                unsafe {
                    let _ = FreeLibrary(module);
                }
                return Err(CoreError::NvapiError(
                    "failed to resolve NvAPI_Initialize (0x0150E828)".to_string(),
                ));
            };

            let init_status = unsafe { fn_init() };
            if init_status != NVAPI_OK {
                unsafe {
                    let _ = FreeLibrary(module);
                }
                return Err(CoreError::NvapiError(format!(
                    "NvAPI_Initialize failed with status {init_status}"
                )));
            }

            let fn_unload: Option<FnUnload> = unsafe { resolve_fn(query, NVAPI_ID_UNLOAD) };
            let Some(fn_enum): Option<FnEnumPhysicalGpus> =
                (unsafe { resolve_fn(query, NVAPI_ID_ENUM_PHYSICAL_GPUS) })
            else {
                if let Some(unload) = fn_unload {
                    unsafe {
                        let _ = unload();
                    }
                }
                unsafe {
                    let _ = FreeLibrary(module);
                }
                return Err(CoreError::NvapiError(
                    "failed to resolve NvAPI_EnumPhysicalGPUs (0xE5AC921F)".to_string(),
                ));
            };

            let mut handles: [NvPhysicalGpuHandle; NVAPI_MAX_PHYSICAL_GPUS] =
                [std::ptr::null_mut(); NVAPI_MAX_PHYSICAL_GPUS];
            let mut count: u32 = 0;
            let enum_status = unsafe { fn_enum(handles.as_mut_ptr(), &mut count) };
            if enum_status != NVAPI_OK || count == 0 || handles[0].is_null() {
                if let Some(unload) = fn_unload {
                    unsafe {
                        let _ = unload();
                    }
                }
                unsafe {
                    let _ = FreeLibrary(module);
                }
                return Err(CoreError::HardwareUnavailable(format!(
                    "no physical NVIDIA GPU found (NvAPI_EnumPhysicalGPUs status={enum_status}, count={count})"
                )));
            }

            let state = NvApiRawState {
                module,
                primary_gpu: handles[0],
                fn_unload,
                fn_get_full_name: unsafe { resolve_fn(query, NVAPI_ID_GPU_GET_FULL_NAME) },
                fn_get_thermal_settings: unsafe {
                    resolve_fn(query, NVAPI_ID_GPU_GET_THERMAL_SETTINGS)
                },
                fn_get_all_clock_frequencies: unsafe {
                    resolve_fn(query, NVAPI_ID_GPU_GET_ALL_CLOCK_FREQUENCIES)
                },
                fn_get_dynamic_pstates_info_ex: unsafe {
                    resolve_fn(query, NVAPI_ID_GPU_GET_DYNAMIC_PSTATES_INFO_EX)
                },
                fn_get_pstates20: unsafe { resolve_fn(query, NVAPI_ID_GPU_GET_PSTATES20) },
                fn_set_pstates20: unsafe { resolve_fn(query, NVAPI_ID_GPU_SET_PSTATES20) },
            };

            Ok(Self {
                inner: Mutex::new(state),
            })
        }
    }

    impl NvApiBackend for WindowsNvApiBackend {
        fn is_available(&self) -> bool {
            true
        }

        fn probe(&self) -> CoreResult<NvApiProbeInfo> {
            let guard = self
                .inner
                .lock()
                .map_err(|_| CoreError::Internal("NVAPI mutex poisoned".to_string()))?;

            let gpu_name = if let Some(get_name) = guard.fn_get_full_name {
                let mut buf = [0u8; NVAPI_SHORT_STRING_MAX];
                let status =
                    unsafe { get_name(guard.primary_gpu, buf.as_mut_ptr() as *mut c_char) };
                if status == NVAPI_OK {
                    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                    String::from_utf8_lossy(&buf[..end]).trim().to_string()
                } else {
                    "NVIDIA GeForce GPU".to_string()
                }
            } else {
                "NVIDIA GeForce GPU".to_string()
            };

            let mut driver_core_range_mhz = None;
            let mut driver_mem_range_mhz = None;
            let mut supports_oc = false;

            if let Some(get_pstates) = guard.fn_get_pstates20 {
                let mut pstates = NV_GPU_PERF_PSTATES20_INFO::new_v2();
                let status = unsafe { get_pstates(guard.primary_gpu, &mut pstates) };
                if status == NVAPI_OK {
                    let (core_r, mem_r) = pstates.extract_p0_limits_mhz();
                    driver_core_range_mhz = core_r;
                    driver_mem_range_mhz = mem_r;
                    supports_oc = guard.fn_set_pstates20.is_some()
                        && (pstates.is_editable()
                            || driver_core_range_mhz.is_some()
                            || driver_mem_range_mhz.is_some());
                }
            }

            Ok(NvApiProbeInfo {
                gpu_name,
                driver_core_range_mhz,
                driver_mem_range_mhz,
                supports_oc,
            })
        }

        fn read_telemetry(&self) -> CoreResult<NvApiTelemetrySample> {
            let guard = self
                .inner
                .lock()
                .map_err(|_| CoreError::Internal("NVAPI mutex poisoned".to_string()))?;

            let mut sample = NvApiTelemetrySample::default();

            if let Some(get_thermal) = guard.fn_get_thermal_settings {
                let mut thermal = NV_GPU_THERMAL_SETTINGS::new_v2();
                let status = unsafe {
                    get_thermal(guard.primary_gpu, NVAPI_THERMAL_TARGET_ALL, &mut thermal)
                };
                if status == NVAPI_GPU_NOT_POWERED {
                    sample.gpu_not_powered = true;
                    return Ok(sample);
                }
                if status == NVAPI_OK {
                    sample.gpu_temp_c = thermal.gpu_core_temp_c();
                }
            }

            if let Some(get_clocks) = guard.fn_get_all_clock_frequencies {
                let mut clocks = NV_GPU_CLOCK_FREQUENCIES::new_v2(NVAPI_CLOCK_TYPE_CURRENT);
                let status = unsafe { get_clocks(guard.primary_gpu, &mut clocks) };
                if status == NVAPI_GPU_NOT_POWERED {
                    sample.gpu_not_powered = true;
                    return Ok(sample);
                }
                if status == NVAPI_OK {
                    sample.core_clock_mhz = clocks.core_clock_mhz();
                    sample.mem_clock_mhz = clocks.mem_clock_mhz();
                }
            }

            if let Some(get_dyn) = guard.fn_get_dynamic_pstates_info_ex {
                let mut dyn_info = NV_GPU_DYNAMIC_PSTATES_INFO_EX::new_v1();
                let status = unsafe { get_dyn(guard.primary_gpu, &mut dyn_info) };
                if status == NVAPI_OK {
                    sample.core_utilization_percent = dyn_info.core_utilization_percent();
                    sample.mem_utilization_percent = dyn_info.mem_utilization_percent();
                }
            }

            if let Some(get_pstates) = guard.fn_get_pstates20 {
                let mut pstates = NV_GPU_PERF_PSTATES20_INFO::new_v2();
                let status = unsafe { get_pstates(guard.primary_gpu, &mut pstates) };
                if status == NVAPI_OK {
                    sample.current_offsets = pstates.extract_p0_current_offsets_mhz();
                }
            }

            Ok(sample)
        }

        fn set_p0_offsets(&self, config: GpuOcConfig) -> CoreResult<()> {
            let guard = self
                .inner
                .lock()
                .map_err(|_| CoreError::Internal("NVAPI mutex poisoned".to_string()))?;

            let Some(set_pstates) = guard.fn_set_pstates20 else {
                return Err(CoreError::UnsupportedFeature(
                    "NvAPI_GPU_SetPstates20 is not exported by this NVIDIA driver".to_string(),
                ));
            };

            let mut payload = NV_GPU_PERF_PSTATES20_INFO::for_p0_clock_offsets(config);
            payload.validate_voltage_safety()?;

            let status = unsafe { set_pstates(guard.primary_gpu, &mut payload) };
            if status != NVAPI_OK {
                return Err(CoreError::NvapiError(format!(
                    "NvAPI_GPU_SetPstates20 failed with status {status}"
                )));
            }

            Ok(())
        }
    }
}

#[cfg(windows)]
pub use win_nvapi::WindowsNvApiBackend;

/// Detect and return the platform's default [`NvApiBackend`].
///
/// On Windows, loads `System32\nvapi64.dll` via `LOAD_LIBRARY_SEARCH_SYSTEM32` and gracefully
/// falls back to [`UnavailableNvApiBackend`] if no NVIDIA GPU or driver is present.
pub fn detect_nvapi_backend() -> Box<dyn NvApiBackend> {
    #[cfg(windows)]
    {
        match WindowsNvApiBackend::try_load() {
            Ok(backend) => Box::new(backend),
            Err(_) => Box::new(UnavailableNvApiBackend),
        }
    }
    #[cfg(not(windows))]
    {
        Box::new(UnavailableNvApiBackend)
    }
}
