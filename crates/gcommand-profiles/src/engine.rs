//! Automatic game profile state machine with launch/exit debouncing,
//! baseline snapshot & clean revert, manual override preservation, and multi-game priority.

use std::time::{Duration, Instant};

use gcommand_core::{
    CoreResult, GameProfile, GameWatcher, GpuOcConfig, HardwareBackend, PowerBoostMode,
    PowerPlanPreset, RgbState, ThermalMode,
};
use serde::{Deserialize, Serialize};

use crate::watcher::match_all_profiles;

/// Default launch debounce window (3 seconds) so transient game launchers/splash screens
/// do not trigger premature profile switches.
pub const DEFAULT_LAUNCH_DEBOUNCE_SECS: u64 = 3;

/// Default exit debounce window (5 seconds) so map reloads, client handoffs, or
/// anti-cheat restarts do not flap fans, power plans, or GPU clocks.
pub const DEFAULT_EXIT_DEBOUNCE_SECS: u64 = 5;

/// Tuning parameters for [`ProfileEngine`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileEngineConfig {
    /// Master switch for automatic game profile switching.
    pub auto_switch_enabled: bool,
    /// Minimum duration a matched game process must remain running before switching.
    pub launch_debounce: Duration,
    /// Minimum duration a running game must stay absent before reverting to baseline.
    pub exit_debounce: Duration,
    /// When `true`, manual changes made while a game profile is active win and are
    /// preserved on game exit instead of being overwritten by the pre-game baseline.
    pub respect_manual_override: bool,
}

impl Default for ProfileEngineConfig {
    fn default() -> Self {
        Self {
            auto_switch_enabled: true,
            launch_debounce: Duration::from_secs(DEFAULT_LAUNCH_DEBOUNCE_SECS),
            exit_debounce: Duration::from_secs(DEFAULT_EXIT_DEBOUNCE_SECS),
            respect_manual_override: true,
        }
    }
}

/// Snapshot of user hardware settings captured immediately before activating a game profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BaselineSnapshot {
    pub thermal_mode: ThermalMode,
    pub g_mode_active: bool,
    pub full_speed_active: bool,
    pub gpu_oc: GpuOcConfig,
    pub tcc_offset_c: Option<u8>,
    pub power_plan: Option<PowerPlanPreset>,
    pub cpu_boost_mode: Option<PowerBoostMode>,
    pub rgb_state: Option<RgbState>,
}

/// Result of applying a [`GameProfile`] or restoring a [`BaselineSnapshot`] to a [`HardwareBackend`].
///
/// Subsystems that fail (e.g., unsupported TCC on older BIOS or single-color EC keyboard)
/// are recorded in `warnings` without aborting the remaining subsystems.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileApplyReport {
    pub profile_id: String,
    pub thermal_applied: bool,
    pub tcc_applied: bool,
    pub power_plan_applied: bool,
    pub cpu_boost_applied: bool,
    pub gpu_oc_applied: bool,
    pub rgb_applied: bool,
    pub applied_gpu_oc: Option<GpuOcConfig>,
    pub warnings: Vec<String>,
}

impl ProfileApplyReport {
    fn new(profile_id: impl Into<String>) -> Self {
        Self {
            profile_id: profile_id.into(),
            thermal_applied: false,
            tcc_applied: false,
            power_plan_applied: false,
            cpu_boost_applied: false,
            gpu_oc_applied: false,
            rgb_applied: false,
            applied_gpu_oc: None,
            warnings: Vec::new(),
        }
    }

    /// Returns `true` if every attempted subsystem succeeded with zero warnings.
    pub fn is_clean(&self) -> bool {
        self.warnings.is_empty()
    }

    /// Returns `true` if at least one partial warning was collected.
    pub fn has_warnings(&self) -> bool {
        !self.warnings.is_empty()
    }
}

/// Capture the current hardware baseline from `backend` (plus the caller's known `current_rgb`).
pub fn capture_baseline(
    backend: &dyn HardwareBackend,
    current_rgb: Option<RgbState>,
) -> BaselineSnapshot {
    let (thermal_mode, g_mode_active, full_speed_active, telemetry_tcc) =
        match backend.thermal().read_telemetry() {
            Ok(t) => (
                t.active_mode,
                t.g_mode_active,
                t.full_speed_active,
                t.tcc_offset_c,
            ),
            Err(_) => (ThermalMode::Balanced, false, false, None),
        };

    let tcc_offset_c = telemetry_tcc.or_else(|| {
        backend
            .thermal()
            .get_tcc_config()
            .ok()
            .filter(|cfg| cfg.supported)
            .map(|cfg| cfg.current_offset_c)
    });

    let gpu_oc = backend
        .overclock()
        .read_gpu_metrics(backend.is_on_ac_power(), false)
        .map(|m| GpuOcConfig {
            core_offset_mhz: m.core_offset_mhz,
            mem_offset_mhz: m.mem_offset_mhz,
        })
        .unwrap_or_else(|_| GpuOcConfig::stock());

    let power_plan = backend.overclock().get_power_plan().ok();
    let cpu_boost_mode = backend.overclock().get_cpu_boost_mode().ok();

    BaselineSnapshot {
        thermal_mode,
        g_mode_active,
        full_speed_active,
        gpu_oc,
        tcc_offset_c,
        power_plan,
        cpu_boost_mode,
        rgb_state: current_rgb,
    }
}

