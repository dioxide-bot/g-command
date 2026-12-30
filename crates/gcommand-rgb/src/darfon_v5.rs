//! Pure-Rust Darfon Per-Key RGB (AlienFX API V5) USB HID packet codec (`VID 0x0D62`).
//!
//! Verified against `docs/HARDWARE_SPEC.md` §2.1 & §2.4 for Dell G16 7620/7630 (`PID 0xCCBC`)
//! and Alienware per-key keyboards (`Usage 0x00CC`, `OutputReportByteLength == 0`,
//! `FeatureReportByteLength == 64`).
//!
//! Transport uses exact **64-byte** `HidD_SetFeature` / `HidD_GetFeature` buffers:
//! - Byte `0`: Report ID `0xCC`
//! - Remaining trailing bytes: strictly `0x00`.
//! - Per-key color packets (`CC 8C 02 00`) pack up to **15 keys per packet** at byte offsets
//!   `4, 8, 12, ..., 60`, using **1-based** wire key IDs (`key_id + 1`).
//! - Brightness (`CC 83 38 9C <bright>`) is **NOT inverted** (`0x00` = Off, `0xFF` = 100%).

use gcommand_core::{clamp_rgb_brightness, clamp_rgb_speed, RgbColor, RgbEffect};

/// Darfon USB Vendor ID (`3426`).
pub const DARFON_VID: u16 = 0x0D62;
/// Darfon HID Usage ID (`0x00CC`).
pub const DARFON_USAGE: u16 = 0x00CC;
/// Primary Dell G16 7630 per-key RGB Product ID (`52412`).
pub const DARFON_PID_G16_7630: u16 = 0xCCBC;

/// All verified Darfon V5 per-key RGB Product IDs from `HARDWARE_SPEC.md` §2.1.
pub const DARFON_KNOWN_PIDS: &[u16] = &[
    0xCCBC, // Dell G16 7620 / 7630
    0x0A1C, 0x1A1C, 0x2A1C, 0x3740, 0xAAB0, 0xAAB1, 0xBAB0, 0xCABC, 0xD2B0, 0xD2B1, 0xDABC,
];

/// Exact USB HID Feature Report length for Darfon API V5.
pub const REPORT_LEN: usize = 64;
/// Byte 0 Report ID for Darfon API V5.
pub const REPORT_ID: u8 = 0xCC;

/// Maximum per-key `(key_id+1, R, G, B)` entries per `CC 8C 02` packet (`4 + 15 * 4 = 64`).
pub const MAX_KEYS_PER_PACKET: usize = 15;

/// Dell G16 7630 key matrix dimensions (`0..136` key IDs partitioned across 16 columns).
pub const G16_GRID_COLS: usize = 16;
pub const G16_GRID_ROWS: usize = 6;
/// Total key ID space on Dell G16 7630 (`0..=135` per `HARDWARE_SPEC.md` §2.4).
pub const G16_KEY_COUNT: usize = 136;

/// Command bytes (Byte 1).
pub const CMD_EFFECT: u8 = 0x80;
pub const CMD_BRIGHTNESS: u8 = 0x83;
pub const CMD_COMMIT: u8 = 0x8B;
pub const CMD_COLOR_BLOCK: u8 = 0x8C;
pub const CMD_STATUS: u8 = 0x93;
pub const CMD_RESET: u8 = 0x94;

/// Fixed-size 64-byte Darfon API V5 HID Feature Report buffer.
pub type V5Packet = [u8; REPORT_LEN];

/// Darfon V5 status codes returned in `buf[2]` of `HidD_GetFeature` after `CC 93`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum V5Status {
    /// `0x80` — Awaiting commit/update.
    WaitUpdate,
    /// `0x8C` — Ready to start command.
    StartCommand,
    /// `0xCC` — Command in progress.
    InCommand,
    /// Unrecognized status byte.
    Unknown(u8),
}

impl V5Status {
    pub const fn from_byte(byte: u8) -> Self {
        match byte {
            0x80 => Self::WaitUpdate,
            0x8C => Self::StartCommand,
            0xCC => Self::InCommand,
            other => Self::Unknown(other),
        }
    }

    pub const fn as_byte(self) -> u8 {
        match self {
            Self::WaitUpdate => 0x80,
            Self::StartCommand => 0x8C,
            Self::InCommand => 0xCC,
            Self::Unknown(b) => b,
        }
    }
}

