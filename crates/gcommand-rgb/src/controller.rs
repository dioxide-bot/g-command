//! Mockable USB HID transport trait, strict device classification, and [`HidRgbController`]
//! implementing [`gcommand_core::RgbController`] for AlienFX V4, Darfon V5, and graceful
//! single-color EC / absent fallbacks.

use std::sync::Mutex;

use gcommand_core::{
    clamp_rgb_brightness, default_zone_config_for_model, CoreError, CoreResult, RgbColor,
    RgbController, RgbDeviceCapabilities, RgbEffect, RgbHardwareKind, RgbState, RgbZoneConfig,
};

use crate::alienfx_v4::{
    self, ALIENFX_VID, REPORT_LEN as V4_REPORT_LEN, V4_BUSY_MAX_RETRIES, V4_BUSY_RETRY_DELAY_MS,
    V4_PID_0551_PACING_DELAY_MS,
};
use crate::darfon_v5::{
    self, DarfonZoneMap, DARFON_USAGE, DARFON_VID, G16_KEY_COUNT, REPORT_LEN as V5_REPORT_LEN,
};
use crate::effects::{
    render_effect_frame, FrameDeduplicator, IdentifyZonesSequence, DEFAULT_ZONE_COUNT,
};

/// Metadata collected from Windows HID enumeration (`HidD_GetAttributes` + `HidP_GetCaps`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HidDeviceInfo {
    pub vid: u16,
    pub pid: u16,
    pub usage_page: u16,
    pub usage: u16,
    pub input_report_byte_length: u16,
    pub output_report_byte_length: u16,
    pub feature_report_byte_length: u16,
    pub device_path: String,
}

/// Returns `true` if `usage_page` lies in the HID Vendor-Defined range (`0xFF00..=0xFFFF`).
///
/// Rejects standard input pages such as `0x0001` (Generic Desktop keyboard/mouse) and
/// `0x000C` (Consumer Control) so G-Command never opens or writes to non-RGB interfaces.
pub const fn is_vendor_usage_page(usage_page: u16) -> bool {
    usage_page >= 0xFF00
}

/// Strictly classify a discovered HID interface against verified Dell G-Series RGB descriptors.
///
/// Per `HARDWARE_SPEC.md` §2.1 & §2.2:
/// - **AlienFX V4**: `VID == 0x187C`, `PID ∈ {0x0550, 0x0551}`, vendor `UsagePage >= 0xFF00`,
///   and `OutputReportByteLength == 34`.
/// - **Darfon V5**: `VID == 0x0D62`, verified Darfon `PID` (e.g., `0xCCBC`), vendor
///   `UsagePage >= 0xFF00`, `Usage == 0x00CC`, `OutputReportByteLength == 0`, and
///   `FeatureReportByteLength == 64`.
pub fn classify_hid_device(info: &HidDeviceInfo) -> Option<RgbHardwareKind> {
    if !is_vendor_usage_page(info.usage_page) {
        return None;
    }

    if info.vid == ALIENFX_VID
        && alienfx_v4::is_known_v4_pid(info.pid)
        && info.output_report_byte_length == V4_REPORT_LEN as u16
    {
        return Some(RgbHardwareKind::AlienFxV4);
    }

    if info.vid == DARFON_VID
        && darfon_v5::is_known_darfon_pid(info.pid)
        && info.usage == DARFON_USAGE
        && info.output_report_byte_length == 0
        && info.feature_report_byte_length == V5_REPORT_LEN as u16
    {
        return Some(RgbHardwareKind::DarfonV5);
    }

    None
}

/// Returns `true` when the DMI model string identifies a Dell G-Series laptop.
pub fn is_dell_g_series_model(dmi_model: &str) -> bool {
    let lower = dmi_model.to_ascii_lowercase();
    lower.contains("g15")
        || lower.contains("g16")
        || lower.contains("g7 ")
        || lower.contains("g5 ")
        || lower.contains("g3 ")
}