/// Apply all configured subsystems of `profile` (Thermal/G-Mode/Full-Speed, TCC, Power Plan,
/// CPU Boost Mode, optional GPU OC, and optional RGB) to `backend`.
///
/// Any partial hardware failure (e.g., missing TCC method, hidden power plan, or absent HID RGB)
/// is collected into [`ProfileApplyReport::warnings`] without aborting the rest of the profile.
pub fn apply_profile_to_backend(
    profile: &GameProfile,
    backend: &dyn HardwareBackend,
) -> ProfileApplyReport {
    let mut report = ProfileApplyReport::new(&profile.id);

    // 1. Thermal / G-Mode / Full Speed Fans
    let thermal_res = if profile.g_mode || profile.thermal_mode == ThermalMode::GMode {
        backend.thermal().set_g_mode(true)
    } else if profile.full_speed_fans || profile.thermal_mode == ThermalMode::FullSpeed {
        backend.thermal().set_full_speed(true)
    } else {
        backend.thermal().set_thermal_mode(profile.thermal_mode)
    };
    match thermal_res {
        Ok(()) => report.thermal_applied = true,
        Err(err) => report
            .warnings
            .push(format!("thermal mode update failed: {err}")),
    }

    // 2. CPU TCC Activation Offset (optional BIOS feature)
    if let Some(tcc_offset) = profile.tcc_offset_c {
        match backend.thermal().set_tcc_offset(tcc_offset) {
            Ok(()) => report.tcc_applied = true,
            Err(err) => report
                .warnings
                .push(format!("TCC offset ({tcc_offset}°C) update failed: {err}")),
        }
    }

    // 3. Windows Power Plan & CPU Boost Mode (PERFBOOSTMODE)
    match backend.overclock().set_power_plan(profile.power_plan) {
        Ok(()) => report.power_plan_applied = true,
        Err(err) => report
            .warnings
            .push(format!("power plan update failed: {err}")),
    }

    match backend
        .overclock()
        .set_cpu_boost_mode(profile.cpu_boost_mode)
    {
        Ok(()) => report.cpu_boost_applied = true,
        Err(err) => report
            .warnings
            .push(format!("CPU boost mode update failed: {err}")),
    }

    // 4. NVIDIA GPU Overclock (explicit opt-in gate + AC power safety check)
    if profile.apply_gpu_oc {
        if profile.gpu_oc.is_stock() {
            match backend.overclock().reset_gpu_oc() {
                Ok(()) => {
                    report.gpu_oc_applied = true;
                    report.applied_gpu_oc = Some(GpuOcConfig::stock());
                }
                Err(err) => report
                    .warnings
                    .push(format!("GPU OC stock reset failed: {err}")),
            }
        } else if !backend.is_on_ac_power() {
            report.warnings.push(
                "skipped GPU overclock because system is running on DC battery power".to_string(),
            );
            if let Err(err) = backend.overclock().reset_gpu_oc() {
                report
                    .warnings
                    .push(format!("GPU OC battery stock reset failed: {err}"));
            }
        } else {
            match backend.overclock().apply_gpu_oc(profile.gpu_oc) {
                Ok(applied) => {
                    report.gpu_oc_applied = true;
                    report.applied_gpu_oc = Some(applied);
                }
                Err(err) => report.warnings.push(format!("GPU OC apply failed: {err}")),
            }
        }
    }

    // 5. Keyboard RGB Override (optional)
    if let Some(rgb_state) = &profile.rgb_override {
        match backend.rgb().apply_state(rgb_state) {
            Ok(()) => report.rgb_applied = true,
            Err(err) => report
                .warnings
                .push(format!("RGB override apply failed: {err}")),
        }
    }

    report
}

