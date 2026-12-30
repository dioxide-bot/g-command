//! AlienFX API V4 (`VID 0x187C`, 34-byte Output Reports) and Darfon API V5 (`VID 0x0D62`,
//! 64-byte Feature Reports) USB HID RGB lighting engine for **G-Command**.
//!
//! 100% ring-3 user-mode using Microsoft inbox `hidclass.sys` (`hid.dll` + `setupapi.dll`)
//! with zero custom kernel drivers — fully compatible with Riot Vanguard and VAC.

pub mod alienfx_v4;
pub mod controller;
pub mod darfon_v5;
pub mod effects;
#[cfg(windows)]
pub mod hid_win;

pub use controller::{
    capabilities_for_device, classify_hid_device, is_dell_g_series_model, is_vendor_usage_page,
    HidDeviceInfo, HidRgbController, HidTransport, NullHidTransport,
};
pub use effects::{
    effect_requires_software_tick, hsv_to_rgb, render_color_cycle_frame, render_effect_frame,
    scale_color, speed_to_period_ms, FrameDeduplicator, IdentifyZonesFrame, IdentifyZonesSequence,
    SoftwareEffect, IDENTIFY_ZONE_COLORS,
};
pub use gcommand_core;

use gcommand_core::{CoreResult, RgbController};

