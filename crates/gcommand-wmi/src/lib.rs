//! Dell AWCC ACPI-WMI thermal, fan, G-Mode, TCC, Memory OC, and AWCC conflict backend.
//!
//! 100% ring-3 user-mode using Microsoft's inbox `wmiacpi.sys` (`root\WMI:AWCCWmiMethodFunction`),
//! read-only `root\CIMV2`, optional read-only `root\dcim\sysman`, and read-only SCM/Toolhelp32
//! conflict detection.

#[cfg(windows)]
pub mod com_thread;
pub mod conflict;
pub mod controller;
pub mod protocol;

pub use gcommand_core;

#[cfg(windows)]
pub use com_thread::ComWmiTransport;
pub use conflict::{
    build_conflict_report, detect_awcc_conflicts, monitored_process_names, monitored_service_names,
};
pub use controller::{
    DcimOcProbe, SystemDmiInfo, UnsupportedWmiTransport, WmiThermalController, WmiTransport,
};
pub use protocol::{
    check_argr, check_command_ack, cmd_current_thermal_profile, cmd_default_thermal_profile,
    cmd_fan_boost, cmd_fan_max_rpm, cmd_fan_min_rpm, cmd_fan_percent, cmd_fan_rpm,
    cmd_fan_sensor_count, cmd_fan_sensor_id, cmd_get_game_shift_status, cmd_memory_oc_get_xmp,
    cmd_memory_oc_set_xmp, cmd_resource_id, cmd_sensor_temperature, cmd_set_fan_boost,
    cmd_set_game_shift, cmd_set_thermal_profile, cmd_system_description, cmd_tcc_current_offset,
    cmd_tcc_max_offset, cmd_tcc_max_temp, cmd_tcc_set_offset, compute_fan_percent,
    decode_resource_id, detect_thermal_table, extract_supported_modes, fan_display_name,
    has_native_full_speed_profile, infer_fan_role, is_error_sentinel, is_sensor_resource_raw,
    pack_arg2, parse_fan_boost_percent, parse_game_shift_status, parse_sensor_temp_c,
    plan_disable_g_mode, plan_enable_g_mode, plan_set_fan_boost, plan_set_full_speed,
    plan_set_thermal_mode, sensor_display_name, unpack_arg2, AwccMethod, GModeState,
    SystemDescription, WmiCommand, FAN_ID_CPU_1, FAN_ID_CPU_2, FAN_ID_GPU_1, FAN_ID_GPU_2,
    FAN_ID_MAX, FAN_ID_MIN, RESOURCE_SENSOR_FLAG_BIT, SENSOR_ID_CHASSIS, SENSOR_ID_CPU,
    SENSOR_ID_GPU,
};

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};
    use std::sync::{Arc, Mutex};

    use gcommand_core::error::CoreResult;
    use gcommand_core::safety::{WMI_ARGR_ERROR_MINUS_ONE, WMI_ARGR_ERROR_MINUS_TWO};
    use gcommand_core::traits::ThermalController;
    use gcommand_core::types::{
        AwccServiceStatus, BiosOcStatus, FanRole, ThermalMode, ThermalTableKind,
    };

    use super::*;

    // --- 1. Exact 32-bit arg2 Command Encoding & Method Metadata Tests ---

    #[test]
    fn pack_and_unpack_arg2_little_endian_layout() {
        let word = pack_arg2(0x02, 0x32, 0x64, 0x00);
        assert_eq!(word, 0x0064_3202);
        assert_eq!(unpack_arg2(word), (0x02, 0x32, 0x64, 0x00));

        let full = pack_arg2(0xAA, 0xBB, 0xCC, 0xDD);
        assert_eq!(full, 0xDDCC_BBAA);
        assert_eq!(unpack_arg2(full), (0xAA, 0xBB, 0xCC, 0xDD));
    }

    #[test]
    fn all_awcc_method_names_and_ids_match_hardware_spec() {
        assert_eq!(AwccMethod::GetFanSensors.method_id(), 0x13);
        assert_eq!(AwccMethod::GetFanSensors.wmi_name(), "GetFanSensors");

        assert_eq!(AwccMethod::ThermalInformation.method_id(), 0x14);
        assert_eq!(
            AwccMethod::ThermalInformation.wmi_name(),
            "Thermal_Information"
        );

        assert_eq!(AwccMethod::ThermalControl.method_id(), 0x15);
        assert_eq!(AwccMethod::ThermalControl.wmi_name(), "Thermal_Control");

        assert_eq!(AwccMethod::MemoryOcControl.method_id(), 0x17);
        assert_eq!(AwccMethod::MemoryOcControl.wmi_name(), "MemoryOCControl");

        assert_eq!(AwccMethod::TccControl.method_id(), 0x1E);
        assert_eq!(AwccMethod::TccControl.wmi_name(), "TccControl");

        assert_eq!(AwccMethod::GameShiftStatus.method_id(), 0x25);
        assert_eq!(AwccMethod::GameShiftStatus.wmi_name(), "GameShiftStatus");
    }

    #[test]
    fn every_command_encoder_matches_exact_spec_bytes() {
        // Thermal_Information (0x14)
        assert_eq!(cmd_system_description().arg2, 0x0000_0002);
        assert!(!cmd_system_description().is_write());
        assert_eq!(cmd_resource_id(0x05).arg2, 0x0000_0503);
        assert_eq!(cmd_sensor_temperature(0x01).arg2, 0x0000_0104);
        assert_eq!(cmd_sensor_temperature(0x06).arg2, 0x0000_0604);
        assert_eq!(cmd_fan_rpm(0x32).arg2, 0x0000_3205);
        assert_eq!(cmd_fan_percent(0x33).arg2, 0x0000_3306);
        assert_eq!(cmd_fan_min_rpm(0x32).arg2, 0x0000_3208);
        assert_eq!(cmd_fan_max_rpm(0x33).arg2, 0x0000_3309);
        assert_eq!(cmd_default_thermal_profile().arg2, 0x0000_000A);
        assert_eq!(cmd_current_thermal_profile().arg2, 0x0000_000B);
        assert_eq!(cmd_fan_boost(0x32).arg2, 0x0000_320C);

        // GetFanSensors (0x13)
        assert_eq!(cmd_fan_sensor_count(0x32).arg2, 0x0000_3201);
        assert!(!cmd_fan_sensor_count(0x32).is_write());
        assert_eq!(cmd_fan_sensor_id(0x32, 0x00).arg2, 0x0000_3202);
        assert_eq!(cmd_fan_sensor_id(0x33, 0x01).arg2, 0x0001_3302);

        // Thermal_Control (0x15)
        assert_eq!(cmd_set_thermal_profile(0x00).arg2, 0x0000_0001); // Custom
        assert_eq!(cmd_set_thermal_profile(0xA0).arg2, 0x0000_A001); // USTT Balanced
        assert_eq!(cmd_set_thermal_profile(0xA1).arg2, 0x0000_A101); // USTT Balanced Perf
        assert_eq!(cmd_set_thermal_profile(0xA2).arg2, 0x0000_A201); // USTT Cool
        assert_eq!(cmd_set_thermal_profile(0xA3).arg2, 0x0000_A301); // USTT Quiet
        assert_eq!(cmd_set_thermal_profile(0xA4).arg2, 0x0000_A401); // USTT Full Speed
        assert_eq!(cmd_set_thermal_profile(0xA5).arg2, 0x0000_A501); // USTT Battery Saver
        assert_eq!(cmd_set_thermal_profile(0x96).arg2, 0x0000_9601); // Legacy Quiet
        assert_eq!(cmd_set_thermal_profile(0x97).arg2, 0x0000_9701); // Legacy Balanced
        assert_eq!(cmd_set_thermal_profile(0x98).arg2, 0x0000_9801); // Legacy Perf
        assert_eq!(cmd_set_thermal_profile(0x99).arg2, 0x0000_9901); // Legacy Full Speed
        assert_eq!(cmd_set_thermal_profile(0xAB).arg2, 0x0000_AB01); // G-Mode
        assert!(cmd_set_thermal_profile(0xA0).is_write());

        assert_eq!(cmd_set_fan_boost(0x32, 75).arg2, 0x004B_3202);
        assert_eq!(cmd_set_fan_boost(0x32, 250).arg2, 0x0064_3202); // clamped to 100 (0x64)
        assert!(cmd_set_fan_boost(0x32, 50).is_write());

        // GameShiftStatus (0x25)
        assert_eq!(cmd_set_game_shift(true).arg2, 0x0000_0101);
        assert_eq!(cmd_set_game_shift(false).arg2, 0x0000_0001);
        assert!(cmd_set_game_shift(true).is_write());
        assert_eq!(cmd_get_game_shift_status().arg2, 0x0000_0002);
        assert!(!cmd_get_game_shift_status().is_write());

        // TccControl (0x1E)
        assert_eq!(cmd_tcc_max_temp().arg2, 0x0000_0001);
        assert_eq!(cmd_tcc_max_offset().arg2, 0x0000_0002);
        assert_eq!(cmd_tcc_current_offset().arg2, 0x0000_0003);
        assert!(!cmd_tcc_current_offset().is_write());
        assert_eq!(cmd_tcc_set_offset(0, None).arg2, 0x0000_0004);
        assert_eq!(cmd_tcc_set_offset(10, None).arg2, 0x0000_0A04);
        assert_eq!(cmd_tcc_set_offset(15, None).arg2, 0x0000_0F04);
        assert_eq!(cmd_tcc_set_offset(25, None).arg2, 0x0000_0F04); // clamped to 15
        assert_eq!(cmd_tcc_set_offset(14, Some(10)).arg2, 0x0000_0A04); // clamped to BIOS max 10
        assert!(cmd_tcc_set_offset(10, None).is_write());

        // MemoryOCControl (0x17)
        assert_eq!(cmd_memory_oc_get_xmp().arg2, 0x0000_0002);
        assert!(!cmd_memory_oc_get_xmp().is_write());
        assert_eq!(cmd_memory_oc_set_xmp(1).arg2, 0x0000_0103);
        assert_eq!(cmd_memory_oc_set_xmp(2).arg2, 0x0000_0203);
        assert!(cmd_memory_oc_set_xmp(1).is_write());
    }

    // --- 2. Failure Sentinels, Resource IDs, Bogus GPU Temps & Fan % Fallback ---

    #[test]
    fn sentinel_and_sensor_decoding_handles_firmware_quirks() {
        assert!(is_error_sentinel(WMI_ARGR_ERROR_MINUS_ONE));
        assert!(is_error_sentinel(WMI_ARGR_ERROR_MINUS_TWO));
        assert!(!is_error_sentinel(0));
        assert!(!is_error_sentinel(0x0000_0101));

        assert!(check_argr(0xFFFF_FFFF, "test").is_err());
        assert!(check_argr(0xFFFF_FFFE, "test").is_err());
        assert_eq!(check_argr(42, "test").unwrap(), 42);

        // SystemDescription bitfield: 2 fans, 3 sensors, 0 unknown, 6 profiles
        let raw_desc = pack_arg2(2, 3, 0, 6);
        let desc = SystemDescription::parse(raw_desc).unwrap();
        assert_eq!(desc.fan_count, 2);
        assert_eq!(desc.sensor_count, 3);
        assert_eq!(desc.unknown_count, 0);
        assert_eq!(desc.profile_count, 6);
        assert_eq!(desc.total_resources(), 11);
        assert!(SystemDescription::parse(0xFFFF_FFFF).is_err());
        assert!(SystemDescription::parse(0xFFFF_FFFE).is_err());

        // Sensor resource IDs with bit 8 (0x100) set
        assert!(is_sensor_resource_raw(0x0101));
        assert_eq!(decode_resource_id(0x0101), Some(0x01));
        assert_eq!(decode_resource_id(0x0106), Some(0x06));
        assert!(!is_sensor_resource_raw(0x0032));
        assert_eq!(decode_resource_id(0x0032), Some(0x32));
        assert_eq!(decode_resource_id(0xFFFF_FFFF), None);
        assert_eq!(decode_resource_id(0xFFFF_FFFE), None);

        // Bogus GPU temp filtering (0, >150, 5000, error sentinels -> None)
        assert_eq!(parse_sensor_temp_c(0), None);
        assert_eq!(parse_sensor_temp_c(151), None);
        assert_eq!(parse_sensor_temp_c(5000), None);
        assert_eq!(parse_sensor_temp_c(0xFFFF_FFFF), None);
        assert_eq!(parse_sensor_temp_c(0xFFFF_FFFE), None);
        assert_eq!(parse_sensor_temp_c(1), Some(1.0));
        assert_eq!(parse_sensor_temp_c(74), Some(74.0));
        assert_eq!(parse_sensor_temp_c(150), Some(150.0));

        // Fan percentage: op 0x06 preferred when valid, fallback to rpm/max_rpm on sentinel
        assert_eq!(compute_fan_percent(Some(65), 2500, 5000), 65);
        assert_eq!(compute_fan_percent(Some(0xFFFF_FFFF), 2500, 5000), 50);
        assert_eq!(compute_fan_percent(Some(0xFFFF_FFFE), 5200, 5000), 100);
        assert_eq!(compute_fan_percent(None, 3000, 0), 0);

        // Command ack checks
        assert!(check_command_ack(cmd_set_thermal_profile(0xA0), 0).is_ok());
        assert!(check_command_ack(cmd_set_thermal_profile(0xA0), 1).is_err());
        assert!(check_command_ack(cmd_set_thermal_profile(0xA0), 0xFFFF_FFFF).is_err());
        assert!(check_command_ack(cmd_set_game_shift(true), 1).is_ok());
        assert!(check_command_ack(cmd_set_game_shift(true), 0xFFFF_FFFE).is_err());
        assert!(check_command_ack(cmd_tcc_set_offset(10, None), 0).is_ok());
        assert!(check_command_ack(cmd_tcc_set_offset(10, None), 0xFFFF_FFFF).is_err());
        assert!(check_command_ack(cmd_memory_oc_set_xmp(1), 0).is_ok());
        assert!(check_command_ack(cmd_memory_oc_set_xmp(1), 0xFFFF_FFFF).is_err());
    }

    // --- 3. USTT vs Legacy Thermal Table Detection ---

    #[test]
    fn thermal_table_detection_supports_ustt_legacy_and_fallbacks() {
        assert_eq!(
            detect_thermal_table(&[0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5], None, None),
            ThermalTableKind::Ustt
        );
        assert_eq!(
            detect_thermal_table(&[0x96, 0x97, 0x98, 0x99], None, None),
            ThermalTableKind::Legacy
        );
        // Empty 0x03 profile list -> fallback to 0x0A default profile
        assert_eq!(
            detect_thermal_table(&[0x00, 0xAB], Some(0xA0), None),
            ThermalTableKind::Ustt
        );
        assert_eq!(
            detect_thermal_table(&[], Some(0x97), None),
            ThermalTableKind::Legacy
        );
        // Fallback to 0x0B active profile if 0x0A returned sentinel
        assert_eq!(
            detect_thermal_table(&[], Some(0xFFFF_FFFF), Some(0xA3)),
            ThermalTableKind::Ustt
        );
        assert_eq!(
            detect_thermal_table(&[], Some(0xFFFF_FFFF), Some(0xFFFF_FFFE)),
            ThermalTableKind::Unknown
        );

        assert!(has_native_full_speed_profile(
            &[0xA0, 0xA4],
            ThermalTableKind::Ustt
        ));
        assert!(!has_native_full_speed_profile(
            &[0xA0, 0xA1],
            ThermalTableKind::Ustt
        ));
        assert!(has_native_full_speed_profile(
            &[0x97, 0x99],
            ThermalTableKind::Legacy
        ));
    }

    // --- 4. Pure-Rust G-Mode State Machine & Transition Planner Tests ---

    #[test]
    fn gmode_planner_respects_read_before_toggle_and_never_leaves_fans_stuck() {
        // Entering G-Mode when GameShiftStatus(0x02) == false:
        // applies 0xAB01 AND toggles GameShiftStatus(0x0101).
        let enter_plan = plan_enable_g_mode(GModeState {
            active_profile_code: 0xA0,
            game_shift_status: false,
        });
        assert_eq!(
            enter_plan,
            vec![cmd_set_thermal_profile(0xAB), cmd_set_game_shift(true)]
        );

        // Entering G-Mode when GameShiftStatus(0x02) is ALREADY true:
        // MUST NOT emit GameShiftStatus(0x01) (would toggle OFF on toggle-only BIOS!).
        let enter_already_on = plan_enable_g_mode(GModeState {
            active_profile_code: 0xAB,
            game_shift_status: true,
        });
        assert_eq!(enter_already_on, vec![cmd_set_thermal_profile(0xAB)]);

        // Exiting G-Mode to Balanced on USTT:
        // clears GameShiftStatus(0x0001) AND explicitly applies Thermal_Control(0xA001).
        let exit_ustt = plan_disable_g_mode(
            GModeState {
                active_profile_code: 0xAB,
                game_shift_status: true,
            },
            ThermalMode::Balanced,
            ThermalTableKind::Ustt,
            &[0x32, 0x33],
        )
        .unwrap();
        assert_eq!(
            exit_ustt,
            vec![cmd_set_game_shift(false), cmd_set_thermal_profile(0xA0)]
        );

        // Exiting G-Mode to Quiet on Legacy:
        // clears GameShiftStatus(0x0001), applies Legacy Balanced (0x9701), then Legacy Quiet (0x9601).
        let exit_legacy_quiet = plan_disable_g_mode(
            GModeState {
                active_profile_code: 0xAB,
                game_shift_status: true,
            },
            ThermalMode::Quiet,
            ThermalTableKind::Legacy,
            &[0x32, 0x33],
        )
        .unwrap();
        assert_eq!(
            exit_legacy_quiet,
            vec![
                cmd_set_game_shift(false),
                cmd_set_thermal_profile(0x97),
                cmd_set_thermal_profile(0x96),
            ]
        );

        // Exiting G-Mode when GameShiftStatus lagged/already false while profile is still 0xAB:
        // MUST NOT emit GameShiftStatus(0x01) (could toggle ON!), MUST still apply 0xA001!
        let exit_desynced = plan_disable_g_mode(
            GModeState {
                active_profile_code: 0xAB,
                game_shift_status: false,
            },
            ThermalMode::Balanced,
            ThermalTableKind::Ustt,
            &[0x32, 0x33],
        )
        .unwrap();
        assert_eq!(exit_desynced, vec![cmd_set_thermal_profile(0xA0)]);

        // Exiting G-Mode into Custom zeros fan boosts after switching Balanced -> Custom.
        let exit_custom = plan_disable_g_mode(
            GModeState {
                active_profile_code: 0xAB,
                game_shift_status: true,
            },
            ThermalMode::Custom,
            ThermalTableKind::Ustt,
            &[0x32, 0x33],
        )
        .unwrap();
        assert_eq!(
            exit_custom,
            vec![
                cmd_set_game_shift(false),
                cmd_set_thermal_profile(0xA0),
                cmd_set_thermal_profile(0x00),
                cmd_set_fan_boost(0x32, 0),
                cmd_set_fan_boost(0x33, 0),
            ]
        );

        // Cool is unsupported on Legacy table.
        assert!(plan_disable_g_mode(
            GModeState {
                active_profile_code: 0xAB,
                game_shift_status: true,
            },
            ThermalMode::Cool,
            ThermalTableKind::Legacy,
            &[0x32],
        )
        .is_err());
    }

    // --- 5. End-to-End Controller Tests Against a Stateful Simulated Dell EC ---

    struct FakeEcState {
        table: ThermalTableKind,
        desc_override: Option<u32>,
        resources: Vec<u32>,
        fan_sensors: HashMap<u8, Vec<u8>>,
        sensor_temps: HashMap<u8, u32>,
        fan_rpms: HashMap<u8, u32>,
        fan_percents: HashMap<u8, u32>,
        fan_min_rpms: HashMap<u8, u32>,
        fan_max_rpms: HashMap<u8, u32>,
        fan_boosts: HashMap<u8, u8>,
        default_profile: u8,
        active_profile: u8,
        game_shift: bool,
        /// Simulates the real Dell BIOS quirk where `GameShiftStatus(0x01)` ignores Byte 1 and toggles!
        toggle_only_game_shift: bool,
        tcc_max: u8,
        tcc_max_offset: u8,
        tcc_current_offset: u8,
        xmp_profile: u8,
        methods: HashSet<AwccMethod>,
        dmi: SystemDmiInfo,
        dcim: DcimOcProbe,
        history: Vec<WmiCommand>,
    }

    struct FakeAwccTransport {
        state: Mutex<FakeEcState>,
    }

    impl FakeAwccTransport {
        fn new_g15_ustt() -> Self {
            let mut fan_sensors = HashMap::new();
            fan_sensors.insert(0x32, vec![0x01]);
            fan_sensors.insert(0x33, vec![0x06]);

            let mut sensor_temps = HashMap::new();
            sensor_temps.insert(0x01, 68);
            sensor_temps.insert(0x03, 41);
            sensor_temps.insert(0x06, 0); // Classic Dell G15 bogus 0°C GPU sensor quirk!

            let mut fan_rpms = HashMap::new();
            fan_rpms.insert(0x32, 2600);
            fan_rpms.insert(0x33, 2400);

            let mut fan_percents = HashMap::new();
            fan_percents.insert(0x32, WMI_ARGR_ERROR_MINUS_ONE); // Forces RPM/max fallback
            fan_percents.insert(0x33, 48);

            let mut fan_min_rpms = HashMap::new();
            fan_min_rpms.insert(0x32, 1800);
            fan_min_rpms.insert(0x33, 1800);

            let mut fan_max_rpms = HashMap::new();
            fan_max_rpms.insert(0x32, 5200);
            fan_max_rpms.insert(0x33, 5000);

            let mut methods = HashSet::new();
            methods.insert(AwccMethod::GetFanSensors);
            methods.insert(AwccMethod::ThermalInformation);
            methods.insert(AwccMethod::ThermalControl);
            methods.insert(AwccMethod::GameShiftStatus);
            methods.insert(AwccMethod::TccControl);
            methods.insert(AwccMethod::MemoryOcControl);

            // Resources: [2 fans][3 sensors w/ 0x100 flag][0 unknown][6 USTT profiles]
            let resources = vec![
                0x0032, 0x0033, 0x0101, 0x0103, 0x0106, 0x00A0, 0x00A1, 0x00A2, 0x00A3, 0x00A4,
                0x00A5,
            ];

            Self {
                state: Mutex::new(FakeEcState {
                    table: ThermalTableKind::Ustt,
                    desc_override: Some(pack_arg2(2, 3, 0, 8)), // Over-reports profile_count (8 > 6) to test early sentinel stop!
                    resources,
                    fan_sensors,
                    sensor_temps,
                    fan_rpms,
                    fan_percents,
                    fan_min_rpms,
                    fan_max_rpms,
                    fan_boosts: HashMap::from([(0x32, 0), (0x33, 0)]),
                    default_profile: 0xA0,
                    active_profile: 0xA0,
                    game_shift: false,
                    toggle_only_game_shift: true,
                    tcc_max: 100,
                    tcc_max_offset: 15,
                    tcc_current_offset: 5,
                    xmp_profile: 1,
                    methods,
                    dmi: SystemDmiInfo {
                        model: "Dell G15 5530".to_string(),
                        vendor: "Dell Inc.".to_string(),
                        bios_version: "1.18.0".to_string(),
                    },
                    dcim: DcimOcProbe {
                        namespace_available: true,
                        overclocking_enabled: Some(true),
                        attribute_name: Some("OverclockingFeature".to_string()),
                        current_value: Some("Enabled".to_string()),
                    },
                    history: Vec::new(),
                }),
            }
        }

        fn new_g5_legacy_no_full_speed() -> Self {
            let mut transport = Self::new_g15_ustt();
            let s = transport.state.get_mut().unwrap();
            s.table = ThermalTableKind::Legacy;
            s.desc_override = Some(pack_arg2(2, 3, 0, 3));
            // Legacy Quiet, Balanced, BalancedPerf — NO 0x99 FullSpeed!
            s.resources = vec![
                0x0032, 0x0033, 0x0101, 0x0103, 0x0106, 0x0096, 0x0097, 0x0098,
            ];
            s.default_profile = 0x97;
            s.active_profile = 0x97;
            s.methods.remove(&AwccMethod::TccControl);
            s.methods.remove(&AwccMethod::MemoryOcControl);
            s.dmi.model = "Dell G5 5500".to_string();
            s.dcim = DcimOcProbe::default();
            transport
        }
    }

    impl WmiTransport for FakeAwccTransport {
        fn exec_awcc(&self, cmd: WmiCommand) -> CoreResult<u32> {
            let mut s = self.state.lock().unwrap();
            s.history.push(cmd);
            let (op, arg1, arg2, _) = unpack_arg2(cmd.arg2);

            let val = match cmd.method {
                AwccMethod::ThermalInformation => match op {
                    0x02 => s.desc_override.unwrap_or(WMI_ARGR_ERROR_MINUS_ONE),
                    0x03 => s
                        .resources
                        .get(arg1 as usize)
                        .copied()
                        .unwrap_or(WMI_ARGR_ERROR_MINUS_ONE),
                    0x04 => s
                        .sensor_temps
                        .get(&arg1)
                        .copied()
                        .unwrap_or(WMI_ARGR_ERROR_MINUS_ONE),
                    0x05 => s
                        .fan_rpms
                        .get(&arg1)
                        .copied()
                        .unwrap_or(WMI_ARGR_ERROR_MINUS_ONE),
                    0x06 => s
                        .fan_percents
                        .get(&arg1)
                        .copied()
                        .unwrap_or(WMI_ARGR_ERROR_MINUS_ONE),
                    0x08 => s
                        .fan_min_rpms
                        .get(&arg1)
                        .copied()
                        .unwrap_or(WMI_ARGR_ERROR_MINUS_ONE),
                    0x09 => s
                        .fan_max_rpms
                        .get(&arg1)
                        .copied()
                        .unwrap_or(WMI_ARGR_ERROR_MINUS_ONE),
                    0x0A => u32::from(s.default_profile),
                    0x0B => u32::from(s.active_profile),
                    0x0C => s
                        .fan_boosts
                        .get(&arg1)
                        .map(|&b| u32::from(b))
                        .unwrap_or(WMI_ARGR_ERROR_MINUS_ONE),
                    _ => WMI_ARGR_ERROR_MINUS_ONE,
                },
                AwccMethod::GetFanSensors => match op {
                    0x01 => s
                        .fan_sensors
                        .get(&arg1)
                        .map(|v| v.len() as u32)
                        .unwrap_or(0),
                    0x02 => s
                        .fan_sensors
                        .get(&arg1)
                        .and_then(|v| v.get(arg2 as usize))
                        .map(|&sid| u32::from(sid))
                        .unwrap_or(WMI_ARGR_ERROR_MINUS_ONE),
                    _ => WMI_ARGR_ERROR_MINUS_ONE,
                },
                AwccMethod::ThermalControl => match op {
                    0x01 => {
                        s.active_profile = arg1;
                        if arg1 == 0xAB {
                            // G-Mode spins fans slightly above reported maxRPM!
                            s.fan_rpms.insert(0x32, 5400);
                            s.fan_rpms.insert(0x33, 5200);
                        } else if arg1 == 0xA0 || arg1 == 0x97 {
                            s.fan_rpms.insert(0x32, 2600);
                            s.fan_rpms.insert(0x33, 2400);
                        }
                        0
                    }
                    0x02 => {
                        s.fan_boosts.insert(arg1, arg2);
                        0
                    }
                    _ => WMI_ARGR_ERROR_MINUS_ONE,
                },
                AwccMethod::GameShiftStatus => match op {
                    0x01 => {
                        if s.toggle_only_game_shift {
                            s.game_shift = !s.game_shift;
                        } else {
                            s.game_shift = arg1 != 0;
                        }
                        u32::from(s.game_shift)
                    }
                    0x02 => u32::from(s.game_shift),
                    _ => WMI_ARGR_ERROR_MINUS_ONE,
                },
                AwccMethod::TccControl => match op {
                    0x01 => u32::from(s.tcc_max),
                    0x02 => u32::from(s.tcc_max_offset),
                    0x03 => u32::from(s.tcc_current_offset),
                    0x04 => {
                        s.tcc_current_offset = arg1;
                        0
                    }
                    _ => WMI_ARGR_ERROR_MINUS_ONE,
                },
                AwccMethod::MemoryOcControl => match op {
                    0x02 => u32::from(s.xmp_profile),
                    0x03 => {
                        s.xmp_profile = arg1;
                        0
                    }
                    _ => WMI_ARGR_ERROR_MINUS_ONE,
                },
            };

            Ok(val)
        }

        fn has_method(&self, method: AwccMethod) -> CoreResult<bool> {
            let s = self.state.lock().unwrap();
            Ok(s.methods.contains(&method))
        }

        fn read_dmi_info(&self) -> CoreResult<SystemDmiInfo> {
            Ok(self.state.lock().unwrap().dmi.clone())
        }

        fn probe_dcim_oc(&self) -> DcimOcProbe {
            self.state.lock().unwrap().dcim.clone()
        }
    }

    #[test]
    fn end_to_end_ustt_discovery_telemetry_gmode_tcc_and_bios_oc() {
        let transport = Arc::new(FakeAwccTransport::new_g15_ustt());
        let ctrl = WmiThermalController::with_transport(transport.clone());

        // Discovery & capabilities
        let caps = ctrl.probe_capabilities().unwrap();
        assert!(caps.supported);
        assert_eq!(caps.table_kind, ThermalTableKind::Ustt);
        assert!(caps.supports_g_mode);
        assert!(caps.supports_full_speed);
        assert!(caps.supports_tcc_offset);
        assert_eq!(caps.tcc_max_temp_c, Some(100));
        assert_eq!(caps.tcc_max_offset_c, Some(15));
        assert!(caps.supports_memory_oc);
        assert_eq!(caps.fan_count, 2);
        assert_eq!(caps.sensor_count, 3);
        assert!(caps.supported_modes.contains(&ThermalMode::Balanced));
        assert!(caps.supported_modes.contains(&ThermalMode::GMode));
        assert!(caps.supported_modes.contains(&ThermalMode::Custom));

        // Telemetry: bogus GPU sensor 0x06 == 0 filtered to None, CPU fan % computed from RPM/max
        let tel = ctrl.read_telemetry().unwrap();
        assert_eq!(tel.cpu_temp_c, Some(68.0));
        assert_eq!(tel.ambient_temp_c, Some(41.0));
        assert_eq!(tel.gpu_temp_c_wmi, None);
        assert_eq!(tel.active_mode, ThermalMode::Balanced);
        assert!(!tel.g_mode_active);
        assert_eq!(tel.tcc_offset_c, Some(5));
        assert_eq!(tel.fans.len(), 2);
        assert_eq!(tel.fans[0].role, FanRole::Cpu);
        assert_eq!(tel.fans[0].percent, 50); // 2600 / 5200 = 50%
        assert_eq!(tel.fans[1].role, FanRole::Gpu);
        assert_eq!(tel.fans[1].percent, 48); // Direct op 0x06 value

        // Also reject bogus 5000°C GPU sensor reading
        transport
            .state
            .lock()
            .unwrap()
            .sensor_temps
            .insert(0x06, 5000);
        assert_eq!(ctrl.read_telemetry().unwrap().gpu_temp_c_wmi, None);

        // Enable G-Mode twice (idempotent even with toggle-only BIOS quirk!)
        ctrl.set_g_mode(true).unwrap();
        let g1 = ctrl.read_telemetry().unwrap();
        assert!(g1.g_mode_active);
        assert_eq!(g1.active_mode, ThermalMode::GMode);
        // Observed peak max_rpm updated dynamically when G-Mode RPM (5400) exceeds reported max (5200)
        assert_eq!(g1.fans[0].max_rpm, 5400);

        // Calling set_g_mode(true) again MUST keep G-Mode ON (read-before-toggle!)
        ctrl.set_g_mode(true).unwrap();
        assert!(ctrl.read_telemetry().unwrap().g_mode_active);

        // Exit G-Mode -> clears GameShiftStatus AND restores Balanced (0xA001), fans drop from 5400 -> 2600
        ctrl.set_g_mode(false).unwrap();
        let after = ctrl.read_telemetry().unwrap();
        assert!(!after.g_mode_active);
        assert_eq!(after.active_mode, ThermalMode::Balanced);
        assert_eq!(after.fans[0].rpm, 2600);

        // TCC offset clamping & readback
        ctrl.set_tcc_offset(20).unwrap(); // clamped to 15
        let tcc = ctrl.get_tcc_config().unwrap();
        assert!(tcc.supported);
        assert_eq!(tcc.current_offset_c, 15);
        assert_eq!(tcc.effective_limit_c(), 85);

        // MemoryOC & BiosOcReport & DMI
        assert_eq!(ctrl.get_memory_oc_status().unwrap().current_xmp_profile, 1);
        assert_eq!(ctrl.device_model(), "Dell G15 5530");
        assert_eq!(ctrl.bios_version(), "1.18.0");
        let bios_oc = ctrl.get_bios_oc_report().unwrap();
        assert_eq!(bios_oc.status, BiosOcStatus::Enabled);
        assert!(bios_oc.dcim_sysman_available);
        assert!(bios_oc.tcc.supported);
    }

    #[test]
    fn end_to_end_legacy_full_speed_fallback_and_gmode_exit() {
        let transport = Arc::new(FakeAwccTransport::new_g5_legacy_no_full_speed());
        let ctrl = WmiThermalController::with_transport(transport.clone());

        let caps = ctrl.probe_capabilities().unwrap();
        assert_eq!(caps.table_kind, ThermalTableKind::Legacy);
        assert!(!caps.supports_tcc_offset);
        assert!(!caps.supports_memory_oc);
        assert!(caps.supports_full_speed); // Via Custom + 100% fallback

        // Enabling FullSpeed without native 0x99 uses Custom (0x00) + 100% boost on both fans
        ctrl.set_full_speed(true).unwrap();
        let fs = ctrl.read_telemetry().unwrap();
        assert_eq!(fs.active_mode, ThermalMode::Custom);
        assert!(fs.full_speed_active);
        assert_eq!(fs.fans[0].boost_percent, 100);
        assert_eq!(fs.fans[1].boost_percent, 100);

        // Disabling FullSpeed resets boosts to 0 and restores Legacy Balanced (0x97)
        ctrl.set_full_speed(false).unwrap();
        let bal = ctrl.read_telemetry().unwrap();
        assert_eq!(bal.active_mode, ThermalMode::Balanced);
        assert!(!bal.full_speed_active);
        assert_eq!(bal.fans[0].boost_percent, 0);
        assert_eq!(bal.fans[1].boost_percent, 0);
        assert_eq!(transport.state.lock().unwrap().active_profile, 0x97);

        // Enable G-Mode then switch to Quiet -> clears GameShift, applies 0x97 then 0x96
        ctrl.set_g_mode(true).unwrap();
        assert!(ctrl.read_telemetry().unwrap().g_mode_active);
        ctrl.set_thermal_mode(ThermalMode::Quiet).unwrap();
        let quiet = ctrl.read_telemetry().unwrap();
        assert!(!quiet.g_mode_active);
        assert_eq!(quiet.active_mode, ThermalMode::Quiet);
        assert_eq!(transport.state.lock().unwrap().active_profile, 0x96);

        // Absent DCIM namespace yields Unknown BIOS OC status with F2 instructions
        let report = ctrl.get_bios_oc_report().unwrap();
        assert_eq!(report.status, BiosOcStatus::Unknown);
        assert!(!report.dcim_sysman_available);
        assert!(!report.unlock_instructions.is_empty());
    }

    #[test]
    fn fallback_fan_scan_discovers_fans_when_system_description_fails() {
        let transport = Arc::new(FakeAwccTransport::new_g15_ustt());
        transport.state.lock().unwrap().desc_override = Some(WMI_ARGR_ERROR_MINUS_ONE);
        let ctrl = WmiThermalController::with_transport(transport);

        let caps = ctrl.probe_capabilities().unwrap();
        assert!(caps.supported);
        assert_eq!(caps.fan_count, 2);
        assert_eq!(caps.table_kind, ThermalTableKind::Ustt); // Detected via 0x0A fallback!
    }

    #[test]
    fn awcc_conflict_report_builder_detects_5x_and_6x_services_and_processes() {
        // Clean system
        let clean = build_conflict_report(
            vec![AwccServiceStatus {
                name: "AWCCService".to_string(),
                installed: true,
                running: false,
            }],
            &["explorer.exe".to_string(), "dwm.exe".to_string()],
        );
        assert!(!clean.has_conflict);
        assert!(clean.running_services.is_empty());
        assert!(clean.running_processes.is_empty());

        // AWCC 5.x + 6.x conflict (case-insensitive process matching)
        let conflict = build_conflict_report(
            vec![
                AwccServiceStatus {
                    name: "AWCCService".to_string(),
                    installed: true,
                    running: true,
                },
                AwccServiceStatus {
                    name: "DellTechHub".to_string(),
                    installed: true,
                    running: true,
                },
                AwccServiceStatus {
                    name: "DellClientManagementService".to_string(),
                    installed: true,
                    running: false,
                },
            ],
            &[
                "awcc.background.server.exe".to_string(),
                "ALIENFXSUBAGENT.EXE".to_string(),
                "cs2.exe".to_string(),
            ],
        );
        assert!(conflict.has_conflict);
        assert_eq!(
            conflict.running_services,
            vec!["AWCCService".to_string(), "DellTechHub".to_string()]
        );
        assert_eq!(
            conflict.running_processes,
            vec![
                "AWCC.Background.Server.exe".to_string(),
                "AlienFXSubAgent.exe".to_string()
            ]
        );
        assert!(conflict.summary.contains("AWCCService"));
        assert!(conflict.summary.contains("AlienFXSubAgent.exe"));
    }

    #[cfg(not(windows))]
    #[test]
    fn non_windows_stub_returns_unsupported_and_no_conflicts() {
        assert!(WmiThermalController::new().is_err());

        let stub = WmiThermalController::new_stub();
        assert!(stub.probe_capabilities().is_err());
        assert!(stub.read_telemetry().is_err());
        assert!(stub.set_g_mode(true).is_err());

        let report = stub.detect_awcc_conflicts();
        assert!(!report.has_conflict);
        assert!(report.running_services.is_empty());
        assert!(report.running_processes.is_empty());
    }
}