/// Cleanly restore a previously captured [`BaselineSnapshot`] to `backend`.
///
/// Resets/restores GPU OC **before** lowering fan/G-Mode cooling to avoid transient thermal spikes,
/// and follows the Dell G-Series G-Mode exit sequence (clearing G-Mode before applying the target
/// thermal mode). Partial failures are collected in [`ProfileApplyReport::warnings`].
pub fn restore_baseline_to_backend(
    baseline: &BaselineSnapshot,
    backend: &dyn HardwareBackend,
) -> ProfileApplyReport {
    let mut report = ProfileApplyReport::new("baseline");

    // 1. Restore GPU OC first (safer to drop clocks before spinning down fans).
    if baseline.gpu_oc.is_stock() {
        match backend.overclock().reset_gpu_oc() {
            Ok(()) => {
                report.gpu_oc_applied = true;
                report.applied_gpu_oc = Some(GpuOcConfig::stock());
            }
            Err(err) => report
                .warnings
                .push(format!("baseline GPU OC stock reset failed: {err}")),
        }
    } else if !backend.is_on_ac_power() {
        report.warnings.push(
            "restored GPU clocks to stock instead of non-zero baseline while on DC battery"
                .to_string(),
        );
        match backend.overclock().reset_gpu_oc() {
            Ok(()) => {
                report.gpu_oc_applied = true;
                report.applied_gpu_oc = Some(GpuOcConfig::stock());
            }
            Err(err) => report
                .warnings
                .push(format!("baseline GPU OC battery reset failed: {err}")),
        }
    } else {
        match backend.overclock().apply_gpu_oc(baseline.gpu_oc) {
            Ok(applied) => {
                report.gpu_oc_applied = true;
                report.applied_gpu_oc = Some(applied);
            }
            Err(err) => report
                .warnings
                .push(format!("baseline GPU OC restore failed: {err}")),
        }
    }

    // 2. Restore Thermal Mode / G-Mode / Full Speed.
    let thermal_res = if baseline.g_mode_active || baseline.thermal_mode == ThermalMode::GMode {
        backend.thermal().set_g_mode(true)
    } else {
        // Dell G-Series quirk (HARDWARE_SPEC.md §1.5): explicitly clear G-Mode before switching mode.
        if let Err(err) = backend.thermal().set_g_mode(false) {
            report.warnings.push(format!(
                "clearing G-Mode during baseline restore failed: {err}"
            ));
        }
        if baseline.full_speed_active || baseline.thermal_mode == ThermalMode::FullSpeed {
            backend.thermal().set_full_speed(true)
        } else {
            backend.thermal().set_thermal_mode(baseline.thermal_mode)
        }
    };
    match thermal_res {
        Ok(()) => report.thermal_applied = true,
        Err(err) => report
            .warnings
            .push(format!("baseline thermal mode restore failed: {err}")),
    }

    // 3. Restore TCC Offset.
    if let Some(tcc_offset) = baseline.tcc_offset_c {
        match backend.thermal().set_tcc_offset(tcc_offset) {
            Ok(()) => report.tcc_applied = true,
            Err(err) => report
                .warnings
                .push(format!("baseline TCC offset restore failed: {err}")),
        }
    }

    // 4. Restore Power Plan & CPU Boost Mode.
    if let Some(plan) = baseline.power_plan {
        match backend.overclock().set_power_plan(plan) {
            Ok(()) => report.power_plan_applied = true,
            Err(err) => report
                .warnings
                .push(format!("baseline power plan restore failed: {err}")),
        }
    }

    if let Some(boost) = baseline.cpu_boost_mode {
        match backend.overclock().set_cpu_boost_mode(boost) {
            Ok(()) => report.cpu_boost_applied = true,
            Err(err) => report
                .warnings
                .push(format!("baseline CPU boost mode restore failed: {err}")),
        }
    }

    // 5. Restore RGB State.
    if let Some(rgb_state) = &baseline.rgb_state {
        match backend.rgb().apply_state(rgb_state) {
            Ok(()) => report.rgb_applied = true,
            Err(err) => report
                .warnings
                .push(format!("baseline RGB restore failed: {err}")),
        }
    }

    report
}

/// Snapshot of hardware values observed immediately after applying a game profile,
/// used to detect out-of-band manual hardware changes (e.g., physical G-Key toggle).
#[derive(Debug, Clone, PartialEq, Eq)]
struct ExpectedActiveHardware {
    thermal_mode: Option<ThermalMode>,
    g_mode_active: Option<bool>,
    full_speed_active: Option<bool>,
    tcc_offset_c: Option<u8>,
    gpu_oc: Option<GpuOcConfig>,
    power_plan: Option<PowerPlanPreset>,
    cpu_boost_mode: Option<PowerBoostMode>,
}

impl ExpectedActiveHardware {
    fn capture(backend: &dyn HardwareBackend) -> Self {
        let (thermal_mode, g_mode_active, full_speed_active, tcc_offset_c) =
            match backend.thermal().read_telemetry() {
                Ok(t) => (
                    Some(t.active_mode),
                    Some(t.g_mode_active),
                    Some(t.full_speed_active),
                    t.tcc_offset_c,
                ),
                Err(_) => (None, None, None, None),
            };

        let gpu_oc = backend
            .overclock()
            .read_gpu_metrics(backend.is_on_ac_power(), true)
            .ok()
            .map(|m| GpuOcConfig {
                core_offset_mhz: m.core_offset_mhz,
                mem_offset_mhz: m.mem_offset_mhz,
            });

        let power_plan = backend.overclock().get_power_plan().ok();
        let cpu_boost_mode = backend.overclock().get_cpu_boost_mode().ok();

        Self {
            thermal_mode,
            g_mode_active,
            full_speed_active,
            tcc_offset_c,
            gpu_oc,
            power_plan,
            cpu_boost_mode,
        }
    }

