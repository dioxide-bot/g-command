//! Hard safety clamps, thermal emergency guard, 15-second OC confirmation watchdog,
//! AWCC conflict registries, and dirty-shutdown lockfile recovery.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};
use crate::types::{current_timestamp_ms, GpuOcConfig, GpuOcLimits, OcPendingState};

// --- Hard App-Level Safety Clamps ---

/// Hard lower bound for NVIDIA GPU core clock offset (MHz).
pub const GPU_CORE_OFFSET_MIN_MHZ: i32 = -300;
/// Hard upper bound for NVIDIA GPU core clock offset (MHz).
pub const GPU_CORE_OFFSET_MAX_MHZ: i32 = 200;

/// Hard lower bound for NVIDIA GPU memory clock offset (MHz).
pub const GPU_MEM_OFFSET_MIN_MHZ: i32 = -500;
/// Hard upper bound for NVIDIA GPU memory clock offset (MHz).
pub const GPU_MEM_OFFSET_MAX_MHZ: i32 = 600;

/// Hard lower bound for CPU TCC Activation Offset (°C).
pub const TCC_OFFSET_MIN_C: u8 = 0;
/// Hard upper bound for CPU TCC Activation Offset (°C).
pub const TCC_OFFSET_MAX_C: u8 = 15;

/// Hard lower bound for manual fan boost percentage.
pub const FAN_BOOST_MIN_PERCENT: u8 = 0;
/// Hard upper bound for manual fan boost percentage.
pub const FAN_BOOST_MAX_PERCENT: u8 = 100;

/// Hard bounds for logical RGB brightness (`0..=100`).
pub const RGB_BRIGHTNESS_MIN: u8 = 0;
pub const RGB_BRIGHTNESS_MAX: u8 = 100;

/// Hard bounds for RGB animation speed (`1..=10`).
pub const RGB_SPEED_MIN: u8 = 1;
pub const RGB_SPEED_MAX: u8 = 10;

/// Valid WMI temperature sensor bounds (`0` and `> 150` are rejected per `HARDWARE_SPEC.md` §1.3).
pub const WMI_SENSOR_TEMP_MIN_VALID_C: u32 = 1;
pub const WMI_SENSOR_TEMP_MAX_VALID_C: u32 = 150;

/// WMI firmware error sentinels (`-1` and `-2` signed).
pub const WMI_ARGR_ERROR_MINUS_ONE: u32 = 0xFFFF_FFFF;
pub const WMI_ARGR_ERROR_MINUS_TWO: u32 = 0xFFFF_FFFE;

/// Minimum cooldown between write commands sent to the Dell Embedded Controller over WMI.
pub const WMI_WRITE_COOLDOWN_MS: u64 = 250;

/// Duration (in seconds) before an unconfirmed GPU OC change automatically rolls back.
pub const OC_CONFIRM_TIMEOUT_SECS: u64 = 15;

/// Default GPU thermal emergency auto-revert threshold (°C).
pub const THERMAL_GUARD_DEFAULT_GPU_C: u8 = 87;
/// Default CPU thermal emergency auto-revert threshold (°C).
pub const THERMAL_GUARD_DEFAULT_CPU_C: u8 = 98;
/// Default sustained over-temperature duration before thermal emergency revert (seconds).
pub const THERMAL_GUARD_DEFAULT_DURATION_SECS: u64 = 10;

/// Allowed user-configurable range for thermal guard GPU threshold (°C).
pub const THERMAL_GUARD_GPU_MIN_C: u8 = 75;
pub const THERMAL_GUARD_GPU_MAX_C: u8 = 92;

/// Allowed user-configurable range for thermal guard CPU threshold (°C).
pub const THERMAL_GUARD_CPU_MIN_C: u8 = 85;
pub const THERMAL_GUARD_CPU_MAX_C: u8 = 102;

/// Known Dell AWCC 5.x/6.x Windows service names that conflict with G-Command.
pub const AWCC_SERVICE_NAMES: &[&str] = &[
    "AWCCService",
    "DellTechHub",
    "DellClientManagementService",
    "AlienwareClientManagement",
    "SupportAssistAgent",
];