/// Hardware effect types (`<effType>` at Byte 2 of `CC 80` packet).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum V5EffectType {
    /// `0x01` (with `tempo = 0xFE`) — Reset/Clear hardware effect back to per-key static.
    Clear = 0x01,
    /// `0x02` — Breathing.
    Breathing = 0x02,
    /// `0x03` — Single-color Wave.
    WaveSingle = 0x03,
    /// `0x04` — Dual-color Wave.
    WaveDual = 0x04,
    /// `0x08` — Single-color Pulse.
    Pulse = 0x08,
    /// `0x09` — Mix Pulse (2-color).
    MixPulse = 0x09,
    /// `0x0A` — Knight Rider sweep.
    KnightRider = 0x0A,
    /// `0x0B` — Laser effect.
    Laser = 0x0B,
}

/// Tempo byte used when clearing a hardware effect (`V5EffectType::Clear`).
pub const CLEAR_EFFECT_TEMPO: u8 = 0xFE;

/// Returns `true` if `pid` is a verified Darfon V5 per-key RGB Product ID.
pub fn is_known_darfon_pid(pid: u16) -> bool {
    DARFON_KNOWN_PIDS.contains(&pid)
}

/// Parse the status byte (`buf[2]`) from a 64-byte `HidD_GetFeature` response.
pub fn parse_status(report: &[u8]) -> V5Status {
    report
        .get(2)
        .copied()
        .map(V5Status::from_byte)
        .unwrap_or(V5Status::Unknown(0))
}

#[inline]
const fn new_v5_packet(cmd: u8) -> V5Packet {
    let mut buf = [0u8; REPORT_LEN];
    buf[0] = REPORT_ID;
    buf[1] = cmd;
    buf
}

/// Encode Reset/Begin packet: `CC 94 00 ...`
pub const fn encode_reset() -> V5Packet {
    new_v5_packet(CMD_RESET)
}

/// Encode Status query write packet: `CC 93 00 ...`
pub const fn encode_status_query() -> V5Packet {
    new_v5_packet(CMD_STATUS)
}

/// Encode End Color Block (Loop) packet: `CC 8C 13 00 ...`
pub const fn encode_loop() -> V5Packet {
    let mut buf = new_v5_packet(CMD_COLOR_BLOCK);
    buf[2] = 0x13;
    buf
}

/// Encode Commit/Update packet: `CC 8B 01 FF 00 ...`
pub const fn encode_commit() -> V5Packet {
    let mut buf = new_v5_packet(CMD_COMMIT);
    buf[2] = 0x01;
    buf[3] = 0xFF;
    buf
}

/// Convert logical brightness (`0..=100`, clamped) to Darfon V5 non-inverted brightness (`0x00..=0xFF`).
///
/// - `0`   -> `0x00` (Off)
/// - `50`  -> `0x80` (128)
/// - `100` -> `0xFF` (255, Max)
pub const fn brightness_to_v5_byte(brightness_percent: u8) -> u8 {
    let clamped = clamp_rgb_brightness(brightness_percent);
    ((clamped as u16 * 255 + 50) / 100) as u8
}

/// Encode raw Brightness packet: `CC 83 38 9C <raw_brightness> 00 ...`
pub const fn encode_brightness_packet(raw_brightness: u8) -> V5Packet {
    let mut buf = new_v5_packet(CMD_BRIGHTNESS);
    buf[2] = 0x38;
    buf[3] = 0x9C;
    buf[4] = raw_brightness;
    buf
}

/// Encode complete Brightness update sequence: `[Reset (CC 94), Brightness (CC 83 38 9C <bright>)]`.
pub const fn encode_brightness(brightness_percent: u8) -> [V5Packet; 2] {
    [
        encode_reset(),
        encode_brightness_packet(brightness_to_v5_byte(brightness_percent)),
    ]
}

/// Encode per-key color packets (`CC 8C 02 00 [keyId+1, R, G, B] x N`).
///
/// - Packs strictly up to **15 keys per packet** at byte offsets `4, 8, 12, ..., 60`.
/// - Converts 0-based `key_id` (`0..=254`) to 1-based wire key index (`key_id + 1`).
///   Keys with `key_id == 255` are skipped safely to prevent wrapping to `0`.
pub fn encode_key_colors(keys: &[(u8, RgbColor)]) -> Vec<V5Packet> {
    let valid_keys: Vec<(u8, RgbColor)> = keys
        .iter()
        .copied()
        .filter(|(key_id, _)| *key_id < u8::MAX)
        .collect();

    if valid_keys.is_empty() {
        return Vec::new();
    }

    valid_keys
        .chunks(MAX_KEYS_PER_PACKET)
        .map(|chunk| {
            let mut buf = new_v5_packet(CMD_COLOR_BLOCK);
            buf[2] = 0x02;
            buf[3] = 0x00;
            for (idx, &(key_id, color)) in chunk.iter().enumerate() {
                let offset = 4 + idx * 4;
                buf[offset] = key_id + 1; // 1-based wire key ID!
                buf[offset + 1] = color.r;
                buf[offset + 2] = color.g;
                buf[offset + 3] = color.b;
            }
            buf
        })
        .collect()
}