    fn has_diverged(&self, backend: &dyn HardwareBackend) -> bool {
        if let Ok(t) = backend.thermal().read_telemetry() {
            if self.thermal_mode.is_some_and(|m| m != t.active_mode)
                || self.g_mode_active.is_some_and(|g| g != t.g_mode_active)
                || self
                    .full_speed_active
                    .is_some_and(|f| f != t.full_speed_active)
            {
                return true;
            }
            if let (Some(expected_tcc), Some(actual_tcc)) = (self.tcc_offset_c, t.tcc_offset_c) {
                if expected_tcc != actual_tcc {
                    return true;
                }
            }
        }

        if let (Some(expected_oc), Ok(m)) = (
            self.gpu_oc,
            backend
                .overclock()
                .read_gpu_metrics(backend.is_on_ac_power(), true),
        ) {
            let actual_oc = GpuOcConfig {
                core_offset_mhz: m.core_offset_mhz,
                mem_offset_mhz: m.mem_offset_mhz,
            };
            if expected_oc != actual_oc {
                return true;
            }
        }

        if let (Some(expected_plan), Ok(actual_plan)) =
            (self.power_plan, backend.overclock().get_power_plan())
        {
            if expected_plan != actual_plan {
                return true;
            }
        }

        if let (Some(expected_boost), Ok(actual_boost)) = (
            self.cpu_boost_mode,
            backend.overclock().get_cpu_boost_mode(),
        ) {
            if expected_boost != actual_boost {
                return true;
            }
        }

        false
    }
}

/// Internal lifecycle state of [`ProfileEngine`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnginePhase {
    /// No automatic game profile active or pending.
    Idle,
    /// Matched game seen; waiting for `launch_debounce` to elapse before applying.
    PendingLaunch {
        profile_id: String,
        executable: String,
        first_seen: Instant,
    },
    /// Automatic game profile is currently active (pre-game baseline captured).
    Active {
        profile_id: String,
        executable: String,
        activated_at: Instant,
    },
    /// Active game process disappeared; waiting for `exit_debounce` before reverting.
    PendingExit {
        profile_id: String,
        executable: String,
        activated_at: Instant,
        missing_since: Instant,
    },
    /// While a game profile is active, a different / higher-priority game appeared;
    /// waiting for `launch_debounce` before switching while preserving the original baseline.
    PendingSwitch {
        current_profile_id: String,
        current_executable: String,
        activated_at: Instant,
        next_profile_id: String,
        next_executable: String,
        next_first_seen: Instant,
    },
}

/// Observable transition returned by [`ProfileEngine::poll`] and [`ProfileEngine::poll_at`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileTransition {
    /// No state transition occurred on this poll.
    NoChange,
    /// A matching game executable was detected and is waiting for launch debounce.
    LaunchDebouncing {
        profile_id: String,
        executable: String,
        elapsed: Duration,
        required: Duration,
    },
    /// A pending launch disappeared before launch debounce completed.
    LaunchCancelled { profile_id: String },
    /// Game profile passed launch debounce and was applied after capturing baseline.
    Activated {
        profile_id: String,
        executable: String,
        report: ProfileApplyReport,
    },
    /// Switched from one active game profile to another (higher-priority or replacement)
    /// while preserving the original pre-game baseline.
    Switched {
        from_profile_id: String,
        to_profile_id: String,
        executable: String,
        report: ProfileApplyReport,
    },
    /// Active game exited; waiting for exit debounce before reverting baseline.
    ExitDebouncing {
        profile_id: String,
        elapsed: Duration,
        required: Duration,
    },
    /// Active game reappeared within the exit debounce window (no hardware flapping).
    ExitCancelled { profile_id: String },
    /// Game remained absent past exit debounce; pre-game baseline was cleanly restored.
    RevertedToBaseline {
        previous_profile_id: String,
        report: ProfileApplyReport,
    },
    /// Game exited past exit debounce, but manual changes made while in-game were
    /// preserved because `respect_manual_override` is enabled.
    ExitPreservedManualOverride { previous_profile_id: String },
}

/// Stateful game profile orchestrator managing process polling, launch/exit debounce,
/// multi-game priority, baseline snapshotting, clean exit revert, and manual overrides.
#[derive(Debug, Clone)]
pub struct ProfileEngine {
    config: ProfileEngineConfig,
    phase: EnginePhase,
    baseline: Option<BaselineSnapshot>,
    expected_active: Option<ExpectedActiveHardware>,
    current_user_rgb: Option<RgbState>,
    priority_order: Vec<String>,
    manual_override_active: bool,
}

