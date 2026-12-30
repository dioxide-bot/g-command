//! Pure-Rust AlienFX API V4 USB HID packet codec (`VID 0x187C`).
//!
//! Verified against `docs/HARDWARE_SPEC.md` §2.1 & §2.3 for Dell G-Series 4-zone RGB
//! keyboards driven by the Alienware AW-ELC STM32 MCU:
//! - `PID 0x0550`: Dell G3 3500, G5 5500, G5 SE 5505, G7 7590, G15 5510/5511/5515/5520/5525
//! - `PID 0x0551`: Dell G15 5530/5535 (requires `skip_wait_for_busy = true` quirk)
//!
//! Transport uses exact **34-byte** `HidD_SetOutputReport` / `HidD_GetInputReport` buffers:
//! - Byte `0`: Report ID `0x00`
//! - Byte `1`: V4 protocol preamble `0x03`
//! - Byte `2`: Command opcode (`0x21`, `0x23`, `0x24`, `0x26`, `0x27`)
//! - Remaining trailing bytes: strictly `0x00`.

use gcommand_core::{
    clamp_rgb_brightness, clamp_rgb_speed, default_zone_config_for_model, RgbColor, RgbEffect,
    RgbZoneConfig,
};

/// Alienware AW-ELC USB Vendor ID (`6268`).
pub const ALIENFX_VID: u16 = 0x187C;
/// Dell G3/G5/G7/G15 (5510–5525) AlienFX V4 Product ID (`1360`).
pub const ALIENFX_V4_PID_0550: u16 = 0x0550;
/// Dell G15 (5530/5535) AlienFX V4 Product ID (`1361`) — skips `WaitForBusy()`.
pub const ALIENFX_V4_PID_0551: u16 = 0x0551;

/// Known Dell G-Series AlienFX V4 PIDs.
pub const ALIENFX_V4_PIDS: &[u16] = &[ALIENFX_V4_PID_0550, ALIENFX_V4_PID_0551];

/// Exact USB HID Output/Input Report length for AlienFX V4 (Report ID + 33 payload bytes).
pub const REPORT_LEN: usize = 34;
/// Byte 0 Report ID for AlienFX V4.
pub const REPORT_ID: u8 = 0x00;
/// Byte 1 protocol preamble for AlienFX V4.
pub const PREAMBLE: u8 = 0x03;

/// Command opcodes (Byte 2).
pub const CMD_CONTROL: u8 = 0x21;
pub const CMD_COLOR_SEL: u8 = 0x23;
pub const CMD_COLOR_SET: u8 = 0x24;
pub const CMD_BRIGHTNESS: u8 = 0x26;
pub const CMD_SET_ONE_COLOR: u8 = 0x27;

/// Maximum zone IDs packed into a single `0x27` (`COMMV4_setOneColor`) packet (`bytes 8..34`).
pub const MAX_ZONES_PER_COLOR_PACKET: usize = 26;
/// Maximum zone IDs packed into a single `0x26` (`COMMV4_turnOn`) or `0x23` (`COMMV4_colorSel`) packet (`bytes 6..34`).
pub const MAX_ZONES_PER_SELECT_PACKET: usize = 28;
/// Maximum 8-byte action phases packed into a single `0x24` (`COMMV4_colorSet`) packet.
///
/// Offsets are `3..11`, `11..19`, `19..27`; a 4th phase at `27..35` would overflow 34 bytes,
/// so strictly at most 3 phases fit per packet (`bytes 27..34` remain `0x00`).
pub const MAX_PHASES_PER_ACTION_PACKET: usize = 3;

/// Volatile live update slot ID `(0xFF, 0xFF)`.
pub const SLOT_LIVE: (u8, u8) = (0xFF, 0xFF);
/// Persistent user default flash slot ID `(0x00, 0x61)`.
pub const SLOT_USER_DEFAULT: (u8, u8) = (0x00, 0x61);