/// Known Dell AWCC 5.x/6.x background processes that contend over WMI and USB HID.
pub const AWCC_PROCESS_NAMES: &[&str] = &[
    "AWCC.exe",
    "AWCC.Background.Server.exe",
    "AlienFXSubAgent.exe",
    "AWCC.SCSubAgent.exe",
    "AWCC.UCSubAgent.exe",
];

/// Compute effective GPU OC limits by intersecting driver-reported ranges with hard app clamps.
pub fn effective_gpu_limits(
    driver_core: Option<(i32, i32)>,
    driver_mem: Option<(i32, i32)>,
) -> GpuOcLimits {
    let (core_min, core_max, d_core_min, d_core_max) = match driver_core {
        Some((d_min, d_max)) => {
            let (lo, hi) = if d_min <= d_max {
                (d_min, d_max)
            } else {
                (d_max, d_min)
            };
            (
                lo.clamp(GPU_CORE_OFFSET_MIN_MHZ, 0),
                hi.clamp(0, GPU_CORE_OFFSET_MAX_MHZ),
                Some(lo),
                Some(hi),
            )
        }
        None => (GPU_CORE_OFFSET_MIN_MHZ, GPU_CORE_OFFSET_MAX_MHZ, None, None),
    };

    let (mem_min, mem_max, d_mem_min, d_mem_max) = match driver_mem {
        Some((d_min, d_max)) => {
            let (lo, hi) = if d_min <= d_max {
                (d_min, d_max)
            } else {
                (d_max, d_min)
            };
            (
                lo.clamp(GPU_MEM_OFFSET_MIN_MHZ, 0),
                hi.clamp(0, GPU_MEM_OFFSET_MAX_MHZ),
                Some(lo),
                Some(hi),
            )
        }
        None => (GPU_MEM_OFFSET_MIN_MHZ, GPU_MEM_OFFSET_MAX_MHZ, None, None),
    };

    GpuOcLimits {
        core_min_mhz: core_min,
        core_max_mhz: core_max,
        mem_min_mhz: mem_min,
        mem_max_mhz: mem_max,
        driver_core_min_mhz: d_core_min,
        driver_core_max_mhz: d_core_max,
        driver_mem_min_mhz: d_mem_min,
        driver_mem_max_mhz: d_mem_max,
        voltage_locked: true,
    }
}

/// Clamp GPU OC offsets strictly within hard app limits AND optional driver-enforced limits.
pub fn clamp_gpu_oc(config: GpuOcConfig, limits: Option<&GpuOcLimits>) -> GpuOcConfig {
    let (core_min, core_max, mem_min, mem_max) = match limits {
        Some(lim) => (
            lim.core_min_mhz.max(GPU_CORE_OFFSET_MIN_MHZ),
            lim.core_max_mhz.min(GPU_CORE_OFFSET_MAX_MHZ),
            lim.mem_min_mhz.max(GPU_MEM_OFFSET_MIN_MHZ),
            lim.mem_max_mhz.min(GPU_MEM_OFFSET_MAX_MHZ),
        ),
        None => (
            GPU_CORE_OFFSET_MIN_MHZ,
            GPU_CORE_OFFSET_MAX_MHZ,
            GPU_MEM_OFFSET_MIN_MHZ,
            GPU_MEM_OFFSET_MAX_MHZ,
        ),
    };

    let (c_lo, c_hi) = if core_min <= core_max {
        (core_min, core_max)
    } else {
        (0, 0)
    };
    let (m_lo, m_hi) = if mem_min <= mem_max {
        (mem_min, mem_max)
    } else {
        (0, 0)
    };

    GpuOcConfig {
        core_offset_mhz: config.core_offset_mhz.clamp(c_lo, c_hi),
        mem_offset_mhz: config.mem_offset_mhz.clamp(m_lo, m_hi),
    }
}

