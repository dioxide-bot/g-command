//! Windows Power Plan (`PowrProf.dll`) and `PERFBOOSTMODE` CPU boost controller.
//!
//! Uses Microsoft's signed inbox `PowrProf.dll` (`PowerGetActiveScheme`,
//! `PowerWriteACValueIndex`, `PowerSetActiveScheme`, `PowerDuplicateScheme`) — 100%
//! Vanguard & VAC safe.
//!
//! Works reliably on Modern Standby (`S0ix`) Dell G15/G16 laptops where Windows hides the
//! High/Ultimate Performance power schemes by updating `PERFBOOSTMODE`
//! (`{be337238-0d82-4146-a960-4f3749d470c7}`) under Processor Power Settings
//! (`{54533251-82be-4824-96c1-47b60b740d00}`) directly on the active power scheme.

use gcommand_core::error::{CoreError, CoreResult};
use gcommand_core::types::{PowerBoostMode, PowerPlanPreset};

/// Parsed RFC 4122 / Win32 `GUID` components for cross-platform validation & conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WinGuidParts {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

impl WinGuidParts {
    /// Parse a canonical `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx` GUID string (with or without `{}`).
    pub fn parse(s: &str) -> CoreResult<Self> {
        let trimmed = s.trim().trim_start_matches('{').trim_end_matches('}');
        let parts: Vec<&str> = trimmed.split('-').collect();
        if parts.len() != 5
            || parts[0].len() != 8
            || parts[1].len() != 4
            || parts[2].len() != 4
            || parts[3].len() != 4
            || parts[4].len() != 12
        {
            return Err(CoreError::InvalidInput(format!("invalid GUID string: {s}")));
        }

        let data1 = u32::from_str_radix(parts[0], 16)
            .map_err(|_| CoreError::InvalidInput(format!("invalid GUID data1: {s}")))?;
        let data2 = u16::from_str_radix(parts[1], 16)
            .map_err(|_| CoreError::InvalidInput(format!("invalid GUID data2: {s}")))?;
        let data3 = u16::from_str_radix(parts[2], 16)
            .map_err(|_| CoreError::InvalidInput(format!("invalid GUID data3: {s}")))?;

        let tail = format!("{}{}", parts[3], parts[4]);
        let mut data4 = [0u8; 8];
        for (idx, slot) in data4.iter_mut().enumerate() {
            let start = idx * 2;
            *slot = u8::from_str_radix(&tail[start..start + 2], 16)
                .map_err(|_| CoreError::InvalidInput(format!("invalid GUID data4: {s}")))?;
        }

        Ok(Self {
            data1,
            data2,
            data3,
            data4,
        })
    }

    /// Format as lowercase hyphenated canonical GUID string (without braces).
    pub fn to_canonical_string(self) -> String {
        format!(
            "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            self.data1,
            self.data2,
            self.data3,
            self.data4[0],
            self.data4[1],
            self.data4[2],
            self.data4[3],
            self.data4[4],
            self.data4[5],
            self.data4[6],
            self.data4[7],
        )
    }

    /// Map a known Windows Power Scheme GUID back to [`PowerPlanPreset`].
    pub fn to_power_plan_preset(self) -> Option<PowerPlanPreset> {
        let canonical = self.to_canonical_string();
        match canonical.as_str() {
            PowerPlanPreset::GUID_POWER_SAVER => Some(PowerPlanPreset::PowerSaver),
            PowerPlanPreset::GUID_BALANCED => Some(PowerPlanPreset::Balanced),
            PowerPlanPreset::GUID_HIGH_PERFORMANCE => Some(PowerPlanPreset::HighPerformance),
            PowerPlanPreset::GUID_ULTIMATE_PERFORMANCE => {
                Some(PowerPlanPreset::UltimatePerformance)
            }
            _ => None,
        }
    }
}