/// Build [`RgbDeviceCapabilities`] from an optional classified [`HidDeviceInfo`] and DMI model.
///
/// When no RGB USB HID interface is present, falls back gracefully to
/// [`RgbHardwareKind::SingleColorEc`] on Dell G-Series models (single-color `Fn+F5` EC
/// backlight) or [`RgbHardwareKind::None`] otherwise.
pub fn capabilities_for_device(
    info: Option<&HidDeviceInfo>,
    dmi_model: &str,
) -> RgbDeviceCapabilities {
    let dmi_zones = default_zone_config_for_model(dmi_model).zone_ids;

    if let Some(dev) = info {
        match classify_hid_device(dev) {
            Some(RgbHardwareKind::AlienFxV4) => {
                return RgbDeviceCapabilities {
                    hardware_kind: RgbHardwareKind::AlienFxV4,
                    protocol_name: format!("AlienFX V4 (4-Zone STM32, PID 0x{:04X})", dev.pid),
                    vid: Some(dev.vid),
                    pid: Some(dev.pid),
                    zone_count: DEFAULT_ZONE_COUNT as u8,
                    supports_per_key: false,
                    supports_hardware_effects: true,
                    supports_flash_save: true,
                    skip_wait_for_busy: alienfx_v4::should_skip_wait_for_busy(dev.pid),
                    default_zone_ids: dmi_zones,
                };
            }
            Some(RgbHardwareKind::DarfonV5) => {
                return RgbDeviceCapabilities {
                    hardware_kind: RgbHardwareKind::DarfonV5,
                    protocol_name: format!("Darfon API V5 (Per-Key RGB, PID 0x{:04X})", dev.pid),
                    vid: Some(dev.vid),
                    pid: Some(dev.pid),
                    zone_count: G16_KEY_COUNT as u8,
                    supports_per_key: true,
                    supports_hardware_effects: true,
                    supports_flash_save: false,
                    skip_wait_for_busy: false,
                    default_zone_ids: [0, 1, 2, 3],
                };
            }
            _ => {}
        }
    }

    if is_dell_g_series_model(dmi_model) {
        RgbDeviceCapabilities {
            hardware_kind: RgbHardwareKind::SingleColorEc,
            protocol_name: "Single-Color EC Backlight (Fn+F5)".to_string(),
            vid: None,
            pid: None,
            zone_count: 0,
            supports_per_key: false,
            supports_hardware_effects: false,
            supports_flash_save: false,
            skip_wait_for_busy: false,
            default_zone_ids: dmi_zones,
        }
    } else {
        RgbDeviceCapabilities {
            hardware_kind: RgbHardwareKind::None,
            protocol_name: "None".to_string(),
            vid: None,
            pid: None,
            zone_count: 0,
            supports_per_key: false,
            supports_hardware_effects: false,
            supports_flash_save: false,
            skip_wait_for_busy: false,
            default_zone_ids: dmi_zones,
        }
    }
}

/// Low-level USB HID transport abstraction (real Win32 `hid.dll` or Linux test mock).
pub trait HidTransport: Send + Sync {
    /// Descriptor of the opened HID interface, or `None` when operating in fallback mode.
    fn device_info(&self) -> Option<&HidDeviceInfo>;

    /// Send an Output Report (`HidD_SetOutputReport`, Byte 0 = Report ID).
    fn set_output_report(&self, report: &[u8]) -> CoreResult<()>;

    /// Read an Input Report (`HidD_GetInputReport`, caller sets Byte 0 = Report ID).
    fn get_input_report(&self, buf: &mut [u8]) -> CoreResult<()>;

    /// Send a Feature Report (`HidD_SetFeature`, Byte 0 = Report ID).
    fn set_feature_report(&self, report: &[u8]) -> CoreResult<()>;

    /// Read a Feature Report (`HidD_GetFeature`, caller sets Byte 0 = Report ID).
    fn get_feature_report(&self, buf: &mut [u8]) -> CoreResult<()>;