/// Encode a complete per-key static frame sequence:
/// `Reset (CC 94) -> N × KeyColors (CC 8C 02) -> Loop (CC 8C 13) -> Commit (CC 8B 01 FF)`.
pub fn encode_per_key_frame(keys: &[(u8, RgbColor)]) -> Vec<V5Packet> {
    let color_packets = encode_key_colors(keys);
    let mut packets = Vec::with_capacity(color_packets.len() + 3);
    packets.push(encode_reset());
    packets.extend(color_packets);
    packets.push(encode_loop());
    packets.push(encode_commit());
    packets
}

/// Map logical speed (`1..=10`, clamped) to a Darfon V5 tempo byte (`1..=255`).
pub const fn speed_to_tempo(speed: u8) -> u8 {
    let clamped = clamp_rgb_speed(speed);
    // Higher logical speed -> faster animation (lower tempo value in Darfon firmware)
    220 - (clamped * 20)
}

/// Encode a single Darfon hardware effect packet (`CC 80`).
///
/// Layout per `HARDWARE_SPEC.md` §2.4:
/// `CC 80 <effType> <tempo> 00 00 01 01 01 <colorCnt-1> <R1> <G1> <B1> [<R2> <G2> <B2>] 00...`
pub const fn encode_effect_packet(
    effect_type: V5EffectType,
    tempo: u8,
    primary: RgbColor,
    secondary: Option<RgbColor>,
) -> V5Packet {
    let mut buf = new_v5_packet(CMD_EFFECT);
    buf[2] = effect_type as u8;
    buf[3] = tempo;
    buf[4] = 0x00;
    buf[5] = 0x00;
    buf[6] = 0x01;
    buf[7] = 0x01;
    buf[8] = 0x01;
    buf[9] = if secondary.is_some() { 1 } else { 0 };
    buf[10] = primary.r;
    buf[11] = primary.g;
    buf[12] = primary.b;
    if let Some(c2) = secondary {
        buf[13] = c2.r;
        buf[14] = c2.g;
        buf[15] = c2.b;
    }
    buf
}

/// Encode complete Darfon hardware effect sequence: `[Reset, Effect (CC 80), Commit]`.
pub const fn encode_hardware_effect_sequence(
    effect_type: V5EffectType,
    tempo: u8,
    primary: RgbColor,
    secondary: Option<RgbColor>,
) -> [V5Packet; 3] {
    [
        encode_reset(),
        encode_effect_packet(effect_type, tempo, primary, secondary),
        encode_commit(),
    ]
}

/// Encode sequence to clear active hardware effect and return to per-key static control:
/// `[Reset, CC 80 01 FE 00 00 01 01 01 00 ..., Commit]`.
pub const fn encode_clear_effect_sequence() -> [V5Packet; 3] {
    encode_hardware_effect_sequence(V5EffectType::Clear, CLEAR_EFFECT_TEMPO, RgbColor::OFF, None)
}

/// Encode an [`RgbEffect`] using Darfon V5 hardware effects when supported (`Breathing`,
/// `Pulse`, `Morph`, `Wave`), or return `None` for static / software-rendered modes.
pub fn encode_hardware_effect(effect: &RgbEffect) -> Option<Vec<V5Packet>> {
    match effect {
        RgbEffect::Breathing { color, speed } => Some(
            encode_hardware_effect_sequence(
                V5EffectType::Breathing,
                speed_to_tempo(*speed),
                *color,
                None,
            )
            .to_vec(),
        ),
        RgbEffect::Pulse { color, speed } => Some(
            encode_hardware_effect_sequence(
                V5EffectType::Pulse,
                speed_to_tempo(*speed),
                *color,
                None,
            )
            .to_vec(),
        ),
        RgbEffect::Morph { colors, speed } => {
            let primary = colors.first().copied().unwrap_or(RgbColor::CYAN);
            let secondary = colors.get(1).copied().unwrap_or(RgbColor::RED);
            Some(
                encode_hardware_effect_sequence(
                    V5EffectType::MixPulse,
                    speed_to_tempo(*speed),
                    primary,
                    Some(secondary),
                )
                .to_vec(),
            )
        }
        RgbEffect::Wave { colors, speed } => {
            let tempo = speed_to_tempo(*speed);
            match colors.as_slice() {
                [] => None, // Rainbow software wave across 4 virtual zones
                [only] => Some(
                    encode_hardware_effect_sequence(V5EffectType::WaveSingle, tempo, *only, None)
                        .to_vec(),
                ),
                [first, second, ..] => Some(
                    encode_hardware_effect_sequence(
                        V5EffectType::WaveDual,
                        tempo,
                        *first,
                        Some(*second),
                    )
                    .to_vec(),
                ),
            }
        }
        RgbEffect::Off
        | RgbEffect::Static { .. }
        | RgbEffect::Spectrum { .. }
        | RgbEffect::TempReactive { .. } => None,
    }
}