impl Default for ProfileEngine {
    fn default() -> Self {
        Self::new(ProfileEngineConfig::default())
    }
}

impl ProfileEngine {
    /// Create a new [`ProfileEngine`] with the given configuration.
    ///
    /// Initializes known user RGB baseline to [`RgbState::default()`] (override via
    /// [`Self::set_current_rgb_state`] or [`Self::with_initial_rgb`]).
    pub fn new(config: ProfileEngineConfig) -> Self {
        Self {
            config,
            phase: EnginePhase::Idle,
            baseline: None,
            expected_active: None,
            current_user_rgb: Some(RgbState::default()),
            priority_order: Vec::new(),
            manual_override_active: false,
        }
    }

    /// Builder helper to seed the initial user RGB state used for baseline capture/restore.
    pub fn with_initial_rgb(mut self, rgb: Option<RgbState>) -> Self {
        self.current_user_rgb = rgb;
        self
    }

    /// Builder helper to configure explicit multi-game priority (earlier profile ID = higher priority).
    pub fn with_priority_order(mut self, profile_ids: Vec<String>) -> Self {
        self.priority_order = profile_ids;
        self
    }

    /// Current engine configuration.
    pub const fn config(&self) -> &ProfileEngineConfig {
        &self.config
    }

    /// Replace the engine configuration at runtime.
    pub fn set_config(&mut self, config: ProfileEngineConfig) {
        self.config = config;
    }

    /// Toggle automatic game profile switching.
    pub fn set_auto_switch_enabled(&mut self, enabled: bool) {
        self.config.auto_switch_enabled = enabled;
        if !enabled && matches!(self.phase, EnginePhase::PendingLaunch { .. }) {
            self.phase = EnginePhase::Idle;
        }
    }

    /// Toggle whether manual user adjustments made while in-game suppress automatic baseline revert.
    pub fn set_respect_manual_override(&mut self, respect: bool) {
        self.config.respect_manual_override = respect;
    }

    /// Set explicit multi-game priority order (earlier profile ID wins when multiple games run).
    ///
    /// Profiles not listed here fall back to their slice order in `profiles`.
    pub fn set_priority_order(&mut self, profile_ids: Vec<String>) {
        self.priority_order = profile_ids;
    }

    /// Update the known user RGB state.
    ///
    /// - When idle/not in a game profile, this updates the RGB state that will be captured as
    ///   baseline on the next game launch.
    /// - When a game profile is active, this also marks a manual override if `notify_override` is `true`.
    pub fn set_current_rgb_state(&mut self, rgb: Option<RgbState>) {
        if self.active_profile_id().is_some() {
            self.manual_override_active = true;
        }
        self.current_user_rgb = rgb;
    }

    /// Current internal engine phase.
    pub const fn phase(&self) -> &EnginePhase {
        &self.phase
    }

    /// Currently active auto-switched game profile ID, if any.
    pub fn active_profile_id(&self) -> Option<&str> {
        match &self.phase {
            EnginePhase::Active { profile_id, .. }
            | EnginePhase::PendingExit { profile_id, .. } => Some(profile_id.as_str()),
            EnginePhase::PendingSwitch {
                current_profile_id, ..
            } => Some(current_profile_id.as_str()),
            EnginePhase::Idle | EnginePhase::PendingLaunch { .. } => None,
        }
    }

    /// Currently running detected game executable name, if any.
    ///
    /// Returns `None` during [`EnginePhase::PendingExit`] since the game process is absent.
    pub fn detected_game(&self) -> Option<&str> {
        match &self.phase {
            EnginePhase::Active { executable, .. } => Some(executable.as_str()),
            EnginePhase::PendingSwitch {
                current_executable, ..
            } => Some(current_executable.as_str()),
            EnginePhase::Idle
            | EnginePhase::PendingLaunch { .. }
            | EnginePhase::PendingExit { .. } => None,
        }
    }

    /// Borrow the captured pre-game baseline snapshot while a game profile is active.
    pub const fn baseline(&self) -> Option<&BaselineSnapshot> {
        self.baseline.as_ref()
    }

    /// Notify the engine that the user manually changed hardware settings (thermal mode, G-Mode,
    /// GPU OC, TCC, power boost, or RGB).
    ///
    /// Returns `true` if a game profile was active and is now marked as manually overridden.
    pub fn notify_manual_override(&mut self) -> bool {
        if self.active_profile_id().is_some() {
            self.manual_override_active = true;
            true
        } else {
            false
        }
    }

    /// Explicitly clear the manual override flag so automatic baseline revert resumes.
    pub fn clear_manual_override(&mut self) {
        self.manual_override_active = false;
    }