/// Clamp CPU TCC Activation Offset to `0..=min(15, bios_max_offset)`.
pub fn clamp_tcc_offset(offset_c: u8, bios_max_offset_c: Option<u8>) -> u8 {
    let upper = bios_max_offset_c
        .map(|m| m.min(TCC_OFFSET_MAX_C))
        .unwrap_or(TCC_OFFSET_MAX_C);
    offset_c.clamp(TCC_OFFSET_MIN_C, upper)
}

/// Clamp manual fan boost percentage to `0..=100`.
pub const fn clamp_fan_boost(boost_percent: u8) -> u8 {
    if boost_percent > FAN_BOOST_MAX_PERCENT {
        FAN_BOOST_MAX_PERCENT
    } else {
        boost_percent
    }
}

/// Clamp logical RGB brightness to `0..=100`.
pub const fn clamp_rgb_brightness(brightness: u8) -> u8 {
    if brightness > RGB_BRIGHTNESS_MAX {
        RGB_BRIGHTNESS_MAX
    } else {
        brightness
    }
}

/// Clamp RGB animation speed to `1..=10`.
pub const fn clamp_rgb_speed(speed: u8) -> u8 {
    if speed < RGB_SPEED_MIN {
        RGB_SPEED_MIN
    } else if speed > RGB_SPEED_MAX {
        RGB_SPEED_MAX
    } else {
        speed
    }
}

/// Sanitize a raw Dell AWCC WMI temperature reading (`Thermal_Information` op `0x04`).
///
/// Rejects `0`, `> 150`, and WMI error sentinels (`0xFFFFFFFF`, `0xFFFFFFFE`) per `HARDWARE_SPEC.md` §1.3.
pub fn sanitize_wmi_temp_c(raw_temp: u32) -> Option<f32> {
    if raw_temp == WMI_ARGR_ERROR_MINUS_ONE
        || raw_temp == WMI_ARGR_ERROR_MINUS_TWO
        || !(WMI_SENSOR_TEMP_MIN_VALID_C..=WMI_SENSOR_TEMP_MAX_VALID_C).contains(&raw_temp)
    {
        None
    } else {
        Some(raw_temp as f32)
    }
}

/// Action recommended by [`ThermalGuard`] after evaluating a telemetry reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThermalGuardAction {
    /// Temperatures are safe (or no sustained excursion).
    Normal,
    /// Temperature exceeds threshold; counting up toward sustained duration.
    Elevated { reason: String, elapsed_secs: u64 },
    /// Sustained over-temperature reached: engage Full-Speed Fans and revert GPU OC to stock!
    EmergencyRevert { reason: String },
}

/// Stateful thermal safety monitor enforcing sustained over-temperature auto-revert.
#[derive(Debug, Clone)]
pub struct ThermalGuard {
    gpu_threshold_c: f32,
    cpu_threshold_c: f32,
    sustained_duration: Duration,
    excursion_started_at: Option<Instant>,
    triggered: bool,
}

impl ThermalGuard {
    pub fn new(gpu_threshold_c: u8, cpu_threshold_c: u8, sustained_duration_secs: u64) -> Self {
        Self {
            gpu_threshold_c: gpu_threshold_c.clamp(THERMAL_GUARD_GPU_MIN_C, THERMAL_GUARD_GPU_MAX_C)
                as f32,
            cpu_threshold_c: cpu_threshold_c.clamp(THERMAL_GUARD_CPU_MIN_C, THERMAL_GUARD_CPU_MAX_C)
                as f32,
            sustained_duration: Duration::from_secs(sustained_duration_secs.max(1)),
            excursion_started_at: None,
            triggered: false,
        }
    }

    pub fn update_thresholds(
        &mut self,
        gpu_threshold_c: u8,
        cpu_threshold_c: u8,
        sustained_duration_secs: u64,
    ) {
        self.gpu_threshold_c =
            gpu_threshold_c.clamp(THERMAL_GUARD_GPU_MIN_C, THERMAL_GUARD_GPU_MAX_C) as f32;
        self.cpu_threshold_c =
            cpu_threshold_c.clamp(THERMAL_GUARD_CPU_MIN_C, THERMAL_GUARD_CPU_MAX_C) as f32;
        self.sustained_duration = Duration::from_secs(sustained_duration_secs.max(1));
    }