    /// Sleep between HID commands/polls (overridable in mocks for instant unit tests).
    fn sleep_ms(&self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

/// No-op fallback transport used when no supported USB HID RGB device is present.
#[derive(Debug, Default, Clone, Copy)]
pub struct NullHidTransport;

impl HidTransport for NullHidTransport {
    fn device_info(&self) -> Option<&HidDeviceInfo> {
        None
    }

    fn set_output_report(&self, _report: &[u8]) -> CoreResult<()> {
        Err(CoreError::HardwareUnavailable(
            "no USB HID RGB device connected".to_string(),
        ))
    }

    fn get_input_report(&self, _buf: &mut [u8]) -> CoreResult<()> {
        Err(CoreError::HardwareUnavailable(
            "no USB HID RGB device connected".to_string(),
        ))
    }

    fn set_feature_report(&self, _report: &[u8]) -> CoreResult<()> {
        Err(CoreError::HardwareUnavailable(
            "no USB HID RGB device connected".to_string(),
        ))
    }

    fn get_feature_report(&self, _buf: &mut [u8]) -> CoreResult<()> {
        Err(CoreError::HardwareUnavailable(
            "no USB HID RGB device connected".to_string(),
        ))
    }

    fn sleep_ms(&self, _ms: u64) {}
}

#[derive(Debug, Default)]
struct ControllerCache {
    dedup: FrameDeduplicator,
    last_brightness: Option<u8>,
    darfon_hw_effect_active: bool,
}

/// Unified AlienFX V4 & Darfon V5 USB HID RGB lighting controller.
///
/// Generic over [`HidTransport`] so the complete protocol state machine (including
/// busy-wait skipping for `PID 0x0551`, inverted V4 brightness, Darfon 15-key chunking,
/// hardware vs. software effects, and frame deduplication) is unit-tested on Linux.
#[derive(Debug)]
pub struct HidRgbController<T: HidTransport> {
    transport: T,
    capabilities: RgbDeviceCapabilities,
    darfon_zones: DarfonZoneMap,
    cache: Mutex<ControllerCache>,
}

impl<T: HidTransport> HidRgbController<T> {
    /// Construct a controller bound to `transport` using `dmi_model` for default zone heuristics.
    pub fn new(transport: T, dmi_model: &str) -> Self {
        let capabilities = capabilities_for_device(transport.device_info(), dmi_model);
        Self {
            transport,
            capabilities,
            darfon_zones: DarfonZoneMap::g16_7630(),
            cache: Mutex::new(ControllerCache::default()),
        }
    }

    /// Access the underlying transport (useful for mock packet inspection in tests).
    pub fn transport(&self) -> &T {
        &self.transport
    }

    /// Cached [`RgbDeviceCapabilities`] determined from the transport descriptor & DMI model.
    pub fn capabilities(&self) -> &RgbDeviceCapabilities {
        &self.capabilities
    }

    /// Override the Darfon per-key-to-4-zone map if a custom matrix layout is needed.
    pub fn with_darfon_zone_map(mut self, zone_map: DarfonZoneMap) -> Self {
        self.darfon_zones = zone_map;
        self
    }

    fn lock_cache(&self) -> CoreResult<std::sync::MutexGuard<'_, ControllerCache>> {
        self.cache
            .lock()
            .map_err(|_| CoreError::Internal("RGB controller cache lock poisoned".to_string()))
    }

    /// AlienFX V4 readiness guard:
    /// - For `PID 0x0551` (`skip_wait_for_busy == true`), skips `HidD_GetInputReport` polling
    ///   and uses a short 15 ms pacing delay per `HARDWARE_SPEC.md` §2.3.
    /// - For `PID 0x0550`, polls `HidD_GetInputReport` until `buf[2] != 0x22` (`BUSY`),
    ///   sleeping 20 ms between retries.
    fn v4_wait_ready(&self) -> CoreResult<()> {
        if self.capabilities.skip_wait_for_busy {
            self.transport.sleep_ms(V4_PID_0551_PACING_DELAY_MS);
            return Ok(());
        }

        let mut buf = [0u8; V4_REPORT_LEN];
        for _ in 0..V4_BUSY_MAX_RETRIES {
            buf.fill(0);
            buf[0] = alienfx_v4::REPORT_ID;
            self.transport.get_input_report(&mut buf)?;
            if !alienfx_v4::is_busy(&buf) {
                return Ok(());
            }
            self.transport.sleep_ms(V4_BUSY_RETRY_DELAY_MS);
        }

        Err(CoreError::HidError(
            "AlienFX V4 controller remained busy after maximum retries".to_string(),
        ))
    }

    fn send_v4_packets(&self, packets: &[alienfx_v4::V4Packet]) -> CoreResult<()> {
        for pkt in packets {
            self.transport.set_output_report(pkt)?;
        }
        Ok(())
    }

    fn send_v5_packets(&self, packets: &[darfon_v5::V5Packet]) -> CoreResult<()> {
        for pkt in packets {
            self.transport.set_feature_report(pkt)?;
        }
        Ok(())
    }

    fn darfon_clear_hw_effect_if_active(&self) -> CoreResult<()> {
        let should_clear = self.lock_cache()?.darfon_hw_effect_active;
        if should_clear {
            let clear_pkts = darfon_v5::encode_clear_effect_sequence();
            self.send_v5_packets(&clear_pkts)?;
            self.lock_cache()?.darfon_hw_effect_active = false;
        }
        Ok(())
    }

    fn unsupported_fallback_err(&self) -> CoreError {
        match self.capabilities.hardware_kind {
            RgbHardwareKind::SingleColorEc => CoreError::UnsupportedFeature(
                "single-color EC keyboard backlight is controlled via Fn+F5 (no USB HID RGB)"
                    .to_string(),
            ),
            _ => CoreError::HardwareUnavailable(
                "no supported Dell AlienFX V4 or Darfon V5 RGB HID device found".to_string(),
            ),
        }
    }

    /// Immediately light Zone 1 Red, Zone 2 Green, Zone 3 Blue, Zone 4 Amber so users
    /// can visually confirm `[8, 9, 10, 11]` vs `[0, 1, 2, 3]` zone ID mapping.
    pub fn identify_zones(&self, zone_config: &RgbZoneConfig) -> CoreResult<()> {
        self.lock_cache()?.dedup.invalidate();
        let colors = IdentifyZonesSequence::all_four_colors();
        self.apply_frame(&colors, 100, zone_config)
    }

    /// Render and transmit one tick of a software-driven [`RgbEffect`] (e.g., `Wave`,
    /// `TempReactive`, `Spectrum`, `Breathing`) with automatic frame deduplication.
    ///
    /// Returns `Ok(true)` if a new USB HID frame was transmitted, or `Ok(false)` if skipped
    /// because the rendered colors and brightness matched the previous frame.
    pub fn tick_software_effect(
        &self,
        effect: &RgbEffect,
        brightness: u8,
        zone_config: &RgbZoneConfig,
        elapsed_ms: u64,
        temp_c: Option<f32>,
    ) -> CoreResult<bool> {
        let frame = render_effect_frame(effect, elapsed_ms, temp_c, DEFAULT_ZONE_COUNT);
        let clamped_b = clamp_rgb_brightness(brightness);
        let changed = {
            let mut cache = self.lock_cache()?;
            cache
                .dedup
                .should_send(&frame, clamped_b, zone_config.zone_ids)
        };
        if !changed {
            return Ok(false);
        }
        // Invalidate and re-apply cleanly through the hardware dispatch path.
        self.apply_frame_unchecked(&frame, clamped_b, zone_config)?;
        Ok(true)
    }

    /// Apply a native per-key RGB frame on Darfon V5 keyboards (e.g., Dell G16 7630).
    pub fn apply_per_key_frame(&self, keys: &[(u8, RgbColor)], brightness: u8) -> CoreResult<()> {
        if self.capabilities.hardware_kind != RgbHardwareKind::DarfonV5 {
            return Err(CoreError::UnsupportedFeature(
                "per-key RGB frames require a Darfon API V5 keyboard".to_string(),
            ));
        }

        self.darfon_clear_hw_effect_if_active()?;
        let clamped_b = clamp_rgb_brightness(brightness);
        let pkts = darfon_v5::encode_per_key_frame(keys);
        self.send_v5_packets(&pkts)?;

        let need_brightness = self.lock_cache()?.last_brightness != Some(clamped_b);
        if need_brightness {
            let b_pkts = darfon_v5::encode_brightness(clamped_b);
            self.send_v5_packets(&b_pkts)?;
            self.lock_cache()?.last_brightness = Some(clamped_b);
        }
        self.lock_cache()?.dedup.invalidate();
        Ok(())
    }

    /// Save an [`RgbEffect`] to AlienFX V4 MCU flash slot `(0x00, 0x61)` so lighting
    /// persists across reboots.
    pub fn save_to_flash(&self, effect: &RgbEffect, zone_config: &RgbZoneConfig) -> CoreResult<()> {
        if self.capabilities.hardware_kind != RgbHardwareKind::AlienFxV4 {
            return Err(CoreError::UnsupportedFeature(
                "MCU flash save is only supported on AlienFX V4 controllers".to_string(),
            ));
        }

        let pkts =
            alienfx_v4::encode_save_to_flash(effect, &zone_config.zone_ids).ok_or_else(|| {
                CoreError::UnsupportedFeature(
                    "this software-driven RGB effect cannot be saved to MCU flash".to_string(),
                )
            })?;
        self.v4_wait_ready()?;
        self.send_v4_packets(&pkts)?;
        self.lock_cache()?.dedup.invalidate();
        Ok(())
    }

    fn apply_frame_unchecked(
        &self,
        colors: &[RgbColor],
        clamped_brightness: u8,
        zone_config: &RgbZoneConfig,
    ) -> CoreResult<()> {
        match self.capabilities.hardware_kind {
            RgbHardwareKind::AlienFxV4 => {
                self.v4_wait_ready()?;
                let color_pkts = alienfx_v4::encode_static_frame(colors, &zone_config.zone_ids);
                self.send_v4_packets(&color_pkts)?;

                let need_brightness =
                    self.lock_cache()?.last_brightness != Some(clamped_brightness);
                if need_brightness {
                    let b_pkts =
                        alienfx_v4::encode_brightness(clamped_brightness, &zone_config.zone_ids);
                    self.send_v4_packets(&b_pkts)?;
                    self.lock_cache()?.last_brightness = Some(clamped_brightness);
                }
                Ok(())
            }
            RgbHardwareKind::DarfonV5 => {
                self.darfon_clear_hw_effect_if_active()?;
                let frame_pkts = self.darfon_zones.encode_four_zone_frame(colors);
                self.send_v5_packets(&frame_pkts)?;

                let need_brightness =
                    self.lock_cache()?.last_brightness != Some(clamped_brightness);
                if need_brightness {
                    let b_pkts = darfon_v5::encode_brightness(clamped_brightness);
                    self.send_v5_packets(&b_pkts)?;
                    self.lock_cache()?.last_brightness = Some(clamped_brightness);
                }
                Ok(())
            }
            RgbHardwareKind::AlienFxLegacy
            | RgbHardwareKind::SingleColorEc
            | RgbHardwareKind::None => Err(self.unsupported_fallback_err()),
        }
    }
}

impl<T: HidTransport> RgbController for HidRgbController<T> {
    fn probe_device(&self) -> CoreResult<RgbDeviceCapabilities> {
        Ok(self.capabilities.clone())
    }