/// Default 4-zone light IDs for Dell G15 (5510/5511/5515/5520/5525/5530/5535).
pub const G15_DEFAULT_ZONES: [u8; 4] = [8, 9, 10, 11];
/// Default 4-zone light IDs for Dell G5 5500 & G7 7590.
pub const G5_G7_DEFAULT_ZONES: [u8; 4] = [0, 1, 2, 3];

/// Retry sleep duration (ms) when controller reports `V4Status::Busy` (`0x22`).
pub const V4_BUSY_RETRY_DELAY_MS: u64 = 20;
/// Maximum busy-wait polls before proceeding.
pub const V4_BUSY_MAX_RETRIES: u32 = 25;
/// Short pacing delay (ms) used instead of `WaitForBusy()` on `PID 0x0551` (G15 5530/5535).
pub const V4_PID_0551_PACING_DELAY_MS: u64 = 15;

/// Fixed-size 34-byte AlienFX V4 HID report buffer.
pub type V4Packet = [u8; REPORT_LEN];

/// AlienFX V4 status codes returned in `buf[2]` of `HidD_GetInputReport`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum V4Status {
    /// `0x21` (33) — Ready for commands.
    Ready,
    /// `0x22` (34) — Controller busy; wait 20 ms and retry.
    Busy,
    /// `0x23` (35) — Awaiting color payload.
    WaitColor,
    /// `0x24` (36) — Awaiting commit/play.
    WaitUpdate,
    /// `0x26` (38) — Controller was already on.
    WasOn,
    /// Unrecognized status byte.
    Unknown(u8),
}

impl V4Status {
    /// Parse raw status byte (`buf[2]` from a 34-byte input report).
    pub const fn from_byte(byte: u8) -> Self {
        match byte {
            0x21 => Self::Ready,
            0x22 => Self::Busy,
            0x23 => Self::WaitColor,
            0x24 => Self::WaitUpdate,
            0x26 => Self::WasOn,
            other => Self::Unknown(other),
        }
    }

    /// Raw protocol status byte.
    pub const fn as_byte(self) -> u8 {
        match self {
            Self::Ready => 0x21,
            Self::Busy => 0x22,
            Self::WaitColor => 0x23,
            Self::WaitUpdate => 0x24,
            Self::WasOn => 0x26,
            Self::Unknown(b) => b,
        }
    }
}

/// Control sub-operation (`<type>` at Byte 4) for `COMMV4_control` (`0x21`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ControlType {
    /// `0x01` — Start new animation/frame buffer.
    StartNew = 0x01,
    /// `0x02` — Finish & Save to MCU flash.
    FinishSave = 0x02,
    /// `0x03` — Finish & Play (commit volatile update).
    FinishPlay = 0x03,
    /// `0x04` — Remove existing slot buffer.
    Remove = 0x04,
    /// `0x05` — Play saved flash slot.
    PlaySaved = 0x05,
    /// `0x06` — Set default flash slot.
    SetDefault = 0x06,
    /// `0x07` — Set startup flash slot.
    SetStartup = 0x07,
}

/// Single 8-byte hardware animation phase for `COMMV4_colorSet` (`0x24`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct V4ActionPhase {
    /// `+0`: Action type (`0x00` static, `0x01` pulse, `0x02` morph/breathing/spectrum/rainbow).
    pub act_type: u8,
    /// `+1`: Hold duration (`0x00..=0xFF`, `0x07` default).
    pub time: u8,
    /// `+2`: Effect opcode (`0xD0` static, `0xDC` pulse/breathing, `0xCF` morph, `0x82` spectrum, `0xAC` rainbow).
    pub op_code: u8,
    /// `+4`: Speed/tempo (`0xFA` steady for static, `1..=255` for animated effects).
    pub tempo: u8,
    /// `+5..+7`: RGB color channels.
    pub color: RgbColor,
}

