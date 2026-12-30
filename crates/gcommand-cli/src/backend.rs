//! Live hardware backend composition (`WmiThermalController` + `HidRgbController` +
//! `SystemOverclockController` + `ToolhelpGameWatcher`) with graceful per-subsystem fallback.

use gcommand_core::{
    BiosOcStatus, GameWatcher, HardwareBackend, OverclockController, RgbController,
    ThermalController,
};
use gcommand_oc::{query_system_ac_power, BiosProbeInput, SystemOverclockController};
use gcommand_profiles::ToolhelpGameWatcher;
use gcommand_rgb::{open_rgb_controller, HidRgbController, NullHidTransport};
use gcommand_wmi::WmiThermalController;

/// Live platform hardware backend composing all four G-Command hardware crates.
///
/// If an individual subsystem is unavailable (e.g., non-Dell PC without AWCC WMI,
/// base single-color EC keyboard without USB HID RGB, or laptop without NVIDIA dGPU),
/// that subsystem degrades gracefully without breaking the remaining subsystems.
pub struct LiveHardwareBackend {
    thermal: WmiThermalController,
    rgb: Box<dyn RgbController>,
    overclock: SystemOverclockController,
    watcher: ToolhelpGameWatcher,
    device_model: String,
    bios_version: String,
    init_notes: Vec<String>,
}

impl LiveHardwareBackend {
    /// Detect and initialize all live hardware subsystems with graceful per-subsystem fallback.
    pub fn detect() -> Self {
        let mut init_notes = Vec::new();

        #[cfg(windows)]
        let thermal = match WmiThermalController::new() {
            Ok(ctrl) => ctrl,
            Err(err) => {
                init_notes.push(format!(
                    "WMI thermal subsystem unavailable ({err}); falling back to stub."
                ));
                WmiThermalController::new_stub()
            }
        };

        #[cfg(not(windows))]
        let thermal = {
            init_notes.push(
                "Non-Windows host detected: live WMI/HID/NVAPI backends are stubbed (pass --mock for Dell G15 5530 simulation)."
                    .to_string(),
            );
            WmiThermalController::new_stub()
        };

        let device_model = thermal.device_model();
        let bios_version = thermal.bios_version();

        let rgb: Box<dyn RgbController> = match open_rgb_controller(&device_model) {
            Ok(ctrl) => ctrl,
            Err(err) => {
                init_notes.push(format!(
                    "USB HID RGB subsystem unavailable ({err}); falling back to NullHidTransport."
                ));
                Box::new(HidRgbController::new(NullHidTransport, &device_model))
            }
        };

        let thermal_caps = thermal.probe_capabilities().unwrap_or_default();
        let tcc = thermal.get_tcc_config().unwrap_or_default();
        let memory_oc = thermal.get_memory_oc_status().unwrap_or_default();
        let wmi_bios_report = thermal.get_bios_oc_report().ok();
        let (dcim_sysman_available, dcim_overclock_enabled) = match wmi_bios_report {
            Some(rep) => (
                rep.dcim_sysman_available,
                match rep.status {
                    BiosOcStatus::Enabled => Some(true),
                    BiosOcStatus::LockedInBios => Some(false),
                    BiosOcStatus::Unsupported | BiosOcStatus::Unknown => None,
                },
            ),
            None => (false, None),
        };

        let bios_input = BiosProbeInput {
            device_model: device_model.clone(),
            bios_version: bios_version.clone(),
            tcc,
            memory_oc,
            supports_g_mode: thermal_caps.supports_g_mode,
            dcim_sysman_available,
            dcim_overclock_enabled,
        };

        let overclock = SystemOverclockController::detect(bios_input);
        let watcher = ToolhelpGameWatcher::new();

        Self {
            thermal,
            rgb,
            overclock,
            watcher,
            device_model,
            bios_version,
            init_notes,
        }
    }

    /// Diagnostic notes collected during subsystem initialization / fallback.
    pub fn init_notes(&self) -> &[String] {
        &self.init_notes
    }
}

impl HardwareBackend for LiveHardwareBackend {
    fn is_mock(&self) -> bool {
        false
    }

    fn device_model(&self) -> String {
        self.device_model.clone()
    }

    fn bios_version(&self) -> String {
        self.bios_version.clone()
    }

    fn is_on_ac_power(&self) -> bool {
        query_system_ac_power().unwrap_or(true)
    }

    fn thermal(&self) -> &dyn ThermalController {
        &self.thermal
    }

    fn rgb(&self) -> &dyn RgbController {
        self.rgb.as_ref()
    }

    fn overclock(&self) -> &dyn OverclockController {
        &self.overclock
    }

    fn game_watcher(&self) -> &dyn GameWatcher {
        &self.watcher
    }
}