/// Virtual 4-zone-to-keygroup partition for Darfon per-key keyboards (Dell G16 7620/7630).
///
/// Partitions the 16-column key matrix (`0..136` key IDs) into 4 spatial zones:
/// - Zone 0 (Left):         Columns `0..=3`
/// - Zone 1 (Center-Left):  Columns `4..=7`
/// - Zone 2 (Center-Right): Columns `8..=11`
/// - Zone 3 (Right/Numpad): Columns `12..=15`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DarfonZoneMap {
    /// Total 0-based key IDs covered (`0..key_count`, default `136` for Dell G16 7630).
    pub key_count: usize,
    /// Column width of the logical key matrix (default `16`).
    pub columns: usize,
}

impl Default for DarfonZoneMap {
    fn default() -> Self {
        Self::g16_7630()
    }
}

impl DarfonZoneMap {
    /// Default Dell G16 7630 (`0x0D62:0xCCBC`) key partition: 136 keys across 16 columns.
    pub const fn g16_7630() -> Self {
        Self {
            key_count: G16_KEY_COUNT,
            columns: G16_GRID_COLS,
        }
    }

    /// Map a 0-based `key_id` to its virtual 4-zone index (`0..=3`).
    pub const fn zone_for_key(&self, key_id: u8) -> usize {
        let cols = if self.columns == 0 {
            G16_GRID_COLS
        } else {
            self.columns
        };
        let col = (key_id as usize) % cols;
        let zone = (col * 4) / cols;
        if zone > 3 {
            3
        } else {
            zone
        }
    }

    /// Return all 0-based key IDs belonging to `zone_index` (`0..=3`).
    pub fn keys_in_zone(&self, zone_index: usize) -> Vec<u8> {
        if zone_index >= 4 {
            return Vec::new();
        }
        let max_keys = self.key_count.min(u8::MAX as usize);
        (0..max_keys)
            .filter_map(|id| {
                let key_id = id as u8;
                (self.zone_for_key(key_id) == zone_index).then_some(key_id)
            })
            .collect()
    }

    /// Expand 4 logical zone colors (`[Left, Center-Left, Center-Right, Right/Numpad]`)
    /// into a full per-key `(key_id, RgbColor)` list for all keys in the matrix.
    pub fn expand_four_zones(&self, zone_colors: &[RgbColor; 4]) -> Vec<(u8, RgbColor)> {
        let max_keys = self.key_count.min(u8::MAX as usize);
        (0..max_keys)
            .map(|id| {
                let key_id = id as u8;
                let zone = self.zone_for_key(key_id);
                (key_id, zone_colors[zone])
            })
            .collect()
    }

    /// Expand a slice of 1 or 4 colors (matching `RgbController::apply_frame` semantics)
    /// into a complete Darfon V5 packet sequence (`Reset -> N × CC 8C 02 -> Loop -> Commit`).
    pub fn encode_four_zone_frame(&self, colors: &[RgbColor]) -> Vec<V5Packet> {
        let resolved: [RgbColor; 4] = match colors.len() {
            0 => [RgbColor::OFF; 4],
            1 => [colors[0]; 4],
            _ => [
                colors[0],
                colors.get(1).copied().unwrap_or(colors[0]),
                colors.get(2).copied().unwrap_or(colors[0]),
                colors.get(3).copied().unwrap_or(colors[0]),
            ],
        };
        let keys = self.expand_four_zones(&resolved);
        encode_per_key_frame(&keys)
    }

    /// Encode a Zone Probe frame lighting only virtual zone `zone_index` (`0..=3`) with `color`
    /// while setting all other keys to `RgbColor::OFF`.
    pub fn encode_probe_zone(&self, zone_index: usize, color: RgbColor) -> Vec<V5Packet> {
        let mut zone_colors = [RgbColor::OFF; 4];
        if zone_index < 4 {
            zone_colors[zone_index] = color;
        }
        self.encode_four_zone_frame(&zone_colors)
    }
}