impl V4ActionPhase {
    /// Default hold duration byte per `HARDWARE_SPEC.md` §2.3.
    pub const DEFAULT_TIME: u8 = 0x07;

    /// Static steady color phase (`act_type = 0x00`, `op_code = 0xD0`, `tempo = 0xFA`).
    pub const fn static_color(color: RgbColor) -> Self {
        Self {
            act_type: 0x00,
            time: Self::DEFAULT_TIME,
            op_code: 0xD0,
            tempo: 0xFA,
            color,
        }
    }

    /// Pulse effect phase (`act_type = 0x01`, `op_code = 0xDC`).
    pub const fn pulse(color: RgbColor, tempo: u8) -> Self {
        Self {
            act_type: 0x01,
            time: Self::DEFAULT_TIME,
            op_code: 0xDC,
            tempo: clamp_nonzero_u8(tempo),
            color,
        }
    }

    /// Morph transition phase (`act_type = 0x02`, `op_code = 0xCF`).
    pub const fn morph(color: RgbColor, tempo: u8) -> Self {
        Self {
            act_type: 0x02,
            time: Self::DEFAULT_TIME,
            op_code: 0xCF,
            tempo: clamp_nonzero_u8(tempo),
            color,
        }
    }

    /// Breathing phase (`act_type = 0x02`, `op_code = 0xDC`).
    ///
    /// Pair Phase 0 (`color`) with Phase 1 (`RgbColor::OFF`) for smooth breathing.
    pub const fn breathing(color: RgbColor, tempo: u8) -> Self {
        Self {
            act_type: 0x02,
            time: Self::DEFAULT_TIME,
            op_code: 0xDC,
            tempo: clamp_nonzero_u8(tempo),
            color,
        }
    }

    /// Hardware rainbow spectrum color cycle (`act_type = 0x02`, `op_code = 0x82`).
    pub const fn spectrum(tempo: u8) -> Self {
        Self {
            act_type: 0x02,
            time: Self::DEFAULT_TIME,
            op_code: 0x82,
            tempo: clamp_nonzero_u8(tempo),
            color: RgbColor::OFF,
        }
    }

    /// Hardware rainbow effect (`act_type = 0x02`, `op_code = 0xAC`).
    pub const fn rainbow(tempo: u8) -> Self {
        Self {
            act_type: 0x02,
            time: Self::DEFAULT_TIME,
            op_code: 0xAC,
            tempo: clamp_nonzero_u8(tempo),
            color: RgbColor::OFF,
        }
    }

    /// Serialize this phase into its exact 8-byte wire representation.
    pub const fn to_bytes(self) -> [u8; 8] {
        [
            self.act_type,
            self.time,
            self.op_code,
            0x00,
            self.tempo,
            self.color.r,
            self.color.g,
            self.color.b,
        ]
    }
}

const fn clamp_nonzero_u8(v: u8) -> u8 {
    if v == 0 {
        1
    } else {
        v
    }
}

/// Returns `true` for AlienFX V4 `PID 0x0551` (Dell G15 5530/5535), which does NOT reliably
/// assert `BUSY` (`0x22`) and must skip `WaitForBusy()` polling.
pub const fn should_skip_wait_for_busy(pid: u16) -> bool {
    pid == ALIENFX_V4_PID_0551
}

/// Returns `true` if `pid` is a known Dell G-Series AlienFX V4 Product ID.
pub fn is_known_v4_pid(pid: u16) -> bool {
    ALIENFX_V4_PIDS.contains(&pid)
}

/// Select default 4-zone IDs (`[8, 9, 10, 11]` for G15 vs `[0, 1, 2, 3]` for G5 5500 / G7 7590)
/// based on DMI `Win32_ComputerSystem.Model`.
pub fn default_zone_config_for_dmi(dmi_model: &str) -> RgbZoneConfig {
    default_zone_config_for_model(dmi_model)
}