    /// Evaluate telemetry using the current system monotonic clock.
    pub fn evaluate(
        &mut self,
        cpu_temp_c: Option<f32>,
        gpu_temp_c: Option<f32>,
        oc_active: bool,
    ) -> ThermalGuardAction {
        self.evaluate_at(Instant::now(), cpu_temp_c, gpu_temp_c, oc_active)
    }

    /// Deterministic evaluation with explicit `now` timestamp (ideal for unit tests).
    pub fn evaluate_at(
        &mut self,
        now: Instant,
        cpu_temp_c: Option<f32>,
        gpu_temp_c: Option<f32>,
        oc_active: bool,
    ) -> ThermalGuardAction {
        if !oc_active {
            self.reset();
            return ThermalGuardAction::Normal;
        }

        let gpu_hot = gpu_temp_c.is_some_and(|t| t >= self.gpu_threshold_c);
        let cpu_hot = cpu_temp_c.is_some_and(|t| t >= self.cpu_threshold_c);

        if !gpu_hot && !cpu_hot {
            self.reset();
            return ThermalGuardAction::Normal;
        }

        let reason = match (gpu_hot, cpu_hot) {
            (true, true) => format!(
                "GPU ({:.0}°C >= {:.0}°C) and CPU ({:.0}°C >= {:.0}°C) exceeded thermal guard limits",
                gpu_temp_c.unwrap_or(0.0),
                self.gpu_threshold_c,
                cpu_temp_c.unwrap_or(0.0),
                self.cpu_threshold_c
            ),
            (true, false) => format!(
                "GPU temperature ({:.0}°C >= {:.0}°C) exceeded thermal guard limit",
                gpu_temp_c.unwrap_or(0.0),
                self.gpu_threshold_c
            ),
            (false, true) => format!(
                "CPU temperature ({:.0}°C >= {:.0}°C) exceeded thermal guard limit",
                cpu_temp_c.unwrap_or(0.0),
                self.cpu_threshold_c
            ),
            (false, false) => unreachable!(),
        };

        let start = *self.excursion_started_at.get_or_insert(now);
        let elapsed = now.saturating_duration_since(start);

        if elapsed >= self.sustained_duration {
            self.triggered = true;
            ThermalGuardAction::EmergencyRevert { reason }
        } else {
            ThermalGuardAction::Elevated {
                reason,
                elapsed_secs: elapsed.as_secs(),
            }
        }
    }

    pub fn is_triggered(&self) -> bool {
        self.triggered
    }

    pub fn reset(&mut self) {
        self.excursion_started_at = None;
        self.triggered = false;
    }
}

impl Default for ThermalGuard {
    fn default() -> Self {
        Self::new(
            THERMAL_GUARD_DEFAULT_GPU_C,
            THERMAL_GUARD_DEFAULT_CPU_C,
            THERMAL_GUARD_DEFAULT_DURATION_SECS,
        )
    }
}

/// Outcome of polling [`OcConfirmationManager`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OcPollResult {
    /// No pending unconfirmed OC change.
    Idle,
    /// Preview is still active awaiting user confirmation.
    Pending { remaining_secs: u64 },
    /// 15-second confirmation window expired — caller MUST immediately revert hardware!
    TimedOutRevert {
        revert_to: GpuOcConfig,
        expired_target: GpuOcConfig,
    },
}

#[derive(Debug, Clone)]
struct PendingOcChange {
    target: GpuOcConfig,
    previous: GpuOcConfig,
    started_at: Instant,
    timeout: Duration,
}

/// 15-second "Keep Changes?" confirmation state machine for safe GPU overclocking.
#[derive(Debug, Clone)]
pub struct OcConfirmationManager {
    confirmed: GpuOcConfig,
    timeout: Duration,
    pending: Option<PendingOcChange>,
}

impl OcConfirmationManager {
    pub fn new(timeout_secs: u64) -> Self {
        Self {
            confirmed: GpuOcConfig::stock(),
            timeout: Duration::from_secs(timeout_secs.max(1)),
            pending: None,
        }
    }