    fn apply_frame(
        &self,
        colors: &[RgbColor],
        brightness: u8,
        zone_config: &RgbZoneConfig,
    ) -> CoreResult<()> {
        let clamped_b = clamp_rgb_brightness(brightness);
        let should_send =
            self.lock_cache()?
                .dedup
                .should_send(colors, clamped_b, zone_config.zone_ids);
        if !should_send {
            return Ok(());
        }
        self.apply_frame_unchecked(colors, clamped_b, zone_config)
    }

    fn set_brightness(&self, brightness: u8, zone_config: &RgbZoneConfig) -> CoreResult<()> {
        let clamped_b = clamp_rgb_brightness(brightness);
        match self.capabilities.hardware_kind {
            RgbHardwareKind::AlienFxV4 => {
                let pkts = alienfx_v4::encode_brightness(clamped_b, &zone_config.zone_ids);
                self.send_v4_packets(&pkts)?;
                let mut cache = self.lock_cache()?;
                cache.last_brightness = Some(clamped_b);
                cache.dedup.invalidate();
                Ok(())
            }
            RgbHardwareKind::DarfonV5 => {
                let pkts = darfon_v5::encode_brightness(clamped_b);
                self.send_v5_packets(&pkts)?;
                let mut cache = self.lock_cache()?;
                cache.last_brightness = Some(clamped_b);
                cache.dedup.invalidate();
                Ok(())
            }
            RgbHardwareKind::AlienFxLegacy
            | RgbHardwareKind::SingleColorEc
            | RgbHardwareKind::None => Err(self.unsupported_fallback_err()),
        }
    }