/// Parse the status byte (`buf[2]`) from a 34-byte `HidD_GetInputReport` response.
pub fn parse_status(report: &[u8]) -> V4Status {
    report
        .get(2)
        .copied()
        .map(V4Status::from_byte)
        .unwrap_or(V4Status::Unknown(0))
}

/// Returns `true` if a 34-byte status report indicates `ALIENRGB_V4_BUSY` (`0x22` / 34).
pub fn is_busy(report: &[u8]) -> bool {
    parse_status(report) == V4Status::Busy
}

/// Initialize a zero-filled 34-byte V4 packet with Report ID `0x00`, preamble `0x03`, and `cmd`.
#[inline]
const fn new_v4_packet(cmd: u8) -> V4Packet {
    let mut buf = [0u8; REPORT_LEN];
    buf[0] = REPORT_ID;
    buf[1] = PREAMBLE;
    buf[2] = cmd;
    buf
}

/// Encode `COMMV4_control` (`0x21`) packet.
///
/// Layout: `00 03 21 00 <type> <slot_hi> <slot_lo> 00...`
pub const fn encode_control(control: ControlType, slot_hi: u8, slot_lo: u8) -> V4Packet {
    let mut buf = new_v4_packet(CMD_CONTROL);
    buf[3] = 0x00;
    buf[4] = control as u8;
    buf[5] = slot_hi;
    buf[6] = slot_lo;
    buf
}

/// Standard volatile Reset/Prepare sequence:
/// 1. `Remove (0x04)` on live slot `(0xFF, 0xFF)`
/// 2. `StartNew (0x01)` on live slot `(0xFF, 0xFF)`
pub const fn encode_reset_live() -> [V4Packet; 2] {
    [
        encode_control(ControlType::Remove, SLOT_LIVE.0, SLOT_LIVE.1),
        encode_control(ControlType::StartNew, SLOT_LIVE.0, SLOT_LIVE.1),
    ]
}

/// Standard volatile Commit/Play packet: `FinishPlay (0x03)` on live slot `(0xFF, 0xFF)`.
pub const fn encode_commit_live() -> V4Packet {
    encode_control(ControlType::FinishPlay, SLOT_LIVE.0, SLOT_LIVE.1)
}

/// Begin MCU flash save sequence on persistent user default slot `(0x00, 0x61)`:
/// 1. `Remove (0x04)` on `(0x00, 0x61)`
/// 2. `StartNew (0x01)` on `(0x00, 0x61)`
pub const fn encode_flash_begin() -> [V4Packet; 2] {
    [
        encode_control(
            ControlType::Remove,
            SLOT_USER_DEFAULT.0,
            SLOT_USER_DEFAULT.1,
        ),
        encode_control(
            ControlType::StartNew,
            SLOT_USER_DEFAULT.0,
            SLOT_USER_DEFAULT.1,
        ),
    ]
}

/// Commit MCU flash save sequence on persistent user default slot `(0x00, 0x61)`:
/// 1. `FinishSave (0x02)` on `(0x00, 0x61)`
/// 2. `SetDefault (0x06)` on `(0x00, 0x61)`
pub const fn encode_flash_commit() -> [V4Packet; 2] {
    [
        encode_control(
            ControlType::FinishSave,
            SLOT_USER_DEFAULT.0,
            SLOT_USER_DEFAULT.1,
        ),
        encode_control(
            ControlType::SetDefault,
            SLOT_USER_DEFAULT.0,
            SLOT_USER_DEFAULT.1,
        ),
    ]
}

/// Convert logical brightness (`0..=100`, clamped) to the **inverted** AlienFX V4 dimming byte.
///
/// Per `HARDWARE_SPEC.md` §2.3:
/// - `100` (100% full brightness) -> `0x00` (`0`)
/// - `50`  (50% brightness)       -> `0x32` (`50`)
/// - `0`   (0% / lights OFF)      -> `0x64` (`100`)
pub const fn dimming_from_brightness(brightness: u8) -> u8 {
    let clamped = clamp_rgb_brightness(brightness);
    100 - clamped
}