    /// Currently confirmed GPU OC configuration.
    pub fn confirmed(&self) -> GpuOcConfig {
        self.confirmed
    }

    /// Start a new unconfirmed GPU OC preview using the current clock.
    pub fn begin_preview(&mut self, target: GpuOcConfig) -> OcPendingState {
        self.begin_preview_at(Instant::now(), target)
    }

    /// Deterministic preview start with explicit `now` timestamp.
    pub fn begin_preview_at(&mut self, now: Instant, target: GpuOcConfig) -> OcPendingState {
        let clamped = clamp_gpu_oc(target, None);
        // Preserve the last *confirmed* baseline so chained previews always roll back safely.
        let previous = self.confirmed;

        // Resetting to stock does not require confirmation.
        if clamped.is_stock() {
            self.confirmed = GpuOcConfig::stock();
            self.pending = None;
            return OcPendingState {
                pending: false,
                target: GpuOcConfig::stock(),
                previous,
                remaining_secs: 0,
                timeout_secs: self.timeout.as_secs(),
            };
        }

        self.pending = Some(PendingOcChange {
            target: clamped,
            previous,
            started_at: now,
            timeout: self.timeout,
        });

        OcPendingState {
            pending: true,
            target: clamped,
            previous,
            remaining_secs: self.timeout.as_secs(),
            timeout_secs: self.timeout.as_secs(),
        }
    }

    /// Poll the confirmation timer using the current clock.
    pub fn poll(&mut self) -> OcPollResult {
        self.poll_at(Instant::now())
    }

    /// Deterministic timer poll with explicit `now` timestamp.
    pub fn poll_at(&mut self, now: Instant) -> OcPollResult {
        let Some(pending) = &self.pending else {
            return OcPollResult::Idle;
        };

        let elapsed = now.saturating_duration_since(pending.started_at);
        if elapsed >= pending.timeout {
            let revert_to = pending.previous;
            let expired_target = pending.target;
            self.pending = None;
            OcPollResult::TimedOutRevert {
                revert_to,
                expired_target,
            }
        } else {
            let rem = pending.timeout.saturating_sub(elapsed);
            // Round up partial seconds so countdown displays 15..1 cleanly.
            let remaining_secs = rem.as_secs() + u64::from(rem.subsec_nanos() > 0);
            OcPollResult::Pending { remaining_secs }
        }
    }

    /// Confirm the pending OC preview (locks it in and cancels the rollback timer).
    pub fn confirm(&mut self) -> CoreResult<GpuOcConfig> {
        self.confirm_at(Instant::now())
    }

    /// Deterministic confirm with explicit `now` timestamp.
    pub fn confirm_at(&mut self, now: Instant) -> CoreResult<GpuOcConfig> {
        let Some(pending) = &self.pending else {
            return Err(CoreError::OcNoPendingChange);
        };

        if now.saturating_duration_since(pending.started_at) >= pending.timeout {
            self.pending = None;
            return Err(CoreError::OcNoPendingChange);
        }

        let confirmed = pending.target;
        self.confirmed = confirmed;
        self.pending = None;
        Ok(confirmed)
    }

    /// Cancel any pending preview and return the baseline configuration to restore.
    pub fn cancel_pending(&mut self) -> Option<GpuOcConfig> {
        self.pending.take().map(|p| p.previous)
    }

    /// Panic-reset both pending and confirmed states back to stock `0 / 0`.
    pub fn reset_to_stock(&mut self) -> GpuOcConfig {
        self.pending = None;
        self.confirmed = GpuOcConfig::stock();
        self.confirmed
    }

    /// Inspect current pending state snapshot (for IPC/UI polling).
    pub fn pending_state_at(&self, now: Instant) -> Option<OcPendingState> {
        let pending = self.pending.as_ref()?;
        let elapsed = now.saturating_duration_since(pending.started_at);
        let rem = pending.timeout.saturating_sub(elapsed);
        let remaining_secs = rem.as_secs() + u64::from(rem.subsec_nanos() > 0);
        Some(OcPendingState {
            pending: remaining_secs > 0,
            target: pending.target,
            previous: pending.previous,
            remaining_secs,
            timeout_secs: pending.timeout.as_secs(),
        })
    }
}