    /// Returns `true` if a manual override has been explicitly recorded during the active game session.
    pub const fn is_manual_override_active(&self) -> bool {
        self.manual_override_active
    }

    /// Manually activate a profile right now.
    ///
    /// If an automatic game profile is currently active, this marks a manual override so
    /// automatic exit revert respects the user's explicit selection (when `respect_manual_override`
    /// is enabled). If idle, updates the tracked user RGB baseline if `profile.rgb_override` is set.
    pub fn activate_profile_manually(
        &mut self,
        profile: &GameProfile,
        backend: &dyn HardwareBackend,
    ) -> ProfileApplyReport {
        if self.active_profile_id().is_some() {
            self.manual_override_active = true;
        } else if let Some(rgb) = &profile.rgb_override {
            self.current_user_rgb = Some(rgb.clone());
        }
        apply_profile_to_backend(profile, backend)
    }

    /// Immediately restore the captured baseline (if any) and reset the engine to [`EnginePhase::Idle`].
    ///
    /// Intended for clean application shutdown or an explicit "Restore Baseline" user action.
    pub fn force_revert_to_baseline(
        &mut self,
        backend: &dyn HardwareBackend,
    ) -> Option<ProfileApplyReport> {
        self.phase = EnginePhase::Idle;
        self.expected_active = None;
        self.manual_override_active = false;
        let baseline = self.baseline.take()?;
        Some(restore_baseline_to_backend(&baseline, backend))
    }

    /// Poll `watcher` at the current system timestamp (`Instant::now()`) and advance the state machine.
    pub fn poll(
        &mut self,
        watcher: &dyn GameWatcher,
        profiles: &[GameProfile],
        backend: &dyn HardwareBackend,
    ) -> CoreResult<ProfileTransition> {
        self.poll_at(Instant::now(), watcher, profiles, backend)
    }