    fn apply_state(&self, state: &RgbState) -> CoreResult<()> {
        self.lock_cache()?.dedup.invalidate();

        let clamped_b = clamp_rgb_brightness(state.brightness);
        if !state.enabled || matches!(state.effect, RgbEffect::Off) || clamped_b == 0 {
            return self.turn_off(&state.zone_config);
        }

        match self.capabilities.hardware_kind {
            RgbHardwareKind::AlienFxV4 => {
                if let Some(pkts) =
                    alienfx_v4::encode_hardware_effect(&state.effect, &state.zone_config.zone_ids)
                {
                    self.v4_wait_ready()?;
                    self.send_v4_packets(&pkts)?;
                    let b_pkts =
                        alienfx_v4::encode_brightness(clamped_b, &state.zone_config.zone_ids);
                    self.send_v4_packets(&b_pkts)?;
                    self.lock_cache()?.last_brightness = Some(clamped_b);
                    Ok(())
                } else {
                    let frame = render_effect_frame(&state.effect, 0, None, DEFAULT_ZONE_COUNT);
                    self.apply_frame(&frame, clamped_b, &state.zone_config)
                }
            }
            RgbHardwareKind::DarfonV5 => {
                if let Some(pkts) = darfon_v5::encode_hardware_effect(&state.effect) {
                    self.send_v5_packets(&pkts)?;
                    let b_pkts = darfon_v5::encode_brightness(clamped_b);
                    self.send_v5_packets(&b_pkts)?;
                    let mut cache = self.lock_cache()?;
                    cache.darfon_hw_effect_active = true;
                    cache.last_brightness = Some(clamped_b);
                    Ok(())
                } else {
                    let frame = render_effect_frame(&state.effect, 0, None, DEFAULT_ZONE_COUNT);
                    self.apply_frame(&frame, clamped_b, &state.zone_config)
                }
            }
            RgbHardwareKind::AlienFxLegacy
            | RgbHardwareKind::SingleColorEc
            | RgbHardwareKind::None => Err(self.unsupported_fallback_err()),
        }
    }