impl Default for OcConfirmationManager {
    fn default() -> Self {
        Self::new(OC_CONFIRM_TIMEOUT_SECS)
    }
}

/// JSON payload persisted inside `%LOCALAPPDATA%\G-Command\oc_active.lock`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirtyLockPayload {
    pub core_offset_mhz: i32,
    pub mem_offset_mhz: i32,
    pub pid: u32,
    pub created_at_ms: u64,
}

/// Manages the dirty-shutdown overclock lockfile (`oc_active.lock`).
///
/// Before applying any non-zero GPU OC, G-Command writes this lockfile. On clean OC reset or
/// graceful exit, the lockfile is removed. If the lockfile still exists on next startup (e.g.,
/// after a driver TDR/BSOD/power loss), G-Command skips startup OC, resets clocks to stock,
/// and surfaces a `DirtyShutdownReset` safety alert.
#[derive(Debug, Clone)]
pub struct DirtyShutdownLock {
    path: PathBuf,
}

impl DirtyShutdownLock {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Default OS path (`%LOCALAPPDATA%\G-Command\oc_active.lock` on Windows, XDG state dir on Linux).
    pub fn default_path() -> PathBuf {
        #[cfg(windows)]
        {
            if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
                return PathBuf::from(local_app_data)
                    .join("G-Command")
                    .join("oc_active.lock");
            }
        }
        if let Ok(xdg_state) = std::env::var("XDG_STATE_HOME") {
            return PathBuf::from(xdg_state)
                .join("g-command")
                .join("oc_active.lock");
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join(".local")
                .join("state")
                .join("g-command")
                .join("oc_active.lock");
        }
        PathBuf::from("oc_active.lock")
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns `true` if the lockfile currently exists on disk.
    pub fn is_locked(&self) -> bool {
        self.path.exists()
    }

    /// Write the dirty-shutdown lockfile atomically before applying non-zero GPU OC.
    ///
    /// If `oc` is stock (`0 / 0`), releases any existing lockfile instead.
    pub fn acquire(&self, oc: GpuOcConfig) -> CoreResult<()> {
        if oc.is_stock() {
            return self.release();
        }

        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }

        let payload = DirtyLockPayload {
            core_offset_mhz: oc.core_offset_mhz,
            mem_offset_mhz: oc.mem_offset_mhz,
            pid: std::process::id(),
            created_at_ms: current_timestamp_ms(),
        };
        let bytes = serde_json::to_vec_pretty(&payload)?;

        let tmp_path = self
            .path
            .with_extension(format!("lock.tmp.{}", std::process::id()));
        {
            let mut file = fs::File::create(&tmp_path)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        fs::rename(&tmp_path, &self.path)?;
        Ok(())
    }

    /// Remove the lockfile on clean stock reset or clean application shutdown.
    pub fn release(&self) -> CoreResult<()> {
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(CoreError::Io(e)),
        }
    }

    /// Startup check: if the lockfile exists, read its payload (tolerating corruption), delete it,
    /// and return `Some(payload)` so the caller triggers safe stock reset + user alert.
    pub fn check_and_clear_on_startup(&self) -> CoreResult<Option<DirtyLockPayload>> {
        if !self.path.exists() {
            return Ok(None);
        }

        let payload = match fs::read(&self.path) {
            Ok(bytes) => {
                serde_json::from_slice::<DirtyLockPayload>(&bytes).unwrap_or(DirtyLockPayload {
                    core_offset_mhz: 0,
                    mem_offset_mhz: 0,
                    pid: 0,
                    created_at_ms: 0,
                })
            }
            Err(_) => DirtyLockPayload {
                core_offset_mhz: 0,
                mem_offset_mhz: 0,
                pid: 0,
                created_at_ms: 0,
            },
        };

        self.release()?;
        Ok(Some(payload))
    }
}