/// Encode `COMMV4_turnOn` (`0x26`) inverted brightness packet(s) for `zones`.
///
/// Layout: `00 03 26 <dimming> 00 <count> <zone_0> <zone_1> ...`
/// Chunks automatically at `MAX_ZONES_PER_SELECT_PACKET` (28 zones/packet).
/// Does **not** require a Reset/Commit wrapper.
pub fn encode_brightness(brightness: u8, zones: &[u8]) -> Vec<V4Packet> {
    if zones.is_empty() {
        return Vec::new();
    }
    let dimming = dimming_from_brightness(brightness);
    zones
        .chunks(MAX_ZONES_PER_SELECT_PACKET)
        .map(|chunk| {
            let mut buf = new_v4_packet(CMD_BRIGHTNESS);
            buf[3] = dimming;
            buf[4] = 0x00;
            buf[5] = chunk.len() as u8;
            buf[6..6 + chunk.len()].copy_from_slice(chunk);
            buf
        })
        .collect()
}

/// Encode `COMMV4_setOneColor` (`0x27`) static color packet(s) for `zones`.
///
/// Layout: `00 03 27 <R> <G> <B> 00 <count> <zone_0> <zone_1> ...`
/// Chunks automatically at `MAX_ZONES_PER_COLOR_PACKET` (26 zones/packet).
pub fn encode_set_one_color(color: RgbColor, zones: &[u8]) -> Vec<V4Packet> {
    if zones.is_empty() {
        return Vec::new();
    }
    zones
        .chunks(MAX_ZONES_PER_COLOR_PACKET)
        .map(|chunk| {
            let mut buf = new_v4_packet(CMD_SET_ONE_COLOR);
            buf[3] = color.r;
            buf[4] = color.g;
            buf[5] = color.b;
            buf[6] = 0x00;
            buf[7] = chunk.len() as u8;
            buf[8..8 + chunk.len()].copy_from_slice(chunk);
            buf
        })
        .collect()
}

/// Encode a complete live static 4-zone update sequence:
/// `Reset (0x04, 0x01) -> 1..=4 × SetOneColor (0x27) -> Commit (0x03)`.
///
/// - If `colors` is empty, applies `RgbColor::OFF` to all 4 zones in 1 `0x27` packet.
/// - If `colors.len() == 1` (or all 4 zones share the same color), packs all 4 zones into 1 `0x27` packet.
/// - Otherwise groups zones sharing identical colors in first-seen order to minimize USB transfers.
pub fn encode_static_frame(colors: &[RgbColor], zone_ids: &[u8; 4]) -> Vec<V4Packet> {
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

    let mut packets = Vec::with_capacity(7);
    packets.extend_from_slice(&encode_reset_live());

    // Group zones with identical RGB color in deterministic first-seen order.
    let mut groups: Vec<(RgbColor, Vec<u8>)> = Vec::with_capacity(4);
    for (idx, &color) in resolved.iter().enumerate() {
        let zid = zone_ids[idx];
        if let Some((_, list)) = groups.iter_mut().find(|(c, _)| *c == color) {
            list.push(zid);
        } else {
            groups.push((color, vec![zid]));
        }
    }

    for (color, zids) in groups {
        packets.extend(encode_set_one_color(color, &zids));
    }

    packets.push(encode_commit_live());
    packets
}

/// Encode an interactive Zone Probe sequence that lights `zone_id` with `color` and sets
/// any other zones in `other_zones` to `RgbColor::OFF`.
pub fn encode_probe_zone(zone_id: u8, color: RgbColor, all_zones: &[u8]) -> Vec<V4Packet> {
    let mut packets = Vec::with_capacity(5);
    packets.extend_from_slice(&encode_reset_live());

    let others: Vec<u8> = all_zones
        .iter()
        .copied()
        .filter(|&z| z != zone_id)
        .collect();
    if !others.is_empty() {
        packets.extend(encode_set_one_color(RgbColor::OFF, &others));
    }
    packets.extend(encode_set_one_color(color, &[zone_id]));
    packets.push(encode_commit_live());
    packets
}