/// Verified GUID constants from `docs/HARDWARE_SPEC.md` §3.4.
pub const GUID_PROCESSOR_SETTINGS_SUBGROUP: WinGuidParts = WinGuidParts {
    data1: 0x5453_3251,
    data2: 0x82be,
    data3: 0x4824,
    data4: [0x96, 0xc1, 0x47, 0xb6, 0x0b, 0x74, 0x0d, 0x00],
};

/// Verified `PERFBOOSTMODE` setting GUID (`{be337238-0d82-4146-a960-4f3749d470c7}`).
pub const GUID_PERFBOOSTMODE: WinGuidParts = WinGuidParts {
    data1: 0xbe33_7238,
    data2: 0x0d82,
    data3: 0x4146,
    data4: [0xa9, 0x60, 0x4f, 0x37, 0x49, 0xd4, 0x70, 0xc7],
};

/// Map a [`PowerPlanPreset`] to its corresponding [`WinGuidParts`].
pub fn power_plan_guid(plan: PowerPlanPreset) -> WinGuidParts {
    match plan {
        PowerPlanPreset::PowerSaver => WinGuidParts {
            data1: 0xa184_1308,
            data2: 0x3541,
            data3: 0x4fab,
            data4: [0xbc, 0x81, 0xf7, 0x15, 0x56, 0xf2, 0x0b, 0x4a],
        },
        PowerPlanPreset::Balanced => WinGuidParts {
            data1: 0x381b_4222,
            data2: 0xf694,
            data3: 0x41f0,
            data4: [0x96, 0x85, 0xff, 0x5b, 0xb2, 0x60, 0xdf, 0x2e],
        },
        PowerPlanPreset::HighPerformance => WinGuidParts {
            data1: 0x8c5e_7fda,
            data2: 0xe8bf,
            data3: 0x4a96,
            data4: [0x9a, 0x85, 0xa6, 0xe2, 0x3a, 0x8c, 0x63, 0x5c],
        },
        PowerPlanPreset::UltimatePerformance => WinGuidParts {
            data1: 0xe9a4_2b02,
            data2: 0xd5df,
            data3: 0x448d,
            data4: [0xaa, 0x00, 0x03, 0xf1, 0x47, 0x49, 0xeb, 0x61],
        },
    }
}

/// Recommended `PERFBOOSTMODE` fallback when Modern Standby (`S0ix`) hides non-Balanced plans.
pub const fn fallback_boost_mode_for_plan(plan: PowerPlanPreset) -> PowerBoostMode {
    match plan {
        PowerPlanPreset::PowerSaver => PowerBoostMode::Disabled,
        PowerPlanPreset::Balanced => PowerBoostMode::EfficientAggressive,
        PowerPlanPreset::HighPerformance | PowerPlanPreset::UltimatePerformance => {
            PowerBoostMode::Aggressive
        }
    }
}

/// Unit-testable backend trait for Windows Power Plan & CPU Boost (`PERFBOOSTMODE`) control.
pub trait PowerBackend: Send + Sync {
    /// Read the active Windows Power Scheme preset.
    fn get_power_plan(&self) -> CoreResult<PowerPlanPreset>;

    /// Activate the requested Windows Power Scheme (gracefully handling Modern Standby S0ix).
    fn set_power_plan(&self, plan: PowerPlanPreset) -> CoreResult<()>;

    /// Read the current AC `PERFBOOSTMODE` value on the active power scheme.
    fn get_cpu_boost_mode(&self) -> CoreResult<PowerBoostMode>;

    /// Write AC `PERFBOOSTMODE` on the active power scheme and commit via `PowerSetActiveScheme`.
    fn set_cpu_boost_mode(&self, mode: PowerBoostMode) -> CoreResult<()>;
}

/// Graceful fallback backend used on non-Windows platforms.
#[derive(Debug, Default)]
pub struct UnavailablePowerBackend;

impl PowerBackend for UnavailablePowerBackend {
    fn get_power_plan(&self) -> CoreResult<PowerPlanPreset> {
        Err(CoreError::UnsupportedFeature(
            "Windows PowrProf power plans are only supported on Windows".to_string(),
        ))
    }