/// Auto-discover and open the active Dell G-Series USB HID RGB controller.
///
/// - On Windows, enumerates present HID interfaces with strict `(VID, PID, UsagePage, Usage)`
///   filtering and opens the first verified AlienFX V4 or Darfon V5 interface.
/// - When no RGB HID interface exists (e.g., base single-color EC backlight or non-Windows),
///   returns a controller backed by [`NullHidTransport`] whose [`RgbController::probe_device`]
///   reports [`gcommand_core::RgbHardwareKind::SingleColorEc`] or
///   [`gcommand_core::RgbHardwareKind::None`] gracefully.
pub fn open_rgb_controller(dmi_model: &str) -> CoreResult<Box<dyn RgbController>> {
    #[cfg(windows)]
    {
        if let Some(transport) = hid_win::WinHidTransport::open_first_rgb_device()? {
            return Ok(Box::new(HidRgbController::new(transport, dmi_model)));
        }
    }

    Ok(Box::new(HidRgbController::new(NullHidTransport, dmi_model)))
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use gcommand_core::{
        CoreError, CoreResult, RgbColor, RgbController, RgbEffect, RgbHardwareKind, RgbState,
        RgbZoneConfig,
    };

    use super::*;

    /// Recorded USB HID transfer for byte-level verification on Linux.
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum HidCall {
        SetOutput(Vec<u8>),
        GetInput(usize),
        SetFeature(Vec<u8>),
        GetFeature(usize),
        SleepMs(u64),
    }

    /// Thread-safe mock `HidTransport` capturing every packet & sleep call instantaneously.
    #[derive(Debug)]
    struct MockHidTransport {
        info: Option<HidDeviceInfo>,
        calls: Mutex<Vec<HidCall>>,
        input_responses: Mutex<VecDeque<Vec<u8>>>,
        feature_responses: Mutex<VecDeque<Vec<u8>>>,
    }

    impl MockHidTransport {
        fn new(info: Option<HidDeviceInfo>) -> Self {
            Self {
                info,
                calls: Mutex::new(Vec::new()),
                input_responses: Mutex::new(VecDeque::new()),
                feature_responses: Mutex::new(VecDeque::new()),
            }
        }

        fn alienfx_v4(pid: u16) -> Self {
            Self::new(Some(HidDeviceInfo {
                vid: alienfx_v4::ALIENFX_VID,
                pid,
                usage_page: 0xFF00,
                usage: 0x0001,
                input_report_byte_length: alienfx_v4::REPORT_LEN as u16,
                output_report_byte_length: alienfx_v4::REPORT_LEN as u16,
                feature_report_byte_length: 0,
                device_path: format!(r"\\?\hid#vid_187c&pid_{pid:04x}#mock"),
            }))
        }

        fn darfon_v5(pid: u16) -> Self {
            Self::new(Some(HidDeviceInfo {
                vid: darfon_v5::DARFON_VID,
                pid,
                usage_page: 0xFF01,
                usage: darfon_v5::DARFON_USAGE,
                input_report_byte_length: 0,
                output_report_byte_length: 0,
                feature_report_byte_length: darfon_v5::REPORT_LEN as u16,
                device_path: format!(r"\\?\hid#vid_0d62&pid_{pid:04x}#mock"),
            }))
        }

        fn push_input_status(&self, status: alienfx_v4::V4Status) {
            let mut pkt = vec![0u8; alienfx_v4::REPORT_LEN];
            pkt[0] = alienfx_v4::REPORT_ID;
            pkt[1] = alienfx_v4::PREAMBLE;
            pkt[2] = status.as_byte();
            self.input_responses.lock().unwrap().push_back(pkt);
        }

        fn calls(&self) -> Vec<HidCall> {
            self.calls.lock().unwrap().clone()
        }

        fn clear_calls(&self) {
            self.calls.lock().unwrap().clear();
        }

        fn output_packets(&self) -> Vec<Vec<u8>> {
            self.calls()
                .into_iter()
                .filter_map(|c| match c {
                    HidCall::SetOutput(b) => Some(b),
                    _ => None,
                })
                .collect()
        }

        fn feature_packets(&self) -> Vec<Vec<u8>> {
            self.calls()
                .into_iter()
                .filter_map(|c| match c {
                    HidCall::SetFeature(b) => Some(b),
                    _ => None,
                })
                .collect()
        }
    }

    impl HidTransport for MockHidTransport {
        fn device_info(&self) -> Option<&HidDeviceInfo> {
            self.info.as_ref()
        }

        fn set_output_report(&self, report: &[u8]) -> CoreResult<()> {
            self.calls
                .lock()
                .unwrap()
                .push(HidCall::SetOutput(report.to_vec()));
            Ok(())
        }

        fn get_input_report(&self, buf: &mut [u8]) -> CoreResult<()> {
            self.calls
                .lock()
                .unwrap()
                .push(HidCall::GetInput(buf.len()));
            if let Some(resp) = self.input_responses.lock().unwrap().pop_front() {
                let n = buf.len().min(resp.len());
                buf[..n].copy_from_slice(&resp[..n]);
            } else if buf.len() >= 3 {
                // Default to Ready (0x21)
                buf[2] = alienfx_v4::V4Status::Ready.as_byte();
            }
            Ok(())
        }

        fn set_feature_report(&self, report: &[u8]) -> CoreResult<()> {
            self.calls
                .lock()
                .unwrap()
                .push(HidCall::SetFeature(report.to_vec()));
            Ok(())
        }

        fn get_feature_report(&self, buf: &mut [u8]) -> CoreResult<()> {
            self.calls
                .lock()
                .unwrap()
                .push(HidCall::GetFeature(buf.len()));
            if let Some(resp) = self.feature_responses.lock().unwrap().pop_front() {
                let n = buf.len().min(resp.len());
                buf[..n].copy_from_slice(&resp[..n]);
            }
            Ok(())
        }

        fn sleep_ms(&self, ms: u64) {
            self.calls.lock().unwrap().push(HidCall::SleepMs(ms));
        }
    }

    // --- 1. AlienFX API V4 Byte-Level Packet Tests ---

    #[test]
    fn alienfx_v4_reset_commit_and_static_cyan_exact_spec_bytes() {
        // Exact HARDWARE_SPEC.md §2.3 example:
        // Set all 4 G15 zones [8, 9, 10, 11] to Cyan #00E5FF.
        let pkts = alienfx_v4::encode_static_frame(&[RgbColor::CYAN], &[8, 9, 10, 11]);
        assert_eq!(pkts.len(), 4);

        for p in &pkts {
            assert_eq!(p.len(), 34);
            assert_eq!(p[0], 0x00, "V4 Report ID must be 0x00");
            assert_eq!(p[1], 0x03, "V4 Preamble must be 0x03");
        }

        // Packet 0: Remove live buffer (00 03 21 00 04 FF FF 00...)
        assert_eq!(&pkts[0][..7], &[0x00, 0x03, 0x21, 0x00, 0x04, 0xFF, 0xFF]);
        assert!(pkts[0][7..].iter().all(|&b| b == 0));

        // Packet 1: Start new live buffer (00 03 21 00 01 FF FF 00...)
        assert_eq!(&pkts[1][..7], &[0x00, 0x03, 0x21, 0x00, 0x01, 0xFF, 0xFF]);
        assert!(pkts[1][7..].iter().all(|&b| b == 0));

        // Packet 2: SetOneColor (00 03 27 00 E5 FF 00 04 08 09 0A 0B 00...)
        assert_eq!(
            &pkts[2][..12],
            &[0x00, 0x03, 0x27, 0x00, 0xE5, 0xFF, 0x00, 0x04, 0x08, 0x09, 0x0A, 0x0B]
        );
        assert!(pkts[2][12..].iter().all(|&b| b == 0));

        // Packet 3: Commit/Play (00 03 21 00 03 FF FF 00...)
        assert_eq!(&pkts[3][..7], &[0x00, 0x03, 0x21, 0x00, 0x03, 0xFF, 0xFF]);
        assert!(pkts[3][7..].iter().all(|&b| b == 0));
    }

    #[test]
    fn alienfx_v4_four_distinct_colors_g5_g7_zones_and_26_zone_chunking() {
        let colors = [
            RgbColor::new(255, 0, 0),
            RgbColor::new(0, 255, 0),
            RgbColor::new(0, 0, 255),
            RgbColor::AMBER,
        ];
        let pkts = alienfx_v4::encode_static_frame(&colors, &alienfx_v4::G5_G7_DEFAULT_ZONES);
        // 2 Reset + 4 distinct 0x27 packets + 1 Commit = 7 packets
        assert_eq!(pkts.len(), 7);
        assert_eq!(&pkts[2][..9], &[0x00, 0x03, 0x27, 255, 0, 0, 0x00, 1, 0]);
        assert_eq!(&pkts[3][..9], &[0x00, 0x03, 0x27, 0, 255, 0, 0x00, 1, 1]);
        assert_eq!(&pkts[4][..9], &[0x00, 0x03, 0x27, 0, 0, 255, 0x00, 1, 2]);
        assert_eq!(&pkts[5][..9], &[0x00, 0x03, 0x27, 255, 176, 0, 0x00, 1, 3]);

        // Chunking test: 30 zones splits into 26 + 4 across two 34-byte packets
        let many_zones: Vec<u8> = (0..30).collect();
        let chunked = alienfx_v4::encode_set_one_color(RgbColor::WHITE, &many_zones);
        assert_eq!(chunked.len(), 2);
        assert_eq!(chunked[0][7], 26);
        assert_eq!(chunked[0][8], 0);
        assert_eq!(chunked[0][33], 25);
        assert_eq!(chunked[1][7], 4);
        assert_eq!(&chunked[1][8..12], &[26, 27, 28, 29]);
        assert!(chunked[1][12..].iter().all(|&b| b == 0));
    }

    #[test]
    fn alienfx_v4_inverted_brightness_scale_and_packet_layout() {
        assert_eq!(alienfx_v4::dimming_from_brightness(100), 0x00);
        assert_eq!(alienfx_v4::dimming_from_brightness(50), 0x32);
        assert_eq!(alienfx_v4::dimming_from_brightness(0), 0x64);
        assert_eq!(alienfx_v4::dimming_from_brightness(255), 0x00); // clamped to 100

        let pkts = alienfx_v4::encode_brightness(50, &[8, 9, 10, 11]);
        assert_eq!(pkts.len(), 1);
        assert_eq!(pkts[0].len(), 34);
        assert_eq!(
            &pkts[0][..10],
            &[0x00, 0x03, 0x26, 0x32, 0x00, 0x04, 0x08, 0x09, 0x0A, 0x0B]
        );
        assert!(pkts[0][10..].iter().all(|&b| b == 0));

        // 0% -> Lights OFF (dimming = 0x64 = 100)
        let off_pkts = alienfx_v4::encode_brightness(0, &[0, 1, 2, 3]);
        assert_eq!(off_pkts[0][2], 0x26);
        assert_eq!(off_pkts[0][3], 0x64);
        assert_eq!(&off_pkts[0][5..10], &[0x04, 0, 1, 2, 3]);
    }

    #[test]
    fn alienfx_v4_hardware_effects_strictly_max_3_phases_per_packet_and_flash_save() {
        // 4 morph phases MUST split into 2 `0x24` packets (3 phases + 1 phase), with bytes 27..34 zeroed!
        let phases = vec![
            alienfx_v4::V4ActionPhase::morph(RgbColor::RED, 40),
            alienfx_v4::V4ActionPhase::morph(RgbColor::GREEN, 40),
            alienfx_v4::V4ActionPhase::morph(RgbColor::CYAN, 40),
            alienfx_v4::V4ActionPhase::morph(RgbColor::AMBER, 40),
        ];
        let pkts = alienfx_v4::encode_color_set(&phases);
        assert_eq!(pkts.len(), 2);

        // Packet 0: 3 phases at 3..11, 11..19, 19..27; bytes 27..34 strictly zero!
        assert_eq!(&pkts[0][0..3], &[0x00, 0x03, 0x24]);
        assert_eq!(pkts[0][3], 0x02); // morph act_type
        assert_eq!(pkts[0][5], 0xCF); // morph opcode
        assert_eq!(pkts[0][7], 40); // tempo
        assert_eq!(
            &pkts[0][8..11],
            &[RgbColor::RED.r, RgbColor::RED.g, RgbColor::RED.b]
        );
        assert_eq!(
            &pkts[0][16..19],
            &[RgbColor::GREEN.r, RgbColor::GREEN.g, RgbColor::GREEN.b]
        );
        assert_eq!(
            &pkts[0][24..27],
            &[RgbColor::CYAN.r, RgbColor::CYAN.g, RgbColor::CYAN.b]
        );
        assert!(pkts[0][27..34].iter().all(|&b| b == 0));

        // Packet 1: 4th phase at 3..11, rest zero
        assert_eq!(&pkts[1][0..3], &[0x00, 0x03, 0x24]);
        assert_eq!(
            &pkts[1][8..11],
            &[RgbColor::AMBER.r, RgbColor::AMBER.g, RgbColor::AMBER.b]
        );
        assert!(pkts[1][11..34].iter().all(|&b| b == 0));

        // Breathing hardware effect (0x23 select + 0x24 two-phase color -> black)
        let breath = alienfx_v4::encode_hardware_effect(
            &RgbEffect::Breathing {
                color: RgbColor::CYAN,
                speed: 5,
            },
            &[8, 9, 10, 11],
        )
        .expect("breathing supported in V4 HW");
        assert_eq!(breath.len(), 5); // Reset(2) + Select(1) + Set(1) + Commit(1)
        assert_eq!(
            &breath[2][..10],
            &[0x00, 0x03, 0x23, 0x01, 0x00, 0x04, 8, 9, 10, 11]
        );
        assert_eq!(breath[3][2], 0x24);
        assert_eq!(breath[3][3], 0x02); // breathing act_type
        assert_eq!(breath[3][5], 0xDC); // breathing opcode
        assert_eq!(&breath[3][8..11], &[0x00, 0xE5, 0xFF]); // Phase 0 = Cyan
        assert_eq!(&breath[3][16..19], &[0x00, 0x00, 0x00]); // Phase 1 = Black

        // Flash save uses persistent slot (0x00, 0x61) and ends with FinishSave (0x02) + SetDefault (0x06)
        let flash =
            alienfx_v4::encode_save_to_flash(&RgbEffect::Spectrum { speed: 7 }, &[8, 9, 10, 11])
                .expect("spectrum flash save");
        assert_eq!(&flash[0][..7], &[0x00, 0x03, 0x21, 0x00, 0x04, 0x00, 0x61]);
        assert_eq!(&flash[1][..7], &[0x00, 0x03, 0x21, 0x00, 0x01, 0x00, 0x61]);
        assert_eq!(flash[3][5], 0x82); // Spectrum opcode
        let n = flash.len();
        assert_eq!(
            &flash[n - 2][..7],
            &[0x00, 0x03, 0x21, 0x00, 0x02, 0x00, 0x61]
        );
        assert_eq!(
            &flash[n - 1][..7],
            &[0x00, 0x03, 0x21, 0x00, 0x06, 0x00, 0x61]
        );
    }

    // --- 2. Darfon API V5 Byte-Level Packet Tests ---

    #[test]
    fn darfon_v5_reset_chunked_15_keys_1_based_ids_loop_commit() {
        // 31 keys (IDs 0..31) -> must produce ceil(31/15) = 3 color packets (15 + 15 + 1)
        let keys: Vec<(u8, RgbColor)> = (0..31u8)
            .map(|id| (id, RgbColor::new(id, id.wrapping_mul(2), 0xAA)))
            .collect();

        let frame = darfon_v5::encode_per_key_frame(&keys);
        // 1 Reset + 3 Color + 1 Loop + 1 Commit = 6 packets
        assert_eq!(frame.len(), 6);
        for pkt in &frame {
            assert_eq!(pkt.len(), 64);
            assert_eq!(pkt[0], 0xCC, "Darfon V5 Report ID must be 0xCC");
        }

        // Reset: CC 94 00...
        assert_eq!(&frame[0][..4], &[0xCC, 0x94, 0x00, 0x00]);
        assert!(frame[0][2..].iter().all(|&b| b == 0));

        // Color packet 0: keys 0..15 -> wire IDs 1..=15 at offsets 4, 8, ..., 60
        assert_eq!(&frame[1][..4], &[0xCC, 0x8C, 0x02, 0x00]);
        assert_eq!(&frame[1][4..8], &[1, 0, 0, 0xAA]); // key 0 -> wire 1
        assert_eq!(&frame[1][60..64], &[15, 14, 28, 0xAA]); // key 14 -> wire 15

        // Color packet 1: keys 15..30 -> wire IDs 16..=30
        assert_eq!(&frame[2][..4], &[0xCC, 0x8C, 0x02, 0x00]);
        assert_eq!(&frame[2][4..8], &[16, 15, 30, 0xAA]); // key 15 -> wire 16
        assert_eq!(&frame[2][60..64], &[30, 29, 58, 0xAA]); // key 29 -> wire 30

        // Color packet 2: key 30 -> wire ID 31, remaining bytes strictly zero
        assert_eq!(&frame[3][..8], &[0xCC, 0x8C, 0x02, 0x00, 31, 30, 60, 0xAA]);
        assert!(frame[3][8..].iter().all(|&b| b == 0));

        // Loop: CC 8C 13 00...
        assert_eq!(&frame[4][..4], &[0xCC, 0x8C, 0x13, 0x00]);
        assert!(frame[4][3..].iter().all(|&b| b == 0));

        // Commit: CC 8B 01 FF 00...
        assert_eq!(&frame[5][..4], &[0xCC, 0x8B, 0x01, 0xFF]);
        assert!(frame[5][4..].iter().all(|&b| b == 0));
    }

    #[test]
    fn darfon_v5_brightness_hw_effects_and_4zone_g16_mapping() {
        // Brightness is NOT inverted on Darfon V5
        assert_eq!(darfon_v5::brightness_to_v5_byte(0), 0x00);
        assert_eq!(darfon_v5::brightness_to_v5_byte(50), 0x80);
        assert_eq!(darfon_v5::brightness_to_v5_byte(100), 0xFF);
        assert_eq!(darfon_v5::brightness_to_v5_byte(200), 0xFF);

        let b_seq = darfon_v5::encode_brightness(100);
        assert_eq!(b_seq.len(), 2);
        assert_eq!(&b_seq[0][..2], &[0xCC, 0x94]);
        assert_eq!(&b_seq[1][..5], &[0xCC, 0x83, 0x38, 0x9C, 0xFF]);
        assert!(b_seq[1][5..].iter().all(|&b| b == 0));

        // Dual-color hardware Wave (0x04)
        let eff_seq = darfon_v5::encode_hardware_effect_sequence(
            darfon_v5::V5EffectType::WaveDual,
            0x64,
            RgbColor::CYAN,
            Some(RgbColor::RED),
        );
        assert_eq!(&eff_seq[0][..2], &[0xCC, 0x94]);
        assert_eq!(
            &eff_seq[1][..16],
            &[
                0xCC, 0x80, 0x04, 0x64, 0x00, 0x00, 0x01, 0x01, 0x01, 0x01, 0x00, 0xE5, 0xFF, 0xFF,
                0x2A, 0x4B
            ]
        );
        assert!(eff_seq[1][16..].iter().all(|&b| b == 0));
        assert_eq!(&eff_seq[2][..4], &[0xCC, 0x8B, 0x01, 0xFF]);

        // Clear hardware effect (effType = 0x01, tempo = 0xFE)
        let clear = darfon_v5::encode_clear_effect_sequence();
        assert_eq!(
            &clear[1][..10],
            &[0xCC, 0x80, 0x01, 0xFE, 0x00, 0x00, 0x01, 0x01, 0x01, 0x00]
        );

        // 4-zone virtualization across Dell G16 7630 136 keys (cols 0-3, 4-7, 8-11, 12-15)
        let map = darfon_v5::DarfonZoneMap::g16_7630();
        assert_eq!(map.zone_for_key(0), 0);
        assert_eq!(map.zone_for_key(3), 0);
        assert_eq!(map.zone_for_key(4), 1);
        assert_eq!(map.zone_for_key(7), 1);
        assert_eq!(map.zone_for_key(8), 2);
        assert_eq!(map.zone_for_key(11), 2);
        assert_eq!(map.zone_for_key(12), 3);
        assert_eq!(map.zone_for_key(15), 3);
        assert_eq!(map.zone_for_key(16), 0); // row 1 col 0 -> Zone 0

        let expanded = map.expand_four_zones(&IDENTIFY_ZONE_COLORS);
        assert_eq!(expanded.len(), 136);
        assert_eq!(expanded[0], (0, IDENTIFY_ZONE_COLORS[0]));
        assert_eq!(expanded[4], (4, IDENTIFY_ZONE_COLORS[1]));
        assert_eq!(expanded[8], (8, IDENTIFY_ZONE_COLORS[2]));
        assert_eq!(expanded[12], (12, IDENTIFY_ZONE_COLORS[3]));

        // 136 keys -> ceil(136/15) = 10 color packets + Reset + Loop + Commit = 13 packets!
        let pkts = map.encode_four_zone_frame(&IDENTIFY_ZONE_COLORS);
        assert_eq!(pkts.len(), 13);
        assert_eq!(pkts[0][1], 0x94); // Reset
        assert_eq!(pkts[10][4], 136); // Last key (id 135 -> wire 136)
        assert!(pkts[10][8..].iter().all(|&b| b == 0));
        assert_eq!(&pkts[11][1..3], &[0x8C, 0x13]); // Loop
        assert_eq!(&pkts[12][1..4], &[0x8B, 0x01, 0xFF]); // Commit
    }

    // --- 3. HidRgbController State Machine, PID 0x0551 Quirk & Deduplication Tests ---

    #[test]
    fn controller_v4_pid_0550_polls_busy_and_retries_while_pid_0551_skips_busy_wait() {
        // PID 0x0550 (Dell G15 5515): MUST poll GetInputReport and sleep 20 ms while BUSY (0x22)
        let t_550 = MockHidTransport::alienfx_v4(alienfx_v4::ALIENFX_V4_PID_0550);
        t_550.push_input_status(alienfx_v4::V4Status::Busy);
        t_550.push_input_status(alienfx_v4::V4Status::Busy);
        t_550.push_input_status(alienfx_v4::V4Status::Ready);

        let ctrl_550 = HidRgbController::new(t_550, "Dell G15 5515");
        let caps_550 = ctrl_550.probe_device().unwrap();
        assert_eq!(caps_550.hardware_kind, RgbHardwareKind::AlienFxV4);
        assert!(!caps_550.skip_wait_for_busy);
        assert_eq!(caps_550.default_zone_ids, [8, 9, 10, 11]);

        let zones = RgbZoneConfig::g15_default();
        ctrl_550.apply_frame(&[RgbColor::CYAN], 80, &zones).unwrap();

        let calls_550 = ctrl_550.transport().calls();
        let input_polls = calls_550
            .iter()
            .filter(|c| matches!(c, HidCall::GetInput(34)))
            .count();
        let busy_sleeps = calls_550
            .iter()
            .filter(|c| matches!(c, HidCall::SleepMs(alienfx_v4::V4_BUSY_RETRY_DELAY_MS)))
            .count();
        assert_eq!(input_polls, 3, "PID 0x0550 must poll until Ready");
        assert_eq!(busy_sleeps, 2, "PID 0x0550 must sleep 20ms per Busy status");

        // Verify inverted brightness packet (80% -> dimming 20 = 0x14) was transmitted
        let out_550 = ctrl_550.transport().output_packets();
        let last = out_550.last().unwrap();
        assert_eq!(last.len(), 34);
        assert_eq!(&last[..10], &[0x00, 0x03, 0x26, 20, 0x00, 4, 8, 9, 10, 11]);

        // Redundant identical frame MUST be deduplicated (0 USB packets!)
        ctrl_550.transport().clear_calls();
        ctrl_550.apply_frame(&[RgbColor::CYAN], 80, &zones).unwrap();
        assert!(ctrl_550.transport().calls().is_empty());

        // PID 0x0551 (Dell G15 5530): MUST skip GetInputReport and use 15 ms pacing delay!
        let t_551 = MockHidTransport::alienfx_v4(alienfx_v4::ALIENFX_V4_PID_0551);
        let ctrl_551 = HidRgbController::new(t_551, "Dell G15 5530");
        let caps_551 = ctrl_551.probe_device().unwrap();
        assert!(caps_551.skip_wait_for_busy);
        assert_eq!(caps_551.default_zone_ids, [8, 9, 10, 11]);

        ctrl_551.apply_frame(&[RgbColor::RED], 100, &zones).unwrap();
        let calls_551 = ctrl_551.transport().calls();
        assert!(
            !calls_551.iter().any(|c| matches!(c, HidCall::GetInput(_))),
            "PID 0x0551 must NEVER call GetInputReport for WaitForBusy"
        );
        assert!(
            calls_551
                .iter()
                .any(|c| matches!(c, HidCall::SleepMs(alienfx_v4::V4_PID_0551_PACING_DELAY_MS))),
            "PID 0x0551 must apply short pacing delay"
        );
    }

    #[test]
    fn controller_v4_g5_legacy_zones_and_turn_off() {
        let transport = MockHidTransport::alienfx_v4(alienfx_v4::ALIENFX_V4_PID_0550);
        let ctrl = HidRgbController::new(transport, "Dell G5 5500");
        let caps = ctrl.probe_device().unwrap();
        assert_eq!(caps.default_zone_ids, [0, 1, 2, 3]);

        let zones = RgbZoneConfig::legacy_g5_g7_default();
        ctrl.turn_off(&zones).unwrap();
        let pkts = ctrl.transport().output_packets();
        assert_eq!(pkts.len(), 1);
        // 0% brightness -> dimming 0x64 (100) on zones [0, 1, 2, 3]
        assert_eq!(
            &pkts[0][..10],
            &[0x00, 0x03, 0x26, 0x64, 0x00, 4, 0, 1, 2, 3]
        );
    }

    #[test]
    fn controller_darfon_v5_hw_effect_clears_before_static_frame() {
        let transport = MockHidTransport::darfon_v5(darfon_v5::DARFON_PID_G16_7630);
        let ctrl = HidRgbController::new(transport, "Dell G16 7630");
        let caps = ctrl.probe_device().unwrap();
        assert_eq!(caps.hardware_kind, RgbHardwareKind::DarfonV5);
        assert!(caps.supports_per_key);
        assert_eq!(caps.zone_count, 136);

        // Apply hardware breathing effect
        let state = RgbState {
            enabled: true,
            brightness: 75,
            effect: RgbEffect::Breathing {
                color: RgbColor::CYAN,
                speed: 6,
            },
            zone_config: RgbZoneConfig::g15_default(),
        };
        ctrl.apply_state(&state).unwrap();
        let hw_pkts = ctrl.transport().feature_packets();
        // 3 effect packets (Reset, CC 80 02 ..., Commit) + 2 brightness packets (Reset, CC 83 38 9C)
        assert_eq!(hw_pkts.len(), 5);
        assert_eq!(&hw_pkts[1][..3], &[0xCC, 0x80, 0x02]);
        assert_eq!(&hw_pkts[4][..4], &[0xCC, 0x83, 0x38, 0x9C]);

        // Switching back to 4-zone static MUST first clear the active HW effect (CC 80 01 FE)
        ctrl.transport().clear_calls();
        ctrl.identify_zones(&RgbZoneConfig::g15_default()).unwrap();
        let static_pkts = ctrl.transport().feature_packets();
        // 3 clear packets + 13 4-zone packets + 2 brightness packets (75 -> 100) = 18 packets
        assert_eq!(static_pkts.len(), 18);
        assert_eq!(&static_pkts[1][..4], &[0xCC, 0x80, 0x01, 0xFE]);
        assert_eq!(&static_pkts[4][..4], &[0xCC, 0x8C, 0x02, 0x00]);
        assert_eq!(&static_pkts[15][..4], &[0xCC, 0x8B, 0x01, 0xFF]);
    }

    // --- 4. Strict HID Classification & Graceful Fallback Tests ---

    #[test]
    fn strict_hid_classification_rejects_standard_keyboard_and_wrong_lengths() {
        // Valid AlienFX V4
        let valid_v4 = HidDeviceInfo {
            vid: 0x187C,
            pid: 0x0550,
            usage_page: 0xFF00,
            usage: 0x0001,
            input_report_byte_length: 34,
            output_report_byte_length: 34,
            feature_report_byte_length: 0,
            device_path: "v4".to_string(),
        };
        assert_eq!(
            classify_hid_device(&valid_v4),
            Some(RgbHardwareKind::AlienFxV4)
        );

        // Reject AlienFX V4 on Generic Desktop keyboard usage page 0x0001
        let mut wrong_page = valid_v4.clone();
        wrong_page.usage_page = 0x0001;
        assert_eq!(classify_hid_device(&wrong_page), None);

        // Reject AlienFX V4 with wrong OutputReportByteLength (65 != 34)
        let mut wrong_len = valid_v4;
        wrong_len.output_report_byte_length = 65;
        assert_eq!(classify_hid_device(&wrong_len), None);

        // Valid Darfon V5 (Dell G16 7630)
        let valid_v5 = HidDeviceInfo {
            vid: 0x0D62,
            pid: 0xCCBC,
            usage_page: 0xFF01,
            usage: 0x00CC,
            input_report_byte_length: 0,
            output_report_byte_length: 0,
            feature_report_byte_length: 64,
            device_path: "v5".to_string(),
        };
        assert_eq!(
            classify_hid_device(&valid_v5),
            Some(RgbHardwareKind::DarfonV5)
        );

        // Reject standard keyboard HID collection on same Darfon composite USB device!
        let darfon_std_kbd = HidDeviceInfo {
            vid: 0x0D62,
            pid: 0xCCBC,
            usage_page: 0x0001,
            usage: 0x0006,
            input_report_byte_length: 9,
            output_report_byte_length: 2,
            feature_report_byte_length: 0,
            device_path: "kbd".to_string(),
        };
        assert_eq!(classify_hid_device(&darfon_std_kbd), None);

        // Graceful fallbacks
        let ec_ctrl = HidRgbController::new(NullHidTransport, "Dell G15 5520");
        let ec_caps = ec_ctrl.probe_device().unwrap();
        assert_eq!(ec_caps.hardware_kind, RgbHardwareKind::SingleColorEc);
        assert_eq!(ec_caps.zone_count, 0);
        assert!(matches!(
            ec_ctrl.turn_off(&RgbZoneConfig::g15_default()),
            Err(CoreError::UnsupportedFeature(_))
        ));

        let none_ctrl = HidRgbController::new(NullHidTransport, "Custom Desktop PC");
        let none_caps = none_ctrl.probe_device().unwrap();
        assert_eq!(none_caps.hardware_kind, RgbHardwareKind::None);
        assert!(matches!(
            none_ctrl.turn_off(&RgbZoneConfig::g15_default()),
            Err(CoreError::HardwareUnavailable(_))
        ));
    }

    // --- 5. Software Effects & Identify Zones Sequence Tests ---

    #[test]
    fn software_effects_and_identify_zones_flash_sequence() {
        // Identify Zones lights Zone 1 Red, Zone 2 Green, Zone 3 Blue, Zone 4 Amber
        let seq = IdentifyZonesSequence::new(500);
        let s0 = seq.frame_at(0);
        assert_eq!(
            s0.colors,
            [
                RgbColor::new(255, 0, 0),
                RgbColor::OFF,
                RgbColor::OFF,
                RgbColor::OFF
            ]
        );
        assert!(!s0.complete);

        let s1 = seq.frame_at(500);
        assert_eq!(
            s1.colors,
            [
                RgbColor::OFF,
                RgbColor::new(0, 255, 0),
                RgbColor::OFF,
                RgbColor::OFF
            ]
        );

        let s2 = seq.frame_at(1000);
        assert_eq!(
            s2.colors,
            [
                RgbColor::OFF,
                RgbColor::OFF,
                RgbColor::new(0, 0, 255),
                RgbColor::OFF
            ]
        );

        let s3 = seq.frame_at(1500);
        assert_eq!(
            s3.colors,
            [RgbColor::OFF, RgbColor::OFF, RgbColor::OFF, RgbColor::AMBER]
        );

        let s4 = seq.frame_at(2000);
        assert_eq!(s4.colors, IDENTIFY_ZONE_COLORS);
        assert!(!s4.complete);

        let done = seq.frame_at(3000);
        assert!(done.complete);
        assert_eq!(done.colors, IDENTIFY_ZONE_COLORS);

        // Static / Off require no background software tick
        assert!(!effect_requires_software_tick(&RgbEffect::Off));
        assert!(!effect_requires_software_tick(&RgbEffect::Static {
            zones: vec![RgbColor::CYAN]
        }));
        assert!(effect_requires_software_tick(&RgbEffect::Wave {
            colors: vec![],
            speed: 5
        }));

        // Wave produces distinct phase-shifted colors across the 4 zones
        let wave_frame = render_effect_frame(
            &RgbEffect::Wave {
                colors: Vec::new(),
                speed: 5,
            },
            0,
            None,
            4,
        );
        assert_eq!(wave_frame.len(), 4);
        assert_ne!(wave_frame[0], wave_frame[1]);
        assert_ne!(wave_frame[1], wave_frame[2]);

        // Breathing modulates smoothly between dim and full color
        let b_low = render_effect_frame(
            &RgbEffect::Breathing {
                color: RgbColor::WHITE,
                speed: 5,
            },
            0,
            None,
            4,
        );
        let half_period = (speed_to_period_ms(5) / 2.0) as u64;
        let b_peak = render_effect_frame(
            &RgbEffect::Breathing {
                color: RgbColor::WHITE,
                speed: 5,
            },
            half_period,
            None,
            4,
        );
        assert!(b_peak[0].r > b_low[0].r);
        assert_eq!(b_peak[0], RgbColor::WHITE);

        // Spectrum & ColorCycle animate across elapsed time
        let spec0 = render_effect_frame(&RgbEffect::Spectrum { speed: 5 }, 0, None, 4);
        let spec1 = render_effect_frame(&RgbEffect::Spectrum { speed: 5 }, 1500, None, 4);
        assert_ne!(spec0[0], spec1[0]);

        let cc0 = render_color_cycle_frame(&[RgbColor::RED, RgbColor::CYAN], 0, 5, 4);
        let cc1 = render_color_cycle_frame(&[RgbColor::RED, RgbColor::CYAN], 1500, 5, 4);
        assert_eq!(cc0[0], RgbColor::RED);
        assert_ne!(cc0[0], cc1[0]);

        // TempReactive interpolates cool -> mid -> hot
        let eff_temp = RgbEffect::TempReactive {
            low: RgbColor::CYAN,
            mid: RgbColor::AMBER,
            high: RgbColor::RED,
        };
        assert_eq!(
            render_effect_frame(&eff_temp, 0, Some(40.0), 4)[0],
            RgbColor::CYAN
        );
        assert_eq!(
            render_effect_frame(&eff_temp, 0, Some(70.0), 4)[0],
            RgbColor::AMBER
        );
        assert_eq!(
            render_effect_frame(&eff_temp, 0, Some(95.0), 4)[0],
            RgbColor::RED
        );

        // SoftwareEffect::ColorCycle matches render_color_cycle_frame
        let sw_cc = SoftwareEffect::ColorCycle {
            colors: vec![RgbColor::RED, RgbColor::CYAN],
            speed: 5,
        };
        assert_eq!(sw_cc.render(0, None, 4), cc0);
        assert_eq!(sw_cc.render(1500, None, 4), cc1);
    }

    #[test]
    fn status_parsers_and_probe_zone_and_per_key_and_tick_dedup() {
        // V4 status codes per HARDWARE_SPEC.md §2.3
        for (byte, expected) in [
            (0x21, alienfx_v4::V4Status::Ready),
            (0x22, alienfx_v4::V4Status::Busy),
            (0x23, alienfx_v4::V4Status::WaitColor),
            (0x24, alienfx_v4::V4Status::WaitUpdate),
            (0x26, alienfx_v4::V4Status::WasOn),
            (0x99, alienfx_v4::V4Status::Unknown(0x99)),
        ] {
            let mut buf = [0u8; 34];
            buf[2] = byte;
            assert_eq!(alienfx_v4::parse_status(&buf), expected);
            assert_eq!(alienfx_v4::is_busy(&buf), byte == 0x22);
        }

        // V5 status codes per HARDWARE_SPEC.md §2.4
        for (byte, expected) in [
            (0x80, darfon_v5::V5Status::WaitUpdate),
            (0x8C, darfon_v5::V5Status::StartCommand),
            (0xCC, darfon_v5::V5Status::InCommand),
            (0x00, darfon_v5::V5Status::Unknown(0x00)),
        ] {
            let mut buf = [0u8; 64];
            buf[2] = byte;
            assert_eq!(darfon_v5::parse_status(&buf), expected);
        }

        // Darfon key_id == 255 is skipped safely (no u8 wrap to wire ID 0)
        let safe_keys = darfon_v5::encode_key_colors(&[(0, RgbColor::RED), (255, RgbColor::CYAN)]);
        assert_eq!(safe_keys.len(), 1);
        assert_eq!(
            &safe_keys[0][4..8],
            &[1, RgbColor::RED.r, RgbColor::RED.g, RgbColor::RED.b]
        );
        assert!(safe_keys[0][8..].iter().all(|&b| b == 0));

        // AlienFX V4 probe_zone lights zone 9 Green, turns off zones 8,10,11, sets brightness 100
        let t_v4 = MockHidTransport::alienfx_v4(alienfx_v4::ALIENFX_V4_PID_0551);
        let ctrl_v4 = HidRgbController::new(t_v4, "Dell G15 5530");
        ctrl_v4.probe_zone(9, RgbColor::GREEN).unwrap();
        let pkts = ctrl_v4.transport().output_packets();
        // Reset(2) + Off([8,10,11])(1) + Green([9])(1) + Commit(1) + Brightness(100 -> dimming 0)(1) = 6
        assert_eq!(pkts.len(), 6);
        assert_eq!(
            &pkts[2][..11],
            &[0x00, 0x03, 0x27, 0, 0, 0, 0x00, 3, 8, 10, 11]
        );
        assert_eq!(
            &pkts[3][..9],
            &[
                0x00,
                0x03,
                0x27,
                RgbColor::GREEN.r,
                RgbColor::GREEN.g,
                RgbColor::GREEN.b,
                0x00,
                1,
                9
            ]
        );
        assert_eq!(&pkts[5][..7], &[0x00, 0x03, 0x26, 0x00, 0x00, 1, 9]);

        // Software tick deduplicates identical frames and transmits changed frames
        let zones = RgbZoneConfig::g15_default();
        let wave = RgbEffect::Wave {
            colors: vec![RgbColor::CYAN, RgbColor::RED],
            speed: 5,
        };
        assert!(ctrl_v4
            .tick_software_effect(&wave, 100, &zones, 0, None)
            .unwrap());
        assert!(!ctrl_v4
            .tick_software_effect(&wave, 100, &zones, 0, None)
            .unwrap());
        assert!(ctrl_v4
            .tick_software_effect(&wave, 100, &zones, 250, None)
            .unwrap());

        // AlienFX V4 flash save transmits slot 0x00 0x61
        ctrl_v4.transport().clear_calls();
        ctrl_v4
            .save_to_flash(
                &RgbEffect::Static {
                    zones: vec![RgbColor::CYAN],
                },
                &zones,
            )
            .unwrap();
        let flash_pkts = ctrl_v4.transport().output_packets();
        assert_eq!(
            &flash_pkts[0][..7],
            &[0x00, 0x03, 0x21, 0x00, 0x04, 0x00, 0x61]
        );
        assert_eq!(
            &flash_pkts.last().unwrap()[..7],
            &[0x00, 0x03, 0x21, 0x00, 0x06, 0x00, 0x61]
        );

        // Darfon V5 native per-key frame + probe_zone
        let t_v5 = MockHidTransport::darfon_v5(darfon_v5::DARFON_PID_G16_7630);
        let ctrl_v5 = HidRgbController::new(t_v5, "Dell G16 7630");
        ctrl_v5
            .apply_per_key_frame(&[(10, RgbColor::CYAN), (20, RgbColor::AMBER)], 90)
            .unwrap();
        let v5_pkts = ctrl_v5.transport().feature_packets();
        // Reset + 1 Color + Loop + Commit + 2 Brightness = 6 packets
        assert_eq!(v5_pkts.len(), 6);
        assert_eq!(
            &v5_pkts[1][4..8],
            &[11, RgbColor::CYAN.r, RgbColor::CYAN.g, RgbColor::CYAN.b]
        );
        assert_eq!(
            &v5_pkts[1][8..12],
            &[21, RgbColor::AMBER.r, RgbColor::AMBER.g, RgbColor::AMBER.b]
        );
    }
}