    /// Deterministic poll using an explicit timestamp `now` (ideal for unit tests and daemon loops).
    pub fn poll_at(
        &mut self,
        now: Instant,
        watcher: &dyn GameWatcher,
        profiles: &[GameProfile],
        backend: &dyn HardwareBackend,
    ) -> CoreResult<ProfileTransition> {
        if !self.config.auto_switch_enabled {
            return Ok(ProfileTransition::NoChange);
        }

        let running = watcher.running_process_names()?;
        let best = resolve_highest_priority_match(profiles, &running, &self.priority_order);

        match self.phase.clone() {
            EnginePhase::Idle => match best {
                None => Ok(ProfileTransition::NoChange),
                Some((profile, exe)) => {
                    if self.config.launch_debounce.is_zero() {
                        Ok(self.activate_from_idle(now, profile, exe, backend))
                    } else {
                        self.phase = EnginePhase::PendingLaunch {
                            profile_id: profile.id.clone(),
                            executable: exe.clone(),
                            first_seen: now,
                        };
                        Ok(ProfileTransition::LaunchDebouncing {
                            profile_id: profile.id.clone(),
                            executable: exe,
                            elapsed: Duration::ZERO,
                            required: self.config.launch_debounce,
                        })
                    }
                }
            },

            EnginePhase::PendingLaunch {
                profile_id,
                first_seen,
                ..
            } => match best {
                None => {
                    self.phase = EnginePhase::Idle;
                    Ok(ProfileTransition::LaunchCancelled { profile_id })
                }
                Some((matched, exe)) if matched.id == profile_id => {
                    let elapsed = now.saturating_duration_since(first_seen);
                    if elapsed >= self.config.launch_debounce {
                        Ok(self.activate_from_idle(now, matched, exe, backend))
                    } else {
                        Ok(ProfileTransition::LaunchDebouncing {
                            profile_id,
                            executable: exe,
                            elapsed,
                            required: self.config.launch_debounce,
                        })
                    }
                }
                Some((matched, exe)) => {
                    if self.config.launch_debounce.is_zero() {
                        Ok(self.activate_from_idle(now, matched, exe, backend))
                    } else {
                        self.phase = EnginePhase::PendingLaunch {
                            profile_id: matched.id.clone(),
                            executable: exe.clone(),
                            first_seen: now,
                        };
                        Ok(ProfileTransition::LaunchDebouncing {
                            profile_id: matched.id.clone(),
                            executable: exe,
                            elapsed: Duration::ZERO,
                            required: self.config.launch_debounce,
                        })
                    }
                }
            },

            EnginePhase::Active {
                profile_id,
                executable,
                activated_at,
            } => match best {
                Some((matched, _)) if matched.id == profile_id => Ok(ProfileTransition::NoChange),
                None => {
                    if self.config.exit_debounce.is_zero() {
                        Ok(self.finalize_exit(profile_id, backend))
                    } else {
                        self.phase = EnginePhase::PendingExit {
                            profile_id: profile_id.clone(),
                            executable,
                            activated_at,
                            missing_since: now,
                        };
                        Ok(ProfileTransition::ExitDebouncing {
                            profile_id,
                            elapsed: Duration::ZERO,
                            required: self.config.exit_debounce,
                        })
                    }
                }
                Some((matched, next_exe)) => {
                    if self.config.launch_debounce.is_zero() {
                        Ok(self.switch_active_profile(now, profile_id, matched, next_exe, backend))
                    } else {
                        self.phase = EnginePhase::PendingSwitch {
                            current_profile_id: profile_id,
                            current_executable: executable,
                            activated_at,
                            next_profile_id: matched.id.clone(),
                            next_executable: next_exe.clone(),
                            next_first_seen: now,
                        };
                        Ok(ProfileTransition::LaunchDebouncing {
                            profile_id: matched.id.clone(),
                            executable: next_exe,
                            elapsed: Duration::ZERO,
                            required: self.config.launch_debounce,
                        })
                    }
                }
            },

            EnginePhase::PendingExit {
                profile_id,
                executable,
                activated_at,
                missing_since,
            } => match best {
                Some((matched, exe)) if matched.id == profile_id => {
                    // Game reappeared inside exit debounce window -> cancel revert with zero flapping!
                    self.phase = EnginePhase::Active {
                        profile_id: profile_id.clone(),
                        executable: exe,
                        activated_at,
                    };
                    Ok(ProfileTransition::ExitCancelled { profile_id })
                }
                None => {
                    let elapsed = now.saturating_duration_since(missing_since);
                    if elapsed >= self.config.exit_debounce {
                        Ok(self.finalize_exit(profile_id, backend))
                    } else {
                        Ok(ProfileTransition::ExitDebouncing {
                            profile_id,
                            elapsed,
                            required: self.config.exit_debounce,
                        })
                    }
                }
                Some((matched, next_exe)) => {
                    if self.config.launch_debounce.is_zero() {
                        Ok(self.switch_active_profile(now, profile_id, matched, next_exe, backend))
                    } else {
                        self.phase = EnginePhase::PendingSwitch {
                            current_profile_id: profile_id,
                            current_executable: executable,
                            activated_at,
                            next_profile_id: matched.id.clone(),
                            next_executable: next_exe.clone(),
                            next_first_seen: now,
                        };
                        Ok(ProfileTransition::LaunchDebouncing {
                            profile_id: matched.id.clone(),
                            executable: next_exe,
                            elapsed: Duration::ZERO,
                            required: self.config.launch_debounce,
                        })
                    }
                }
            },

            EnginePhase::PendingSwitch {
                current_profile_id,
                current_executable,
                activated_at,
                next_profile_id,
                next_first_seen,
                ..
            } => match best {
                Some((matched, exe)) if matched.id == next_profile_id => {
                    let elapsed = now.saturating_duration_since(next_first_seen);
                    if elapsed >= self.config.launch_debounce {
                        Ok(self.switch_active_profile(
                            now,
                            current_profile_id,
                            matched,
                            exe,
                            backend,
                        ))
                    } else {
                        Ok(ProfileTransition::LaunchDebouncing {
                            profile_id: next_profile_id,
                            executable: exe,
                            elapsed,
                            required: self.config.launch_debounce,
                        })
                    }
                }
                Some((matched, exe)) if matched.id == current_profile_id => {
                    self.phase = EnginePhase::Active {
                        profile_id: current_profile_id,
                        executable: exe,
                        activated_at,
                    };
                    Ok(ProfileTransition::LaunchCancelled {
                        profile_id: next_profile_id,
                    })
                }
                None => {
                    if self.config.exit_debounce.is_zero() {
                        Ok(self.finalize_exit(current_profile_id, backend))
                    } else {
                        self.phase = EnginePhase::PendingExit {
                            profile_id: current_profile_id.clone(),
                            executable: current_executable,
                            activated_at,
                            missing_since: now,
                        };
                        Ok(ProfileTransition::ExitDebouncing {
                            profile_id: current_profile_id,
                            elapsed: Duration::ZERO,
                            required: self.config.exit_debounce,
                        })
                    }
                }
                Some((matched, exe)) => {
                    if self.config.launch_debounce.is_zero() {
                        Ok(self.switch_active_profile(
                            now,
                            current_profile_id,
                            matched,
                            exe,
                            backend,
                        ))
                    } else {
                        self.phase = EnginePhase::PendingSwitch {
                            current_profile_id,
                            current_executable,
                            activated_at,
                            next_profile_id: matched.id.clone(),
                            next_executable: exe.clone(),
                            next_first_seen: now,
                        };
                        Ok(ProfileTransition::LaunchDebouncing {
                            profile_id: matched.id.clone(),
                            executable: exe,
                            elapsed: Duration::ZERO,
                            required: self.config.launch_debounce,
                        })
                    }
                }
            },
        }
    }