    fn set_power_plan(&self, _plan: PowerPlanPreset) -> CoreResult<()> {
        Err(CoreError::UnsupportedFeature(
            "Windows PowrProf power plans are only supported on Windows".to_string(),
        ))
    }

    fn get_cpu_boost_mode(&self) -> CoreResult<PowerBoostMode> {
        Err(CoreError::UnsupportedFeature(
            "Windows PERFBOOSTMODE is only supported on Windows".to_string(),
        ))
    }

    fn set_cpu_boost_mode(&self, _mode: PowerBoostMode) -> CoreResult<()> {
        Err(CoreError::UnsupportedFeature(
            "Windows PERFBOOSTMODE is only supported on Windows".to_string(),
        ))
    }
}

// --- Windows `PowrProf.dll` Implementation ---

#[cfg(windows)]
mod win_power {
    use gcommand_core::error::{CoreError, CoreResult};
    use gcommand_core::types::{PowerBoostMode, PowerPlanPreset};
    use windows::core::GUID;
    use windows::Win32::Foundation::{LocalFree, ERROR_SUCCESS, HLOCAL, WIN32_ERROR};
    use windows::Win32::System::Power::{
        PowerDuplicateScheme, PowerGetActiveScheme, PowerReadACValueIndex, PowerSetActiveScheme,
        PowerWriteACValueIndex,
    };

    use super::{
        fallback_boost_mode_for_plan, power_plan_guid, PowerBackend, WinGuidParts,
        GUID_PERFBOOSTMODE, GUID_PROCESSOR_SETTINGS_SUBGROUP,
    };

    fn to_win_guid(parts: WinGuidParts) -> GUID {
        GUID::from_values(parts.data1, parts.data2, parts.data3, parts.data4)
    }

    fn from_win_guid(guid: GUID) -> WinGuidParts {
        WinGuidParts {
            data1: guid.data1,
            data2: guid.data2,
            data3: guid.data3,
            data4: guid.data4,
        }
    }

    /// Reads the currently active Windows power scheme GUID and frees the OS buffer safely.
    fn get_active_scheme_guid() -> CoreResult<GUID> {
        let mut active_ptr: *mut GUID = std::ptr::null_mut();
        // SAFETY: `PowerGetActiveScheme` allocates a `GUID` via `LocalAlloc` and writes its pointer.
        let status = unsafe { PowerGetActiveScheme(None, &mut active_ptr) };
        if status != ERROR_SUCCESS || active_ptr.is_null() {
            return Err(CoreError::PowerError(format!(
                "PowerGetActiveScheme failed (Win32 error {})",
                status.0
            )));
        }

        // SAFETY: `active_ptr` is non-null and initialized by `PowerGetActiveScheme`.
        let guid = unsafe { *active_ptr };
        // SAFETY: `active_ptr` must be released with `LocalFree`.
        let _ = unsafe { LocalFree(HLOCAL(active_ptr as *mut _)) };
        Ok(guid)
    }

    fn write_ac_boost_on_scheme(scheme: &GUID, mode: PowerBoostMode) -> CoreResult<()> {
        let subgroup = to_win_guid(GUID_PROCESSOR_SETTINGS_SUBGROUP);
        let setting = to_win_guid(GUID_PERFBOOSTMODE);

        // SAFETY: All GUID pointers are valid stack references; `PowerWriteACValueIndex` updates the scheme.
        let write_err = unsafe {
            PowerWriteACValueIndex(
                None,
                scheme,
                Some(&subgroup as *const GUID),
                Some(&setting as *const GUID),
                mode.to_index(),
            )
        };
        if write_err != ERROR_SUCCESS {
            return Err(CoreError::PowerError(format!(
                "PowerWriteACValueIndex(PERFBOOSTMODE={}) failed (Win32 error {})",
                mode.to_index(),
                write_err.0
            )));
        }

        // Re-apply active scheme so the Windows power manager commits the updated AC value immediately.
        let apply_err: WIN32_ERROR = unsafe { PowerSetActiveScheme(None, Some(scheme)) };
        if apply_err != ERROR_SUCCESS {
            return Err(CoreError::PowerError(format!(
                "PowerSetActiveScheme commit after PERFBOOSTMODE failed (Win32 error {})",
                apply_err.0
            )));
        }

        Ok(())
    }