/// Encode `COMMV4_colorSel` (`0x23`) zone selection packet(s) for hardware animations.
///
/// Layout: `00 03 23 <loop> 00 <count> <zone_0> <zone_1> ...`
pub fn encode_color_select(loop_mode: bool, zones: &[u8]) -> Vec<V4Packet> {
    if zones.is_empty() {
        return Vec::new();
    }
    let loop_byte = u8::from(loop_mode);
    zones
        .chunks(MAX_ZONES_PER_SELECT_PACKET)
        .map(|chunk| {
            let mut buf = new_v4_packet(CMD_COLOR_SEL);
            buf[3] = loop_byte;
            buf[4] = 0x00;
            buf[5] = chunk.len() as u8;
            buf[6..6 + chunk.len()].copy_from_slice(chunk);
            buf
        })
        .collect()
}

/// Encode `COMMV4_colorSet` (`0x24`) hardware action phase packet(s).
///
/// Packs strictly at most `MAX_PHASES_PER_ACTION_PACKET` (3) 8-byte phases per packet at
/// offsets `3..11`, `11..19`, and `19..27`. Bytes `27..34` are always `0x00`.
pub fn encode_color_set(phases: &[V4ActionPhase]) -> Vec<V4Packet> {
    if phases.is_empty() {
        return Vec::new();
    }
    phases
        .chunks(MAX_PHASES_PER_ACTION_PACKET)
        .map(|chunk| {
            let mut buf = new_v4_packet(CMD_COLOR_SET);
            for (i, phase) in chunk.iter().enumerate() {
                let offset = 3 + i * 8;
                buf[offset..offset + 8].copy_from_slice(&phase.to_bytes());
            }
            buf
        })
        .collect()
}

/// Map logical speed (`1..=10`, clamped) to an AlienFX V4 tempo byte (`1..=255`).
///
/// In AlienFX V4, lower tempo values animate faster (`1` fastest, `255` slowest).
/// Maps `speed = 1` -> `220`, `speed = 5` -> `120`, `speed = 10` -> `20`.
pub const fn speed_to_tempo(speed: u8) -> u8 {
    let clamped = clamp_rgb_speed(speed);
    // Linearly step from 220 (speed 1) down to 22 (speed 10)
    242 - (clamped * 22)
}