    fn turn_off(&self, zone_config: &RgbZoneConfig) -> CoreResult<()> {
        match self.capabilities.hardware_kind {
            RgbHardwareKind::AlienFxV4 => {
                let pkts = alienfx_v4::encode_brightness(0, &zone_config.zone_ids);
                self.send_v4_packets(&pkts)?;
                let mut cache = self.lock_cache()?;
                cache.last_brightness = Some(0);
                cache.dedup.invalidate();
                Ok(())
            }
            RgbHardwareKind::DarfonV5 => {
                self.darfon_clear_hw_effect_if_active()?;
                let pkts = darfon_v5::encode_brightness(0);
                self.send_v5_packets(&pkts)?;
                let mut cache = self.lock_cache()?;
                cache.last_brightness = Some(0);
                cache.dedup.invalidate();
                Ok(())
            }
            RgbHardwareKind::AlienFxLegacy
            | RgbHardwareKind::SingleColorEc
            | RgbHardwareKind::None => Err(self.unsupported_fallback_err()),
        }
    }

    fn probe_zone(&self, zone_id: u8, color: RgbColor) -> CoreResult<()> {
        self.lock_cache()?.dedup.invalidate();
        match self.capabilities.hardware_kind {
            RgbHardwareKind::AlienFxV4 => {
                let group: [u8; 4] = if zone_id < 4 {
                    alienfx_v4::G5_G7_DEFAULT_ZONES
                } else if (8..12).contains(&zone_id) {
                    alienfx_v4::G15_DEFAULT_ZONES
                } else {
                    self.capabilities.default_zone_ids
                };

                self.v4_wait_ready()?;
                let pkts = alienfx_v4::encode_probe_zone(zone_id, color, &group);
                self.send_v4_packets(&pkts)?;
                let b_pkts = alienfx_v4::encode_brightness(100, &[zone_id]);
                self.send_v4_packets(&b_pkts)?;
                self.lock_cache()?.last_brightness = Some(100);
                Ok(())
            }
            RgbHardwareKind::DarfonV5 => {
                self.darfon_clear_hw_effect_if_active()?;
                let virtual_zone = if zone_id < 4 {
                    usize::from(zone_id)
                } else if (8..12).contains(&zone_id) {
                    usize::from(zone_id - 8)
                } else {
                    usize::from(zone_id % 4)
                };
                let pkts = self.darfon_zones.encode_probe_zone(virtual_zone, color);
                self.send_v5_packets(&pkts)?;
                let b_pkts = darfon_v5::encode_brightness(100);
                self.send_v5_packets(&b_pkts)?;
                self.lock_cache()?.last_brightness = Some(100);
                Ok(())
            }
            RgbHardwareKind::AlienFxLegacy
            | RgbHardwareKind::SingleColorEc
            | RgbHardwareKind::None => Err(self.unsupported_fallback_err()),
        }
    }
}