    /// Production Windows `PowrProf.dll` backend.
    #[derive(Debug, Default)]
    pub struct WindowsPowerBackend;

    impl WindowsPowerBackend {
        pub fn new() -> Self {
            Self
        }
    }

    impl PowerBackend for WindowsPowerBackend {
        fn get_power_plan(&self) -> CoreResult<PowerPlanPreset> {
            let active = get_active_scheme_guid()?;
            let parts = from_win_guid(active);
            // Modern Standby (S0ix) OEM plans typically extend Balanced.
            Ok(parts
                .to_power_plan_preset()
                .unwrap_or(PowerPlanPreset::Balanced))
        }

        fn set_power_plan(&self, plan: PowerPlanPreset) -> CoreResult<()> {
            let target = to_win_guid(power_plan_guid(plan));

            // 1. Direct scheme activation.
            let status = unsafe { PowerSetActiveScheme(None, Some(&target)) };
            if status == ERROR_SUCCESS {
                return Ok(());
            }

            // 2. For Ultimate Performance, try duplicating the template GUID first if hidden.
            if plan == PowerPlanPreset::UltimatePerformance {
                let mut dup_ptr: *mut GUID = std::ptr::null_mut();
                let dup_status = unsafe { PowerDuplicateScheme(None, &target, &mut dup_ptr) };
                if dup_status == ERROR_SUCCESS && !dup_ptr.is_null() {
                    let dup_guid = unsafe { *dup_ptr };
                    let _ = unsafe { LocalFree(HLOCAL(dup_ptr as *mut _)) };
                    let act_status = unsafe { PowerSetActiveScheme(None, Some(&dup_guid)) };
                    if act_status == ERROR_SUCCESS {
                        return Ok(());
                    }
                }
            }

            // 3. Modern Standby (S0ix) graceful fallback: Dell G15/G16 S0ix laptops often hide
            //    High/Ultimate Performance schemes and control performance via PERFBOOSTMODE on
            //    the active Balanced scheme.
            let active = get_active_scheme_guid()?;
            write_ac_boost_on_scheme(&active, fallback_boost_mode_for_plan(plan))
        }

        fn get_cpu_boost_mode(&self) -> CoreResult<PowerBoostMode> {
            let active = get_active_scheme_guid()?;
            let subgroup = to_win_guid(GUID_PROCESSOR_SETTINGS_SUBGROUP);
            let setting = to_win_guid(GUID_PERFBOOSTMODE);
            let mut value: u32 = 0;

            let status = unsafe {
                PowerReadACValueIndex(
                    None,
                    Some(&active),
                    Some(&subgroup),
                    Some(&setting),
                    &mut value,
                )
            };
            if status != ERROR_SUCCESS {
                return Err(CoreError::PowerError(format!(
                    "PowerReadACValueIndex(PERFBOOSTMODE) failed (Win32 error {})",
                    status.0
                )));
            }

            PowerBoostMode::from_index(value).ok_or_else(|| {
                CoreError::PowerError(format!("unknown PERFBOOSTMODE index {value}"))
            })
        }

        fn set_cpu_boost_mode(&self, mode: PowerBoostMode) -> CoreResult<()> {
            let active = get_active_scheme_guid()?;
            write_ac_boost_on_scheme(&active, mode)
        }
    }
}

#[cfg(windows)]
pub use win_power::WindowsPowerBackend;

/// Detect and return the platform's default [`PowerBackend`].
pub fn detect_power_backend() -> Box<dyn PowerBackend> {
    #[cfg(windows)]
    {
        Box::new(WindowsPowerBackend::new())
    }
    #[cfg(not(windows))]
    {
        Box::new(UnavailablePowerBackend)
    }
}