    fn activate_from_idle(
        &mut self,
        now: Instant,
        profile: &GameProfile,
        executable: String,
        backend: &dyn HardwareBackend,
    ) -> ProfileTransition {
        let baseline = capture_baseline(backend, self.current_user_rgb.clone());
        self.baseline = Some(baseline);
        self.manual_override_active = false;

        let report = apply_profile_to_backend(profile, backend);
        self.expected_active = Some(ExpectedActiveHardware::capture(backend));
        self.phase = EnginePhase::Active {
            profile_id: profile.id.clone(),
            executable: executable.clone(),
            activated_at: now,
        };

        ProfileTransition::Activated {
            profile_id: profile.id.clone(),
            executable,
            report,
        }
    }

    fn switch_active_profile(
        &mut self,
        now: Instant,
        from_profile_id: String,
        next_profile: &GameProfile,
        executable: String,
        backend: &dyn HardwareBackend,
    ) -> ProfileTransition {
        let mut cleanup_warnings = Vec::new();

        // Preserve original pre-game baseline; reset fields that the next profile does not override
        // so Game 1's OC, TCC, or RGB never bleed into Game 2.
        if let Some(baseline) = &self.baseline {
            if !next_profile.apply_gpu_oc {
                let oc_res = if baseline.gpu_oc.is_stock() || !backend.is_on_ac_power() {
                    backend.overclock().reset_gpu_oc()
                } else {
                    backend
                        .overclock()
                        .apply_gpu_oc(baseline.gpu_oc)
                        .map(|_| ())
                };
                if let Err(err) = oc_res {
                    cleanup_warnings.push(format!(
                        "resetting GPU OC during game profile switch failed: {err}"
                    ));
                }
            }

            if next_profile.tcc_offset_c.is_none() {
                if let Some(tcc) = baseline.tcc_offset_c {
                    if let Err(err) = backend.thermal().set_tcc_offset(tcc) {
                        cleanup_warnings.push(format!(
                            "restoring TCC offset during game profile switch failed: {err}"
                        ));
                    }
                }
            }

            if next_profile.rgb_override.is_none() {
                if let Some(rgb) = &baseline.rgb_state {
                    if let Err(err) = backend.rgb().apply_state(rgb) {
                        cleanup_warnings.push(format!(
                            "restoring RGB during game profile switch failed: {err}"
                        ));
                    }
                }
            }
        }

        let mut report = apply_profile_to_backend(next_profile, backend);
        if !cleanup_warnings.is_empty() {
            cleanup_warnings.extend(report.warnings);
            report.warnings = cleanup_warnings;
        }

        self.manual_override_active = false;
        self.expected_active = Some(ExpectedActiveHardware::capture(backend));
        self.phase = EnginePhase::Active {
            profile_id: next_profile.id.clone(),
            executable: executable.clone(),
            activated_at: now,
        };

        ProfileTransition::Switched {
            from_profile_id,
            to_profile_id: next_profile.id.clone(),
            executable,
            report,
        }
    }

    fn finalize_exit(
        &mut self,
        previous_profile_id: String,
        backend: &dyn HardwareBackend,
    ) -> ProfileTransition {
        let hw_diverged = self
            .expected_active
            .as_ref()
            .is_some_and(|expected| expected.has_diverged(backend));
        let manual_override = self.manual_override_active || hw_diverged;

        let baseline = self.baseline.take();
        self.expected_active = None;
        self.manual_override_active = false;
        self.phase = EnginePhase::Idle;

        if manual_override && self.config.respect_manual_override {
            return ProfileTransition::ExitPreservedManualOverride {
                previous_profile_id,
            };
        }

        let report = match baseline {
            Some(snapshot) => restore_baseline_to_backend(&snapshot, backend),
            None => ProfileApplyReport::new("baseline"),
        };

        ProfileTransition::RevertedToBaseline {
            previous_profile_id,
            report,
        }
    }
}

/// Select the highest-priority enabled [`GameProfile`] matching any process in `running_processes`.
///
/// Priority order:
/// 1. Explicit `priority_order` (earlier ID = higher priority).
/// 2. Slice order in `profiles` (earlier index = higher priority).
pub fn resolve_highest_priority_match<'a>(
    profiles: &'a [GameProfile],
    running_processes: &[String],
    priority_order: &[String],
) -> Option<(&'a GameProfile, String)> {
    let matches = match_all_profiles(profiles, running_processes);
    if matches.is_empty() {
        return None;
    }

    matches
        .into_iter()
        .enumerate()
        .min_by_key(|(match_idx, (profile, _))| {
            match priority_order.iter().position(|id| id == &profile.id) {
                Some(explicit_rank) => (0usize, explicit_rank),
                None => (1usize, *match_idx),
            }
        })
        .map(|(_, pair)| pair)
}