/// Build the hardware action phases (`0x23` + `0x24`) for an [`RgbEffect`] if supported
/// natively by the AlienFX V4 MCU.
///
/// Returns `None` for software-driven effects (`Wave`, `TempReactive`).
fn build_effect_action_packets(effect: &RgbEffect, zone_ids: &[u8; 4]) -> Option<Vec<V4Packet>> {
    match effect {
        RgbEffect::Off => {
            let mut pkts = encode_color_select(true, zone_ids);
            pkts.extend(encode_color_set(&[V4ActionPhase::static_color(
                RgbColor::OFF,
            )]));
            Some(pkts)
        }
        RgbEffect::Static { zones } => {
            let mut pkts = Vec::new();
            for (idx, &zid) in zone_ids.iter().enumerate() {
                let color = if zones.is_empty() {
                    RgbColor::OFF
                } else if zones.len() == 1 {
                    zones[0]
                } else {
                    zones.get(idx).copied().unwrap_or(zones[0])
                };
                pkts.extend(encode_color_select(true, &[zid]));
                pkts.extend(encode_color_set(&[V4ActionPhase::static_color(color)]));
            }
            Some(pkts)
        }
        RgbEffect::Breathing { color, speed } => {
            let tempo = speed_to_tempo(*speed);
            let mut pkts = encode_color_select(true, zone_ids);
            pkts.extend(encode_color_set(&[
                V4ActionPhase::breathing(*color, tempo),
                V4ActionPhase::breathing(RgbColor::OFF, tempo),
            ]));
            Some(pkts)
        }
        RgbEffect::Pulse { color, speed } => {
            let tempo = speed_to_tempo(*speed);
            let mut pkts = encode_color_select(true, zone_ids);
            pkts.extend(encode_color_set(&[V4ActionPhase::pulse(*color, tempo)]));
            Some(pkts)
        }
        RgbEffect::Morph { colors, speed } => {
            let tempo = speed_to_tempo(*speed);
            let palette: Vec<RgbColor> = if colors.len() >= 2 {
                colors.clone()
            } else if colors.len() == 1 {
                vec![colors[0], RgbColor::OFF]
            } else {
                vec![RgbColor::CYAN, RgbColor::RED]
            };
            let phases: Vec<V4ActionPhase> = palette
                .into_iter()
                .map(|c| V4ActionPhase::morph(c, tempo))
                .collect();
            let mut pkts = encode_color_select(true, zone_ids);
            pkts.extend(encode_color_set(&phases));
            Some(pkts)
        }
        RgbEffect::Spectrum { speed } => {
            let tempo = speed_to_tempo(*speed);
            let mut pkts = encode_color_select(true, zone_ids);
            pkts.extend(encode_color_set(&[V4ActionPhase::spectrum(tempo)]));
            Some(pkts)
        }
        // Wave and TempReactive are rendered smoothly by the software engine via 0x27 fast path.
        RgbEffect::Wave { .. } | RgbEffect::TempReactive { .. } => None,
    }
}

/// Encode a complete live hardware effect sequence (`Reset -> 0x27 or 0x23/0x24 -> Commit`).
///
/// Uses the fast `0x27` path for `Static`/`Off`, `0x23`/`0x24` for hardware animations
/// (`Breathing`, `Pulse`, `Morph`, `Spectrum`), and returns `None` for software-driven
/// effects (`Wave`, `TempReactive`).
pub fn encode_hardware_effect(effect: &RgbEffect, zone_ids: &[u8; 4]) -> Option<Vec<V4Packet>> {
    match effect {
        RgbEffect::Off => Some(encode_static_frame(&[RgbColor::OFF], zone_ids)),
        RgbEffect::Static { zones } => Some(encode_static_frame(zones, zone_ids)),
        other => {
            let actions = build_effect_action_packets(other, zone_ids)?;
            let mut packets = Vec::with_capacity(actions.len() + 3);
            packets.extend_from_slice(&encode_reset_live());
            packets.extend(actions);
            packets.push(encode_commit_live());
            Some(packets)
        }
    }
}

/// Encode a persistent MCU flash-save sequence (slot `0x00, 0x61`) so the effect survives reboot.
///
/// Per `HARDWARE_SPEC.md` §2.3 step 5:
/// 1. `00 03 21 00 04 00 61 ...` (Remove slot `0x0061`)
/// 2. `00 03 21 00 01 00 61 ...` (Start slot `0x0061`)
/// 3. `0x23` + `0x24` actions for the zones
/// 4. `00 03 21 00 02 00 61 ...` (Finish & Save slot `0x0061`)
/// 5. `00 03 21 00 06 00 61 ...` (Set `0x0061` as Default)
pub fn encode_save_to_flash(effect: &RgbEffect, zone_ids: &[u8; 4]) -> Option<Vec<V4Packet>> {
    let actions = build_effect_action_packets(effect, zone_ids)?;
    let mut packets = Vec::with_capacity(actions.len() + 4);
    packets.extend_from_slice(&encode_flash_begin());
    packets.extend(actions);
    packets.extend_from_slice(&encode_flash_commit());
    Some(packets)
}
